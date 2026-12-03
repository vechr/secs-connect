//! The block transfer protocol (SEMI E4 §5, Figure 2): handshakes, retries, contention,
//! and the receive checks.

mod common;

use std::time::{Duration, Instant};

use common::*;
use secs1::{ACK, Block, ENQ, EOT, Error, Event, Header, NAK};
use secs2::Message;

fn s10f1() -> Message {
    Message::new(10, 1, false, None).unwrap()
}

#[tokio::test]
async fn a_block_is_sent_with_enq_eot_and_ack() {
    let (secs1, _events, mut peer) = host().await;
    let call = tokio::spawn({
        let secs1 = secs1.clone();
        async move { secs1.send(s10f1()).await }
    });
    peer.expect(ENQ, "ENQ").await;
    let bytes = peer.grant().await;
    assert_eq!(bytes[0], 10, "a header-only block");
    let h = Block::from_bytes(&bytes[1..]).unwrap().header;
    assert_eq!(
        (h.r_bit, h.device_id, h.stream, h.function, h.w_bit),
        (false, DEVICE, 10, 1, false)
    );
    assert_eq!((h.block_number, h.e_bit), (1, true));
    peer.write(&[ACK]).await;
    assert_eq!(within(call).await.unwrap().unwrap(), None);
    secs1.close().await;
}

#[tokio::test]
async fn a_nak_is_retried_from_enq() {
    let (secs1, _events, mut peer) = host().await;
    let call = tokio::spawn({
        let secs1 = secs1.clone();
        async move { secs1.send(s10f1()).await }
    });
    peer.expect(ENQ, "ENQ").await;
    let first = peer.grant().await;
    peer.write(&[NAK]).await;
    peer.expect(ENQ, "ENQ of the retry").await;
    let second = peer.grant().await;
    assert_eq!(first, second, "the same block is sent again");
    peer.write(&[ACK]).await;
    assert!(within(call).await.unwrap().is_ok());
    secs1.close().await;
}

#[tokio::test]
async fn any_character_but_ack_counts_as_nak() {
    let (secs1, _events, mut peer) = host().await;
    let call = tokio::spawn({
        let secs1 = secs1.clone();
        async move { secs1.send(s10f1()).await }
    });
    peer.expect(ENQ, "ENQ").await;
    peer.grant().await;
    peer.write(b"?").await;
    peer.expect(ENQ, "ENQ of the retry").await;
    peer.grant().await;
    peer.write(&[ACK]).await;
    assert!(within(call).await.unwrap().is_ok());
    secs1.close().await;
}

#[tokio::test]
async fn without_eot_the_send_fails_after_the_retry_limit() {
    let (secs1, _events, mut peer) = host().await;
    let started = Instant::now();
    let call = tokio::spawn({
        let secs1 = secs1.clone();
        async move { secs1.send(s10f1()).await }
    });
    // RTY 2: the first try and two retries.
    for _ in 0..3 {
        peer.expect(ENQ, "ENQ").await;
    }
    let result = within(call).await.unwrap();
    assert!(
        matches!(
            result,
            Err(Error::SendFailed {
                stream: 10,
                function: 1
            })
        ),
        "{result:?}"
    );
    assert!(started.elapsed() >= fast().t2 * 3);
    peer.expect_silence(fast().t2 * 2).await;

    // The line is still usable.
    let call = tokio::spawn({
        let secs1 = secs1.clone();
        async move { secs1.send(s10f1()).await }
    });
    peer.recv_block().await;
    assert!(within(call).await.unwrap().is_ok());
    secs1.close().await;
}

#[tokio::test]
async fn without_ack_the_block_is_retried() {
    let (secs1, _events, mut peer) = host_with(|c| c.retry_limit = 0).await;
    let call = tokio::spawn({
        let secs1 = secs1.clone();
        async move { secs1.send(s10f1()).await }
    });
    peer.expect(ENQ, "ENQ").await;
    peer.grant().await;
    // No answer: with RTY 0 a single unacknowledged block fails the send.
    let result = within(call).await.unwrap();
    assert!(
        matches!(result, Err(Error::SendFailed { .. })),
        "{result:?}"
    );
    secs1.close().await;
}

