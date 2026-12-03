//! Data transactions: reply matching by system bytes, T3, concurrency, and the edges.

mod common;

use std::collections::HashSet;
use std::time::Duration;

use common::*;
use hsms::{Error, Event, Frame, Header, RejectReason, SType};
use secs2::{Item, Message};

fn s1f3(svid: u32) -> Message {
    Message::new(1, 3, true, Some(Item::list([Item::u4(svid)]))).unwrap()
}

#[tokio::test]
async fn reply_is_matched_and_decoded() {
    let (hsms, _events, mut peer, _l) = selected_host().await;
    let call = tokio::spawn({
        let hsms = hsms.clone();
        async move { hsms.send(s1f3(1001)).await }
    });
    let primary = peer.recv().await;
    let h = primary.header;
    assert_eq!(
        (h.session_id, h.stream(), h.function(), h.w_bit()),
        (1, 1, 3, true)
    );
    assert_eq!(h.stype, SType::Data);
    assert_eq!(
        Item::decode(&primary.body).unwrap(),
        Item::list([Item::u4(1001)])
    );

    let body = Item::list([Item::ascii("IDLE")]).to_bytes().unwrap();
    peer.reply_to(&primary, body).await;
    let reply = call.await.unwrap().unwrap().unwrap();
    assert_eq!(reply.to_string(), r#"S1F4 <L [1] <A "IDLE">> ."#);
    hsms.close().await;
}

#[tokio::test]
async fn without_w_bit_nothing_is_awaited() {
    let (hsms, _events, mut peer, _l) = selected_host().await;
    let s6f11 = Message::new(10, 1, false, Some(Item::ascii("hello"))).unwrap();
    assert_eq!(hsms.send(s6f11).await.unwrap(), None);
    let frame = peer.recv().await;
    assert!(!frame.header.w_bit());
    assert_eq!((frame.header.stream(), frame.header.function()), (10, 1));
    hsms.close().await;
}

#[tokio::test]
async fn system_bytes_are_unique_per_transaction() {
    let (hsms, _events, mut peer, _l) = selected_host().await;
    let mut seen = HashSet::new();
    for _ in 0..20 {
        hsms.send(Message::new(1, 1, false, None).unwrap())
            .await
            .unwrap();
        assert!(seen.insert(peer.recv().await.header.system_bytes));
    }
    hsms.close().await;
}

#[tokio::test]
async fn t3_timeout_keeps_the_connection_and_late_reply_is_reported() {
    let (hsms, mut events, mut peer, _l) = selected_host().await;
    let started = std::time::Instant::now();
    let call = tokio::spawn({
        let hsms = hsms.clone();
        async move { hsms.send(s1f3(1)).await }
    });
    let primary = peer.recv().await;
    let result = call.await.unwrap();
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
    let waited = started.elapsed();
    assert!(
        waited >= Duration::from_millis(350),
        "T3 fired early: {waited:?}"
    );
    assert!(
        waited < Duration::from_secs(3),
        "T3 (400 ms) not enforced: {waited:?}"
    );
    // E37.1 row 6: the connection stays SELECTED.
    assert_eq!(hsms.state(), hsms::State::Selected);

    peer.reply_to(&primary, vec![]).await;
    match expect_event(&mut events, |e| matches!(e, Event::UnexpectedReply(_))).await {
        Event::UnexpectedReply(incoming) => assert_eq!(incoming.message.function(), 4),
        _ => unreachable!(),
    }
    hsms.close().await;
}

#[tokio::test]
async fn replies_in_any_order_reach_their_callers() {
    let (hsms, _events, mut peer, _l) = selected_host().await;
    let calls: Vec<_> = (0..3u32)
        .map(|i| {
            let hsms = hsms.clone();
            tokio::spawn(async move { hsms.send(s1f3(i)).await })
        })
        .collect();
    let mut primaries = Vec::new();
    for _ in 0..3 {
        primaries.push(peer.recv().await);
    }
    // Answer in reverse, each with the SVID it asked for.
    for p in primaries.iter().rev() {
        let svid = Item::decode(&p.body).unwrap().get(0).unwrap().clone();
        peer.reply_to(p, Item::list([svid]).to_bytes().unwrap())
            .await;
    }
    for (i, call) in calls.into_iter().enumerate() {
        let reply = call.await.unwrap().unwrap().unwrap();
        assert_eq!(
            reply.body().unwrap().get(0).and_then(Item::to_u64),
            Some(i as u64)
        );
    }
    hsms.close().await;
}

#[tokio::test]
async fn a_thousand_concurrent_transactions() {
    let (hsms, _events, peer, _l) =
        selected_host_with(|c| c.timeouts.t3 = Duration::from_secs(30)).await;
    // The equipment echoes every request's body in its reply, shuffled by batch.
    let echo = tokio::spawn(async move {
        let mut peer = peer;
        let mut batch = Vec::new();
        for n in 0..1000 {
            batch.push(peer.recv().await);
            if batch.len() == 7 || n == 999 {
                while let Some(p) = batch.pop() {
                    let body = p.body.clone();
                    peer.reply_to(&p, body).await;
                }
            }
        }
        peer
    });
    let calls: Vec<_> = (0..1000u32)
        .map(|i| {
            let hsms = hsms.clone();
            tokio::spawn(async move { (i, hsms.send(s1f3(i)).await) })
        })
        .collect();
    for call in calls {
        let (i, result) = call.await.unwrap();
        let reply = result.unwrap().unwrap();
        assert_eq!(
            reply.body(),
            Some(&Item::list([Item::u4(i)])),
            "transaction {i}"
        );
    }
    let _peer = echo.await.unwrap();
    hsms.close().await;
}

#[tokio::test]
async fn a_reply_for_another_stream_does_not_complete_the_transaction() {
    let (hsms, mut events, mut peer, _l) = selected_host().await;
    let call = tokio::spawn({
        let hsms = hsms.clone();
        async move { hsms.send(s1f3(1)).await }
    });
    let primary = peer.recv().await;
    // Same system bytes, but S2F4: not the reply to S1F3.
    peer.send(&Frame {
        header: Header::data(1, 2, 4, false, primary.header.system_bytes),
        body: vec![],
    })
    .await;
    expect_event(&mut events, |e| matches!(e, Event::UnexpectedReply(_))).await;
    // The real reply still completes it.
    peer.reply_to(&primary, vec![]).await;
    assert_eq!(call.await.unwrap().unwrap().unwrap().function(), 4);
    hsms.close().await;
}

#[tokio::test]
async fn equipment_primary_with_colliding_system_bytes_is_not_a_reply() {
    let (hsms, mut events, mut peer, _l) = selected_host().await;
    let call = tokio::spawn({
        let hsms = hsms.clone();
        async move { hsms.send(s1f3(1)).await }
    });
    let primary = peer.recv().await;
    // The equipment numbers its own primaries; this one happens to reuse our system bytes.
    peer.send(&Frame {
        header: Header::data(1, 1, 3, true, primary.header.system_bytes),
        body: Item::list([]).to_bytes().unwrap(),
    })
    .await;
    match expect_event(&mut events, |e| matches!(e, Event::Primary(_))).await {
        Event::Primary(incoming) => {
            assert_eq!(incoming.message.function(), 3);
            assert_eq!(incoming.header.system_bytes, primary.header.system_bytes);
        }
        _ => unreachable!(),
    }
    peer.reply_to(&primary, vec![]).await;
    assert_eq!(call.await.unwrap().unwrap().unwrap().function(), 4);
    hsms.close().await;
}

#[tokio::test]
async fn abort_reply_is_returned_to_the_caller() {
    let (hsms, _events, mut peer, _l) = selected_host().await;
    let call = tokio::spawn({
        let hsms = hsms.clone();
        async move { hsms.send(s1f3(1)).await }
    });
    let primary = peer.recv().await;
    peer.send(&Frame::control(Header::data(
        1,
        1,
        0,
        false,
        primary.header.system_bytes,
    )))
    .await;
    let reply = call.await.unwrap().unwrap().unwrap();
    assert!(reply.is_abort());
    assert_eq!(reply.name(), "S1F0");
    hsms.close().await;
}

#[tokio::test]
async fn reject_req_fails_the_transaction() {
    let (hsms, _events, mut peer, _l) = selected_host().await;
    let call = tokio::spawn({
        let hsms = hsms.clone();
        async move { hsms.send(s1f3(1)).await }
    });
    let primary = peer.recv().await;
    peer.send(&Frame::control(Header::reject(
        &primary.header,
        RejectReason::EntityNotSelected,
    )))
    .await;
    let result = call.await.unwrap();
    assert!(
        matches!(
            result,
            Err(Error::Rejected(RejectReason::EntityNotSelected))
        ),
        "{result:?}"
    );
    hsms.close().await;
}

#[tokio::test]
async fn undecodable_reply_is_a_decode_error() {
    let (hsms, _events, mut peer, _l) = selected_host().await;
    let call = tokio::spawn({
        let hsms = hsms.clone();
        async move { hsms.send(s1f3(1)).await }
    });
    let primary = peer.recv().await;
    peer.reply_to(&primary, vec![0xFF, 0x00]).await; // format code 077: undefined
    assert!(matches!(call.await.unwrap(), Err(Error::Decode(_))));
    // The connection survives a bad body.
    assert_eq!(hsms.state(), hsms::State::Selected);
    hsms.close().await;
}

#[tokio::test]
async fn connection_loss_fails_waiting_calls_at_once() {
    let (hsms, _events, mut peer, _l) =
        selected_host_with(|c| c.timeouts.t3 = Duration::from_secs(60)).await;
    let call = tokio::spawn({
        let hsms = hsms.clone();
        async move { hsms.send(s1f3(1)).await }
    });
    peer.recv().await;
    drop(peer);
    let result = tokio::time::timeout(PROMPT, call)
        .await
        .expect("not after T3")
        .unwrap();
    assert!(matches!(result, Err(Error::ConnectionLost)), "{result:?}");
    hsms.close().await;
}

#[tokio::test]
async fn cancelled_send_leaves_no_transaction_behind() {
    let (hsms, mut events, mut peer, _l) =
        selected_host_with(|c| c.timeouts.t3 = Duration::from_secs(60)).await;
    let call = tokio::spawn({
        let hsms = hsms.clone();
        async move { hsms.send(s1f3(1)).await }
    });
    let primary = peer.recv().await;
    call.abort();
    let _ = call.await;
    // The reply now has nobody waiting: reported, not swallowed.
    peer.reply_to(&primary, vec![]).await;
    expect_event(&mut events, |e| matches!(e, Event::UnexpectedReply(_))).await;
    hsms.close().await;
}

#[tokio::test]
async fn sending_while_not_selected_fails() {
    let (listener, addr) = equipment().await;
    let (hsms, _events) = hsms::Hsms::start(active_config(addr)).await.unwrap();
    assert!(matches!(hsms.send(s1f3(1)).await, Err(Error::NotSelected)));
    assert!(matches!(hsms.linktest().await, Err(Error::NotSelected)));
    drop(listener);
    hsms.close().await;
}

#[tokio::test]
async fn too_long_body_is_an_encode_error() {
    let (hsms, _events, _peer, _l) = selected_host().await;
    let huge = Message::new(7, 3, true, Some(Item::Binary(vec![0; 0x100_0000]))).unwrap();
    assert!(matches!(hsms.send(huge).await, Err(Error::Encode(_))));
    hsms.close().await;
}

#[tokio::test]
async fn incoming_primary_reply_and_abort() {
    let (hsms, mut events, mut peer, _l) = selected_host().await;
    // S5F1 W alarm report from device 1, system bytes 0x0000BEEF.
    let alarm = Item::list([
        Item::binary_byte(0x84),
        Item::u4(17),
        Item::ascii("T1 HIGH"),
    ]);
    peer.send(&Frame {
        header: Header::data(1, 5, 1, true, 0xBEEF),
        body: alarm.to_bytes().unwrap(),
    })
    .await;
    let incoming = match expect_event(&mut events, |e| matches!(e, Event::Primary(_))).await {
        Event::Primary(incoming) => incoming,
        _ => unreachable!(),
    };
    assert_eq!(incoming.message.body(), Some(&alarm));
    hsms.reply(&incoming, Some(Item::binary_byte(0)))
        .await
        .unwrap();

    let reply = peer.recv().await;
    assert_eq!(
        reply.to_bytes(),
        [
            0, 0, 0, 13, 0, 1, 5, 2, 0, 0, 0, 0, 0xBE, 0xEF, 0x21, 0x01, 0x00
        ],
        "S5F2 echoes session id and system bytes, W-bit clear"
    );

    // A primary without the W-bit cannot be answered.
    peer.send(&Frame {
        header: Header::data(1, 10, 1, false, 1),
        body: vec![],
    })
    .await;
    let no_wait = match expect_event(&mut events, |e| matches!(e, Event::Primary(_))).await {
        Event::Primary(incoming) => incoming,
        _ => unreachable!(),
    };
    assert!(matches!(
        hsms.reply(&no_wait, None).await,
        Err(Error::NoReplyExpected)
    ));
    assert!(matches!(
        hsms.abort(&no_wait).await,
        Err(Error::NoReplyExpected)
    ));

    // Abort: SxF0, no body.
    hsms.abort(&incoming).await.unwrap();
    let abort = peer.recv().await;
    assert_eq!((abort.header.stream(), abort.header.function()), (5, 0));
    assert_eq!(abort.header.system_bytes, 0xBEEF);
    assert!(abort.body.is_empty());
    hsms.close().await;
}

#[tokio::test]
async fn reply_echoes_the_session_id_even_with_the_high_bit_set() {
    // Some SECS-I/HSMS converters set the R-bit (high bit of the session id).
    let (hsms, mut events, mut peer, _l) = selected_host().await;
    peer.send(&Frame {
        header: Header {
            session_id: 0x8001,
            ..Header::data(1, 1, 1, true, 3)
        },
        body: vec![],
    })
    .await;
    let incoming = match expect_event(&mut events, |e| matches!(e, Event::Primary(_))).await {
        Event::Primary(incoming) => incoming,
        _ => unreachable!(),
    };
    assert_eq!(incoming.header.device_id(), 1);
    hsms.reply(&incoming, None).await.unwrap();
    assert_eq!(peer.recv().await.header.session_id, 0x8001);
    hsms.close().await;
}

#[tokio::test]
async fn bad_primary_body_is_reported() {
    let (hsms, mut events, mut peer, _l) = selected_host().await;
    peer.send(&Frame {
        header: Header::data(1, 6, 11, true, 4),
        body: vec![0x01],
    })
    .await;
    match expect_event(&mut events, |e| matches!(e, Event::BadBody { .. })).await {
        Event::BadBody { header, .. } => assert_eq!((header.stream(), header.function()), (6, 11)),
        _ => unreachable!(),
    }
    assert_eq!(hsms.state(), hsms::State::Selected);
    hsms.close().await;
}

#[tokio::test]
async fn quirk_match_replies_by_order() {
    for quirk in [false, true] {
        let (hsms, mut events, mut peer, _l) = selected_host_with(|c| {
            c.quirks.match_replies_by_order = quirk;
        })
        .await;
        let call = tokio::spawn({
            let hsms = hsms.clone();
            async move { hsms.send(s1f3(1)).await }
        });
        let primary = peer.recv().await;
        // The equipment does not echo the system bytes.
        peer.send(&Frame {
            header: Header::data(1, 1, 4, false, primary.header.system_bytes ^ 0xFFFF_0000),
            body: vec![],
        })
        .await;
        let result = call.await.unwrap();
        if quirk {
            assert_eq!(result.unwrap().unwrap().function(), 4);
        } else {
            assert!(matches!(result, Err(Error::ReplyTimeout { .. })));
            expect_event(&mut events, |e| matches!(e, Event::UnexpectedReply(_))).await;
        }
        hsms.close().await;
    }
}

#[tokio::test]
async fn quirk_order_matching_picks_the_oldest_of_the_right_kind() {
    let (hsms, _events, mut peer, _l) = selected_host_with(|c| {
        c.quirks.match_replies_by_order = true;
        c.timeouts.t3 = Duration::from_secs(10);
    })
    .await;
    let first = tokio::spawn({
        let hsms = hsms.clone();
        async move { hsms.send(s1f3(1)).await }
    });
    let p1 = peer.recv().await;
    let other = tokio::spawn({
        let hsms = hsms.clone();
        async move { hsms.send(Message::new(2, 13, true, None).unwrap()).await }
    });
    let p2 = peer.recv().await;
    let second = tokio::spawn({
        let hsms = hsms.clone();
        async move { hsms.send(s1f3(2)).await }
    });
    let _p3 = peer.recv().await;
    // Two S1F4 with garbage system bytes: oldest S1F3 first, then the next; S2F14 untouched.
    for tag in [1u32, 2] {
        peer.send(&Frame {
            header: Header::data(1, 1, 4, false, 0xDEAD_0000 + tag),
            body: Item::u4(tag).to_bytes().unwrap(),
        })
        .await;
    }
    assert_eq!(
        first.await.unwrap().unwrap().unwrap().body(),
        Some(&Item::u4(1))
    );
    assert_eq!(
        second.await.unwrap().unwrap().unwrap().body(),
        Some(&Item::u4(2))
    );
    peer.reply_to(&p2, vec![]).await;
    assert_eq!(other.await.unwrap().unwrap().unwrap().name(), "S2F14");
    let _ = p1;
    hsms.close().await;
}

async fn send_s9(peer: &mut Peer, function: u8, mhead: &Header) {
    peer.send(&Frame {
        header: Header::data(1, 9, function, false, 0x9999),
        body: Item::binary(mhead.to_bytes().to_vec()).to_bytes().unwrap(),
    })
    .await;
}

#[tokio::test]
async fn s9_naming_the_transaction_fails_it_at_once() {
    let (hsms, mut events, mut peer, _l) =
        selected_host_with(|c| c.timeouts.t3 = Duration::from_secs(60)).await;
    for (function, expected) in [
        (1, hsms::S9Error::UnrecognizedDeviceId),
        (3, hsms::S9Error::UnrecognizedStream),
        (5, hsms::S9Error::UnrecognizedFunction),
        (7, hsms::S9Error::IllegalData),
        (11, hsms::S9Error::DataTooLong),
    ] {
        let call = tokio::spawn({
            let hsms = hsms.clone();
            async move { hsms.send(Message::new(1, 21, true, None).unwrap()).await }
        });
        let primary = peer.recv().await;
        send_s9(&mut peer, function, &primary.header).await;
        let result = tokio::time::timeout(PROMPT, call)
            .await
            .expect("not after T3")
            .unwrap();
        assert!(
            matches!(result, Err(Error::Refused(s9)) if s9 == expected),
            "{result:?}"
        );
        // The S9 itself is still delivered.
        match expect_event(&mut events, |e| matches!(e, Event::Primary(_))).await {
            Event::Primary(incoming) => {
                assert_eq!(incoming.message.name(), format!("S9F{function}"))
            }
            _ => unreachable!(),
        }
    }
    hsms.close().await;
}

#[tokio::test]
async fn s9_that_names_something_else_fails_nothing() {
    let (hsms, mut events, mut peer, _l) = selected_host().await;
    let call = tokio::spawn({
        let hsms = hsms.clone();
        async move { hsms.send(s1f3(1)).await }
    });
    let primary = peer.recv().await;
    let h = primary.header;
    // Other system bytes; same system bytes but another message; S9F9 (whose header is the
    // equipment's own primary); an MHEAD of the wrong size.
    send_s9(
        &mut peer,
        5,
        &Header {
            system_bytes: h.system_bytes ^ 1,
            ..h
        },
    )
    .await;
    send_s9(&mut peer, 5, &Header::data(1, 2, 13, true, h.system_bytes)).await;
    send_s9(&mut peer, 9, &h).await;
    peer.send(&Frame {
        header: Header::data(1, 9, 5, false, 1),
        body: Item::binary(vec![0; 9]).to_bytes().unwrap(),
    })
    .await;
    for _ in 0..4 {
        expect_event(&mut events, |e| matches!(e, Event::Primary(_))).await;
    }
    peer.reply_to(&primary, vec![]).await;
    assert_eq!(call.await.unwrap().unwrap().unwrap().function(), 4);
    hsms.close().await;
}

#[tokio::test]
async fn reply_mask_flips_reply_header_bits_and_zero_restores_them() {
    let (hsms, mut events, mut peer, _l) = selected_host().await;
    let mut primary = async |system_bytes| {
        peer.send(&Frame::control(Header::data(1, 1, 1, true, system_bytes)))
            .await;
        match expect_event(&mut events, |e| matches!(e, Event::Primary(_))).await {
            Event::Primary(incoming) => incoming,
            _ => unreachable!(),
        }
    };
    // Flip the last system byte and the W-bit.
    let incoming = primary(4).await;
    hsms.set_reply_mask([0, 0, 0x80, 0, 0, 0, 0, 0, 0, 0x01]);
    hsms.reply(&incoming, None).await.unwrap();
    let incoming = primary(6).await;
    hsms.set_reply_mask([0; 10]);
    hsms.reply(&incoming, None).await.unwrap();

    let flipped = peer.recv().await.header;
    assert_eq!(
        (flipped.system_bytes, flipped.w_bit(), flipped.function()),
        (5, true, 2)
    );
    let plain = peer.recv().await.header;
    assert_eq!((plain.system_bytes, plain.w_bit()), (6, false));
    hsms.close().await;
}

#[tokio::test]
async fn send_raw_writes_the_bytes_as_they_are() {
    let (hsms, _events, mut peer, _l) = selected_host().await;
    let frame = Frame {
        header: Header::data(9, 2, 17, false, 0xDEAD),
        body: vec![0x01, 0x00],
    };
    hsms.send_raw(frame.to_bytes()).unwrap();
    assert_eq!(peer.recv().await, frame);
    hsms.close().await;
    assert!(matches!(hsms.send_raw(vec![1]), Err(Error::Closed)));
}
