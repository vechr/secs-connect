//! Control messages and protocol violations while SELECTED (E37.1 §7, Tables 1–2 row 5).

mod common;

use std::time::Duration;

use common::*;
use hsms::{
    DisconnectReason, Error, Event, Frame, Header, RejectReason, SType, SelectStatus, State,
};

#[tokio::test]
async fn linktest_req_from_the_equipment_is_answered() {
    let (hsms, _events, mut peer, _l) = selected_host().await;
    peer.send(&Frame::control(Header::control(SType::LinktestReq, 0x55)))
        .await;
    let rsp = peer.recv().await;
    assert_eq!(
        rsp.to_bytes(),
        [0, 0, 0, 10, 0xFF, 0xFF, 0, 0, 0, 6, 0, 0, 0, 0x55]
    );
    hsms.close().await;
}

#[tokio::test]
async fn host_linktest_round_trip() {
    let (hsms, _events, mut peer, _l) = selected_host().await;
    let call = tokio::spawn({
        let hsms = hsms.clone();
        async move { hsms.linktest().await }
    });
    let req = peer.recv().await;
    assert_eq!(req.header.stype, SType::LinktestReq);
    assert_eq!(req.header.session_id, 0xFFFF);
    peer.send(&Frame::control(Header::control(
        SType::LinktestRsp,
        req.header.system_bytes,
    )))
    .await;
    assert!(call.await.unwrap().is_ok());
    hsms.close().await;
}

#[tokio::test]
async fn row5_3_t6_without_linktest_rsp_closes() {
    let (hsms, mut events, mut peer, listener) = selected_host().await;
    let result = hsms.linktest().await;
    assert!(matches!(result, Err(Error::LinktestTimeout)), "{result:?}");
    assert_eq!(peer.recv().await.header.stype, SType::LinktestReq);
    peer.expect_closed().await;
    let e = expect_event(&mut events, |e| matches!(e, Event::Disconnected { .. })).await;
    assert_eq!(
        e,
        Event::Disconnected {
            reason: DisconnectReason::LinktestTimeout
        }
    );
    // And reconnects.
    let mut again = accept(&listener).await;
    again.answer_select(SelectStatus::Ok).await;
    selected(&hsms).await;
    hsms.close().await;
}

#[tokio::test]
async fn periodic_linktest() {
    let (hsms, _events, mut peer, _l) =
        selected_host_with(|c| c.timeouts.linktest = Some(Duration::from_millis(100))).await;
    for _ in 0..3 {
        let req = peer.recv().await;
        assert_eq!(req.header.stype, SType::LinktestReq);
        peer.send(&Frame::control(Header::control(
            SType::LinktestRsp,
            req.header.system_bytes,
        )))
        .await;
    }
    assert_eq!(hsms.state(), State::Selected);
    hsms.close().await;
}

#[tokio::test]
async fn unanswered_periodic_linktest_closes() {
    let (hsms, mut events, mut peer, _l) =
        selected_host_with(|c| c.timeouts.linktest = Some(Duration::from_millis(100))).await;
    assert_eq!(peer.recv().await.header.stype, SType::LinktestReq);
    peer.expect_closed().await;
    expect_event(&mut events, |e| {
        matches!(
            e,
            Event::Disconnected {
                reason: DisconnectReason::LinktestTimeout
            }
        )
    })
    .await;
    hsms.close().await;
}

#[tokio::test]
async fn select_req_while_selected_gets_status_1() {
    let (hsms, _events, mut peer, _l) = selected_host().await;
    let rsp = peer.select(42).await;
    assert_eq!(
        rsp.to_bytes(),
        [0, 0, 0, 10, 0xFF, 0xFF, 0, 1, 0, 2, 0, 0, 0, 42]
    );
    assert_eq!(hsms.state(), State::Selected);
    hsms.close().await;
}

async fn expect_reject(peer: &mut Peer, rejected: &Header, reason: RejectReason, byte2: u8) {
    let reject = peer.recv().await;
    assert_eq!(reject.header.stype, SType::RejectReq, "{}", reject.header);
    assert_eq!(reject.header.system_bytes, rejected.system_bytes);
    assert_eq!(RejectReason::from_code(reject.header.byte3), reason);
    assert_eq!(reject.header.byte2, byte2);
}

#[tokio::test]
async fn response_for_no_open_transaction_is_rejected_with_reason_3() {
    let (hsms, _events, mut peer, _l) = selected_host().await;
    for stype in [SType::LinktestRsp, SType::SelectRsp, SType::DeselectRsp] {
        let h = Header::control(stype, 0x99);
        peer.send(&Frame::control(h)).await;
        expect_reject(
            &mut peer,
            &h,
            RejectReason::TransactionNotOpen,
            stype.code(),
        )
        .await;
    }
    assert_eq!(hsms.state(), State::Selected);
    hsms.close().await;
}

