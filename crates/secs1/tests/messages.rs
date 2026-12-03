//! The message protocol (SEMI E4 §6–7, Figure 4): blocking, reassembly, routing,
//! duplicates, reply matching and the T3/T4 timers.

mod common;

use std::collections::HashSet;
use std::time::Duration;

use common::*;
use secs1::{Block, DiscardReason, Error, Event, Header, MAX_MESSAGE_LENGTH, S9Error, State};
use secs2::{Item, Message};

fn s1f3(svid: u32) -> Message {
    Message::new(1, 3, true, Some(Item::list([Item::u4(svid)]))).unwrap()
}

fn encode(item: &Item) -> Vec<u8> {
    item.to_bytes().unwrap()
}

#[tokio::test]
async fn a_reply_is_matched_and_decoded() {
    let (secs1, _events, mut peer) = host().await;
    let call = tokio::spawn({
        let secs1 = secs1.clone();
        async move { secs1.send(s1f3(1001)).await }
    });
    let (blocks, data) = peer.recv_message().await;
    let h = blocks[0].header;
    assert_eq!((h.stream, h.function, h.w_bit), (1, 3, true));
    assert_eq!(Item::decode(&data).unwrap(), Item::list([Item::u4(1001)]));

    peer.reply_to(&h, &encode(&Item::list([Item::ascii("IDLE")])))
        .await;
    let reply = within(call).await.unwrap().unwrap().unwrap();
    assert_eq!(reply.to_string(), r#"S1F4 <L [1] <A "IDLE">> ."#);
    secs1.close().await;
}

#[tokio::test]
async fn a_multi_block_reply_is_reassembled() {
    let (secs1, _events, mut peer) = host().await;
    let call = tokio::spawn({
        let secs1 = secs1.clone();
        async move {
            secs1
                .send(Message::new(7, 5, true, Some(Item::ascii("RECIPE"))).unwrap())
                .await
        }
    });
    let (blocks, _) = peer.recv_message().await;
    let program = Item::list([Item::ascii("RECIPE"), Item::binary(vec![7; 1000])]);
    peer.reply_to(&blocks[0].header, &encode(&program)).await;
    let reply = within(call).await.unwrap().unwrap().unwrap();
    assert_eq!(reply.name(), "S7F6");
    assert_eq!(reply.body(), Some(&program));
    secs1.close().await;
}

#[tokio::test]
async fn a_multi_block_primary_is_reassembled() {
    let (secs1, mut events, mut peer) = host().await;
    let report = Item::list([Item::u4(1), Item::binary(vec![1; 700])]);
    peer.send_message(peer.header(6, 11, true, 0x10), &encode(&report))
        .await;
    let event = next_event(&mut events).await;
    let Event::Primary(incoming) = event else {
        panic!("{event:?}")
    };
    assert_eq!(incoming.message.name(), "S6F11");
    assert_eq!(incoming.message.body(), Some(&report));
    assert_eq!(incoming.header.block_number, 1);
    secs1.close().await;
}

#[tokio::test]
async fn interleaved_messages_are_kept_apart() {
    let (secs1, mut events, mut peer) = host().await;
    let a = Block::split(
        peer.header(6, 11, true, 1),
        &encode(&Item::binary(vec![1; 300])),
    );
    let b = Block::split(
        peer.header(5, 1, true, 2),
        &encode(&Item::binary(vec![2; 300])),
    );
    for block in [&a[0], &b[0], &a[1], &b[1]] {
        peer.send_block(block).await;
    }
    let mut names = Vec::new();
    for _ in 0..2 {
        let Event::Primary(incoming) = next_event(&mut events).await else {
            panic!("a primary")
        };
        names.push(incoming.message.name());
    }
    assert_eq!(names, ["S6F11", "S5F1"]);
    secs1.close().await;
}

#[tokio::test]
async fn system_bytes_are_unique_and_carry_the_source_id() {
    let (secs1, _events, mut peer) = host_with(|c| c.source_id = 0x0102).await;
    let mut seen = HashSet::new();
    for _ in 0..10 {
        let call = tokio::spawn({
            let secs1 = secs1.clone();
            async move { secs1.send(Message::new(10, 1, false, None).unwrap()).await }
        });
        let sb = peer.recv_block().await.header.system_bytes;
        within(call).await.unwrap().unwrap();
        assert_eq!(sb >> 16, 0x0102);
        assert_ne!(sb & 0xFFFF, 0, "transaction ids start at 1");
        assert!(seen.insert(sb));
    }
    secs1.close().await;
}

#[tokio::test]
async fn a_duplicate_block_is_dropped() {
    let (secs1, mut events, mut peer) = host().await;
    let block = &Block::split(peer.header(5, 1, true, 4), &[])[0];
    // The ACK got lost, so the sender sends the block again.
    peer.send_block(block).await;
    peer.send_block(block).await;
    expect_event(&mut events, |e| matches!(e, Event::Primary(_))).await;
    expect_quiet(&mut events, Duration::from_millis(200)).await;
    secs1.close().await;
}

#[tokio::test]
async fn duplicate_detection_can_be_turned_off() {
    let (secs1, mut events, mut peer) = host_with(|c| c.duplicate_detection = false).await;
    let block = &Block::split(peer.header(5, 1, true, 4), &[])[0];
    peer.send_block(block).await;
    peer.send_block(block).await;
    expect_event(&mut events, |e| matches!(e, Event::Primary(_))).await;
    expect_event(&mut events, |e| matches!(e, Event::Primary(_))).await;
    secs1.close().await;
}

#[tokio::test]
async fn a_wrong_device_id_or_r_bit_is_a_routing_error() {
    let (secs1, mut events, mut peer) = host().await;
    let wrong_device = Header {
        device_id: DEVICE + 1,
        ..peer.header(1, 1, true, 1)
    };
    let wrong_direction = Header {
        r_bit: false,
        ..peer.header(1, 1, true, 2)
    };
    for header in [wrong_device, wrong_direction] {
        // Still acknowledged: the block arrived correctly, it is just not for us.
        peer.send_block(&Block::split(header, &[])[0]).await;
        let event = next_event(&mut events).await;
        assert_eq!(
            event,
            Event::Discarded {
                header: Header { ..header },
                reason: DiscardReason::Routing
            }
        );
    }
    secs1.close().await;
}

#[tokio::test]
async fn a_block_out_of_sequence_is_discarded() {
    let (secs1, mut events, mut peer) = host().await;
    let blocks = Block::split(peer.header(6, 11, true, 5), &[0; 600]);
    peer.send_block(&blocks[0]).await;
    peer.send_block(&blocks[2]).await;
    let event = next_event(&mut events).await;
    assert!(
        matches!(event, Event::Discarded { reason: DiscardReason::Unexpected, header } if header.block_number == 3),
        "{event:?}"
    );
    secs1.close().await;
}

#[tokio::test]
async fn t4_discards_an_unfinished_message() {
    let (secs1, mut events, mut peer) = host().await;
    let blocks = Block::split(peer.header(6, 11, true, 6), &[0; 300]);
    peer.send_block(&blocks[0]).await;
    let event = next_event(&mut events).await;
    assert_eq!(
        event,
        Event::Discarded {
            header: blocks[0].header,
            reason: DiscardReason::InterBlockTimeout
        }
    );
    // The late block is no longer expected.
    peer.send_block(&blocks[1]).await;
    let event = next_event(&mut events).await;
    assert!(
        matches!(
            event,
            Event::Discarded {
                reason: DiscardReason::Unexpected,
                ..
            }
        ),
        "{event:?}"
    );
    secs1.close().await;
}

#[tokio::test]
async fn t3_fails_the_call_and_a_late_reply_is_reported() {
    let (secs1, mut events, mut peer) = host().await;
    let call = tokio::spawn({
        let secs1 = secs1.clone();
        async move { secs1.send(s1f3(1)).await }
    });
    let primary = peer.recv_block().await.header;
    let result = within(call).await.unwrap();
    assert!(
        matches!(
            result,
            Err(Error::ReplyTimeout {
                stream: 1,
                function: 3
            })
        ),
        "{result:?}"
    );
    peer.reply_to(&primary, &encode(&Item::list([]))).await;
    let event = next_event(&mut events).await;
    assert!(
        matches!(&event, Event::UnexpectedReply(i) if i.message.name() == "S1F4"),
        "{event:?}"
    );
    assert_eq!(secs1.state(), State::Connected);
    secs1.close().await;
}

#[tokio::test]
async fn the_first_reply_block_stops_t3() {
    let (secs1, _events, mut peer) = host_with(|c| {
        c.timeouts.t3 = Duration::from_millis(300);
        c.timeouts.t4 = Duration::from_millis(400);
    })
    .await;
    let call = tokio::spawn({
        let secs1 = secs1.clone();
        async move { secs1.send(s1f3(1)).await }
    });
    let primary = peer.recv_block().await.header;
    let reply = Header {
        r_bit: true,
        function: 4,
        w_bit: false,
        ..primary
    };
    let blocks = Block::split(reply, &encode(&Item::binary(vec![3; 600])));
    // Three blocks, 250 ms apart: well past T3 in total, each within T4.
    for block in &blocks {
        peer.send_block(block).await;
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let reply = within(call).await.unwrap().unwrap().unwrap();
    assert_eq!(reply.name(), "S1F4");
    secs1.close().await;
}

#[tokio::test]
async fn t4_inside_a_reply_fails_the_call() {
    let (secs1, mut events, mut peer) = host().await;
    let call = tokio::spawn({
        let secs1 = secs1.clone();
        async move { secs1.send(s1f3(1)).await }
    });
    let primary = peer.recv_block().await.header;
    let reply = Header {
        r_bit: true,
        function: 4,
        w_bit: false,
        ..primary
    };
    peer.send_block(&Block::split(reply, &[0; 300])[0]).await;
    let result = within(call).await.unwrap();
    assert!(
        matches!(
            result,
            Err(Error::ReplyDiscarded(DiscardReason::InterBlockTimeout))
        ),
        "{result:?}"
    );
    expect_event(&mut events, |e| matches!(e, Event::Discarded { .. })).await;
    secs1.close().await;
}

#[tokio::test]
async fn an_abort_is_a_reply() {
    let (secs1, _events, mut peer) = host().await;
    let call = tokio::spawn({
        let secs1 = secs1.clone();
        async move { secs1.send(s1f3(1)).await }
    });
    let primary = peer.recv_block().await.header;
    let abort = Header {
        r_bit: true,
        function: 0,
        w_bit: false,
        ..primary
    };
    peer.send_block(&Block::split(abort, &[])[0]).await;
    let reply = within(call).await.unwrap().unwrap().unwrap();
    assert!(reply.is_abort());
    secs1.close().await;
}

#[tokio::test]
async fn a_stream_9_refusal_fails_the_call_at_once() {
    let (secs1, mut events, mut peer) = host().await;
    let call = tokio::spawn({
        let secs1 = secs1.clone();
        async move { secs1.send(s1f3(1)).await }
    });
    let primary = peer.recv_block().await.header;
    let s9f7 = Item::binary(primary.to_bytes().to_vec());
    peer.send_message(peer.header(9, 7, false, 0x77), &encode(&s9f7))
        .await;
    let result = within(call).await.unwrap();
    assert!(
        matches!(result, Err(Error::Refused(S9Error::IllegalData))),
        "{result:?}"
    );
    expect_event(
        &mut events,
        |e| matches!(e, Event::Primary(i) if i.message.name() == "S9F7"),
    )
    .await;
    secs1.close().await;
}

#[tokio::test]
async fn reply_and_abort_echo_the_primary() {
    let (secs1, mut events, mut peer) = host().await;
    for (sb, abort) in [(0x21, false), (0x22, true)] {
        peer.send_block(&Block::split(peer.header(1, 1, true, sb), &[])[0])
            .await;
        let Event::Primary(incoming) = next_event(&mut events).await else {
            panic!("a primary")
        };
        let call = tokio::spawn({
            let secs1 = secs1.clone();
            async move {
                if abort {
                    secs1.abort(&incoming).await
                } else {
                    let body = Item::list([Item::ascii("OVEN"), Item::ascii("1.0")]);
                    secs1.reply(&incoming, Some(body)).await
                }
            }
        });
        let (blocks, data) = peer.recv_message().await;
        let h = blocks[0].header;
        assert_eq!(
            (h.r_bit, h.device_id, h.stream, h.w_bit, h.system_bytes),
            (false, DEVICE, 1, false, sb)
        );
        assert_eq!(h.function, if abort { 0 } else { 2 });
        assert_eq!(data.is_empty(), abort);
        within(call).await.unwrap().unwrap();
    }
    secs1.close().await;
}

#[tokio::test]
async fn reply_needs_a_w_bit() {
    let (secs1, mut events, mut peer) = host().await;
    peer.send_block(&Block::split(peer.header(6, 11, false, 1), &[])[0])
        .await;
    let Event::Primary(incoming) = next_event(&mut events).await else {
        panic!("a primary")
    };
    assert!(matches!(
        secs1.reply(&incoming, None).await,
        Err(Error::NoReplyExpected)
    ));
    assert!(matches!(
        secs1.abort(&incoming).await,
        Err(Error::NoReplyExpected)
    ));
    secs1.close().await;
}

#[tokio::test]
async fn a_message_longer_than_the_maximum_is_discarded() {
    let (secs1, mut events, mut peer) = host_with(|c| c.max_message_length = 300).await;
    peer.send_message(peer.header(6, 11, true, 8), &[0; 600])
        .await;
    let event = next_event(&mut events).await;
    assert!(
        matches!(
            event,
            Event::Discarded {
                reason: DiscardReason::TooLong,
                ..
            }
        ),
        "{event:?}"
    );
    secs1.close().await;
}

#[tokio::test]
async fn a_bad_body_is_reported() {
    let (secs1, mut events, mut peer) = host().await;
    peer.send_block(&Block::split(peer.header(1, 1, true, 1), &[0xFF, 0xFF])[0])
        .await;
    let event = next_event(&mut events).await;
    assert!(matches!(event, Event::BadBody { .. }), "{event:?}");
    secs1.close().await;
}

#[tokio::test]
async fn a_body_longer_than_secs_i_allows_is_refused() {
    let (secs1, _events, _peer) = host().await;
    let body = Item::binary(vec![0; MAX_MESSAGE_LENGTH]);
    let result = secs1
        .send(Message::new(6, 11, false, Some(body)).unwrap())
        .await;
    assert!(
        matches!(result, Err(Error::MessageTooLong(_))),
        "{result:?}"
    );
    secs1.close().await;
}

#[tokio::test]
async fn the_end_of_an_attached_stream_closes_the_handle() {
    let (secs1, mut events, peer) = host().await;
    drop(peer);
    let event = next_event(&mut events).await;
    assert!(matches!(event, Event::Disconnected { .. }), "{event:?}");
    assert!(events.recv().await.is_none(), "the event stream ends");
    assert_eq!(secs1.state(), State::Closed);
    assert!(matches!(
        secs1.send(Message::new(1, 1, true, None).unwrap()).await,
        Err(Error::Closed)
    ));
}

#[tokio::test]
async fn close_fails_a_waiting_call() {
    let (secs1, _events, mut peer) = host().await;
    let call = tokio::spawn({
        let secs1 = secs1.clone();
        async move { secs1.send(s1f3(1)).await }
    });
    peer.recv_block().await;
    secs1.close().await;
    let result = within(call).await.unwrap();
    assert!(matches!(result, Err(Error::Closed)), "{result:?}");
}