#[tokio::test]
async fn in_contention_the_host_receives_first() {
    let (secs1, mut events, mut peer) = host().await;
    let call = tokio::spawn({
        let secs1 = secs1.clone();
        async move { secs1.send(s10f1()).await }
    });
    peer.expect(ENQ, "the host's ENQ").await;
    // The equipment wants to send too, and is the master.
    peer.write(&[ENQ]).await;
    peer.expect(EOT, "the host giving way").await;
    let s1f1 = Block::split(peer.header(1, 1, true, 0x0001_0001), &[]);
    peer.write(&s1f1[0].to_bytes()).await;
    peer.expect(ACK, "ACK").await;
    // Then the host sends its block.
    let block = peer.recv_block().await;
    assert_eq!((block.header.stream, block.header.function), (10, 1));
    assert!(within(call).await.unwrap().is_ok());
    let event = expect_event(&mut events, |e| matches!(e, Event::Primary(_))).await;
    let Event::Primary(incoming) = event else {
        unreachable!()
    };
    assert_eq!(incoming.message.name(), "S1F1");
    secs1.close().await;
}

#[tokio::test]
async fn in_contention_the_equipment_waits_for_eot() {
    let (secs1, _events, mut peer) = equipment().await;
    let call = tokio::spawn({
        let secs1 = secs1.clone();
        async move { secs1.send(s10f1()).await }
    });
    peer.expect(ENQ, "the equipment's ENQ").await;
    peer.write(&[ENQ]).await;
    // The master ignores the ENQ: the next character it sends is the block's length.
    let bytes = peer.grant().await;
    assert_eq!(bytes[0], 10, "the block, not an EOT");
    let h = Block::from_bytes(&bytes[1..]).unwrap().header;
    assert!(h.r_bit, "the equipment sends with R-bit 1");
    peer.write(&[ACK]).await;
    assert!(within(call).await.unwrap().is_ok());
    secs1.close().await;
}

#[tokio::test]
async fn a_received_block_is_acknowledged() {
    let (secs1, mut events, mut peer) = host().await;
    peer.send_block(&Block::split(peer.header(5, 1, true, 3), &[])[0])
        .await;
    let event = next_event(&mut events).await;
    let Event::Primary(incoming) = event else {
        panic!("{event:?}")
    };
    assert_eq!(incoming.message.name(), "S5F1");
    assert_eq!(incoming.header.system_bytes, 3);
    secs1.close().await;
}

#[tokio::test]
async fn characters_other_than_enq_are_ignored_while_idle() {
    let (secs1, mut events, mut peer) = host().await;
    peer.write(&[0x41, ACK, NAK, EOT]).await;
    peer.expect_silence(Duration::from_millis(200)).await;
    peer.send_block(&Block::split(peer.header(1, 1, true, 1), &[])[0])
        .await;
    expect_event(&mut events, |e| matches!(e, Event::Primary(_))).await;
    secs1.close().await;
}

#[tokio::test]
async fn noise_after_enq_is_cleared_before_eot() {
    // E4 R1-4.4: what arrives between ENQ and EOT must not be taken for the length byte.
    let (secs1, mut events, mut peer) = host().await;
    peer.write(&[ENQ, 0x41, 0x42]).await;
    peer.expect(EOT, "EOT").await;
    let answer = peer
        .send_raw_after_eot(&Block::split(peer.header(1, 1, true, 1), &[])[0].to_bytes())
        .await;
    assert_eq!(answer, ACK);
    expect_event(&mut events, |e| matches!(e, Event::Primary(_))).await;
    secs1.close().await;
}