#[tokio::test]
async fn deselect_and_undefined_stypes_are_rejected_with_reason_1() {
    let (hsms, _events, mut peer, _l) = selected_host().await;
    for stype in [
        SType::DeselectReq,
        SType::Other(8),
        SType::Other(10),
        SType::Other(255),
    ] {
        let h = Header::control(stype, 7);
        peer.send(&Frame::control(h)).await;
        expect_reject(&mut peer, &h, RejectReason::STypeNotSupported, stype.code()).await;
    }
    assert_eq!(hsms.state(), State::Selected);
    hsms.close().await;
}

#[tokio::test]
async fn foreign_ptype_is_rejected_with_reason_2() {
    let (hsms, mut events, mut peer, _l) = selected_host().await;
    let h = Header {
        ptype: 1,
        ..Header::data(1, 1, 1, true, 8)
    };
    peer.send(&Frame {
        header: h,
        body: vec![1, 2, 3],
    })
    .await;
    expect_reject(&mut peer, &h, RejectReason::PTypeNotSupported, 1).await;
    // Not delivered as a message.
    expect_quiet(&mut events, Duration::from_millis(200)).await;
    hsms.close().await;
}

#[tokio::test]
async fn stray_reject_is_reported() {
    let (hsms, mut events, mut peer, _l) = selected_host().await;
    let h = Header::reject(
        &Header::data(1, 1, 1, true, 0x1234),
        RejectReason::TransactionNotOpen,
    );
    peer.send(&Frame::control(h)).await;
    match expect_event(&mut events, |e| matches!(e, Event::RejectReceived { .. })).await {
        Event::RejectReceived { header } => assert_eq!(header.system_bytes, 0x1234),
        _ => unreachable!(),
    }
    hsms.close().await;
}

async fn protocol_violation_closes(bytes: &[u8], expect: &str) {
    let (hsms, mut events, mut peer, listener) =
        selected_host_with(|c| c.max_message_length = 1000).await;
    peer.send_raw(bytes).await;
    peer.expect_closed().await;
    match expect_event(&mut events, |e| matches!(e, Event::Disconnected { .. })).await {
        Event::Disconnected {
            reason: DisconnectReason::Protocol(m),
        } => {
            assert!(m.contains(expect), "{m:?} should mention {expect:?}")
        }
        other => panic!("{other:?}"),
    }
    assert_ne!(hsms.state(), State::Selected);
    let mut again = accept(&listener).await;
    again.answer_select(SelectStatus::Ok).await;
    selected(&hsms).await;
    hsms.close().await;
}

#[tokio::test]
async fn row5_4_length_below_10() {
    protocol_violation_closes(&[0, 0, 0, 4, 1, 2, 3, 4], "shorter").await;
}

#[tokio::test]
async fn row5_5_length_above_the_maximum() {
    protocol_violation_closes(&[0, 0, 3, 0xE9], "exceeds").await;
}

#[tokio::test]
async fn row5_7_t8_inside_a_message() {
    // Header complete, body promised but never sent.
    protocol_violation_closes(&[0, 0, 0, 20, 0, 1, 1, 1, 0, 0, 0, 0, 0, 1], "T8").await;
}

#[tokio::test]
async fn many_messages_in_one_tcp_segment() {
    let (hsms, mut events, mut peer, _l) = selected_host().await;
    let mut bytes = Vec::new();
    for sb in 1..=5u32 {
        bytes.extend(
            Frame {
                header: Header::data(1, 6, 11, false, sb),
                body: vec![0x01, 0x00],
            }
            .to_bytes(),
        );
    }
    peer.send_raw(&bytes).await;
    for sb in 1..=5u32 {
        match next_event(&mut events).await {
            Event::Primary(incoming) => assert_eq!(incoming.header.system_bytes, sb),
            other => panic!("{other:?}"),
        }
    }
    hsms.close().await;
}

#[tokio::test]
async fn message_split_across_many_segments() {
    let (hsms, mut events, mut peer, _l) = selected_host().await;
    let frame = Frame {
        header: Header::data(1, 6, 11, false, 9),
        body: secs2::Item::ascii("x".repeat(500)).to_bytes().unwrap(),
    };
    for chunk in frame.to_bytes().chunks(7) {
        peer.send_raw(chunk).await;
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    match next_event(&mut events).await {
        Event::Primary(incoming) => assert_eq!(incoming.message.body().unwrap().len(), 500),
        other => panic!("{other:?}"),
    }
    hsms.close().await;
}