#[tokio::test]
async fn a_bad_checksum_is_naked_once_the_sender_stops() {
    let (secs1, mut events, mut peer) = host().await;
    let mut bytes = Block::split(peer.header(1, 1, true, 1), &[])[0].to_bytes();
    let last = bytes.len() - 1;
    bytes[last] ^= 0xFF;
    peer.write(&[ENQ]).await;
    peer.expect(EOT, "EOT").await;
    peer.write(&bytes).await;
    // Trailing noise keeps the receiver listening; the NAK comes T1 after it stops.
    tokio::time::sleep(Duration::from_millis(50)).await;
    peer.write(&[0, 0, 0]).await;
    let sent = Instant::now();
    peer.expect(NAK, "NAK").await;
    assert!(sent.elapsed() >= fast().t1 - Duration::from_millis(20));
    expect_quiet(&mut events, Duration::from_millis(200)).await;

    // The sender retries; this time the block is good.
    peer.send_block(&Block::split(peer.header(1, 1, true, 1), &[])[0])
        .await;
    expect_event(&mut events, |e| matches!(e, Event::Primary(_))).await;
    secs1.close().await;
}

#[tokio::test]
async fn an_illegal_length_is_naked() {
    let (secs1, mut events, mut peer) = host().await;
    for length in [9u8, 255] {
        peer.write(&[ENQ]).await;
        peer.expect(EOT, "EOT").await;
        peer.write(&[length, 1, 2, 3]).await;
        peer.expect(NAK, "NAK").await;
    }
    expect_quiet(&mut events, Duration::from_millis(200)).await;
    secs1.close().await;
}

#[tokio::test]
async fn a_gap_above_t1_inside_a_block_is_naked() {
    let (secs1, mut events, mut peer) = host().await;
    let bytes = Block::split(peer.header(1, 1, true, 1), &[])[0].to_bytes();
    peer.write(&[ENQ]).await;
    peer.expect(EOT, "EOT").await;
    peer.write(&bytes[..5]).await;
    let stalled = Instant::now();
    peer.expect(NAK, "NAK").await;
    assert!(stalled.elapsed() >= fast().t1 - Duration::from_millis(20));
    // The rest arriving late is ignored, not taken for a block.
    peer.write(&bytes[5..]).await;
    expect_quiet(&mut events, Duration::from_millis(300)).await;
    secs1.close().await;
}

#[tokio::test]
async fn no_length_within_t2_is_naked() {
    let (secs1, _events, mut peer) = host().await;
    peer.write(&[ENQ]).await;
    peer.expect(EOT, "EOT").await;
    let granted = Instant::now();
    peer.expect(NAK, "NAK").await;
    assert!(granted.elapsed() >= fast().t2 - Duration::from_millis(20));
    secs1.close().await;
}

#[tokio::test]
async fn an_ack_followed_by_enq_is_both() {
    // E4 R1-4.3: the receiver acknowledges and at once asks to send.
    let (secs1, mut events, mut peer) = host().await;
    let call = tokio::spawn({
        let secs1 = secs1.clone();
        async move { secs1.send(s10f1()).await }
    });
    peer.expect(ENQ, "ENQ").await;
    peer.grant().await;
    peer.write(&[ACK, ENQ]).await;
    assert!(within(call).await.unwrap().is_ok());
    peer.expect(EOT, "EOT for the equipment's block").await;
    peer.write(&Block::split(peer.header(6, 11, true, 9), &[])[0].to_bytes())
        .await;
    peer.expect(ACK, "ACK").await;
    expect_event(&mut events, |e| matches!(e, Event::Primary(_))).await;
    secs1.close().await;
}

#[tokio::test]
async fn header_of_every_block_carries_the_message() {
    let (secs1, _events, mut peer) = host().await;
    let body = secs2::Item::binary(vec![0x5A; 600]);
    let call = tokio::spawn({
        let secs1 = secs1.clone();
        async move {
            secs1
                .send(Message::new(6, 11, false, Some(body)).unwrap())
                .await
        }
    });
    let (blocks, _) = peer.recv_message().await;
    assert_eq!(blocks.len(), 3);
    let first: Header = blocks[0].header;
    for (i, block) in blocks.iter().enumerate() {
        let h = block.header;
        assert_eq!(usize::from(h.block_number), i + 1);
        assert_eq!(h.e_bit, i == 2);
        assert_eq!(
            (h.system_bytes, h.stream, h.function, h.w_bit),
            (first.system_bytes, 6, 11, false)
        );
    }
    assert!(within(call).await.unwrap().is_ok());
    secs1.close().await;
}
