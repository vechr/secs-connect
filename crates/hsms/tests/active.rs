//! Active mode: E37.1 Table 2, row by row.

mod common;

use std::time::{Duration, Instant};

use common::*;
use hsms::{DisconnectReason, Error, Event, Hsms, SType, SelectStatus, State};
use secs2::Message;

#[tokio::test]
async fn row2_connect_and_send_select_req() {
    let (listener, addr) = equipment().await;
    let (hsms, mut events) = Hsms::start(active_config(addr)).await.unwrap();
    let mut peer = accept(&listener).await;

    let request = peer.recv().await;
    // Byte-exact: length 10, session 0xFFFF, bytes 2-3 zero, PType 0, SType 1.
    let bytes = request.to_bytes();
    assert_eq!(bytes[..10], [0, 0, 0, 10, 0xFF, 0xFF, 0, 0, 0, 1]);
    assert_eq!(hsms.state(), State::NotSelected);
    assert!(matches!(next_event(&mut events).await, Event::Connected { peer } if peer == addr));

    // Row 3: Select.rsp with zero status -> SELECTED.
    peer.send(&hsms::Frame::control(hsms::Header::select_rsp(
        SelectStatus::Ok,
        request.header.system_bytes,
    )))
    .await;
    selected(&hsms).await;
    assert_eq!(hsms.state(), State::Selected);
    assert_eq!(next_event(&mut events).await, Event::Selected);
    hsms.close().await;
}

async fn select_fails_then_retries(answer: impl AsyncFnOnce(&mut Peer), expect: &str) {
    let (listener, addr) = equipment().await;
    let (hsms, mut events) = Hsms::start(active_config(addr)).await.unwrap();
    let mut peer = accept(&listener).await;
    answer(&mut peer).await;

    peer.expect_closed().await;
    let closed_at = Instant::now();
    match expect_event(&mut events, |e| matches!(e, Event::Disconnected { .. })).await {
        Event::Disconnected {
            reason: DisconnectReason::SelectFailed(m),
        } => {
            assert!(m.contains(expect), "{m:?} should mention {expect:?}")
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(hsms.state(), State::NotConnected);

    // Row 4 action 2: start T5, then connect again.
    let mut again = accept(&listener).await;
    let waited = closed_at.elapsed();
    assert!(
        waited >= Duration::from_millis(150),
        "reconnected after {waited:?}, before T5"
    );
    again.answer_select(SelectStatus::Ok).await;
    selected(&hsms).await;
    hsms.close().await;
}

#[tokio::test]
async fn row4_1_t6_timeout_waiting_for_select_rsp() {
    select_fails_then_retries(
        async |peer| {
            peer.recv().await;
        },
        "T6",
    )
    .await;
}

#[tokio::test]
async fn row4_2_non_zero_select_status() {
    for status in [
        SelectStatus::AlreadyActive,
        SelectStatus::NotReady,
        SelectStatus::Exhausted,
    ] {
        let code = status.code().to_string();
        select_fails_then_retries(
            async move |peer| {
                peer.answer_select(status).await;
            },
            &code,
        )
        .await;
    }
}

#[tokio::test]
async fn row4_3_any_other_message_than_select_rsp() {
    select_fails_then_retries(
        async |peer| {
            let request = peer.recv().await;
            peer.send(&hsms::Frame::control(hsms::Header::control(
                SType::LinktestReq,
                request.header.system_bytes,
            )))
            .await;
        },
        "Linktest.req",
    )
    .await;
}

#[tokio::test]
async fn row4_3_select_rsp_for_another_transaction() {
    select_fails_then_retries(
        async |peer| {
            let request = peer.recv().await;
            peer.send(&hsms::Frame::control(hsms::Header::select_rsp(
                SelectStatus::Ok,
                request.header.system_bytes.wrapping_add(1),
            )))
            .await;
        },
        "system bytes",
    )
    .await;
}

#[tokio::test]
async fn row4_4_length_not_10() {
    select_fails_then_retries(
        async |peer| {
            peer.recv().await;
            peer.send_raw(&[0, 0, 0, 9]).await;
        },
        "shorter",
    )
    .await;
}

#[tokio::test]
async fn row4_6_t8_inside_select_rsp() {
    select_fails_then_retries(
        async |peer| {
            peer.recv().await;
            peer.send_raw(&[0, 0, 0, 10, 0xFF]).await; // and nothing more
        },
        "T8",
    )
    .await;
}

#[tokio::test]
async fn connect_refused_is_retried_every_t5() {
    // A port nobody listens on, then a listener appears on it.
    let (listener, addr) = equipment().await;
    drop(listener);
    let (hsms, mut events) = Hsms::start(active_config(addr)).await.unwrap();
    for _ in 0..2 {
        match next_event(&mut events).await {
            Event::Disconnected {
                reason: DisconnectReason::ConnectFailed(_),
            } => {}
            other => panic!("{other:?}"),
        }
    }
    let listener = tokio::net::TcpListener::bind(addr).await.unwrap();
    let mut peer = accept(&listener).await;
    peer.answer_select(SelectStatus::Ok).await;
    selected(&hsms).await;
    hsms.close().await;
}

#[tokio::test]
async fn row5_peer_closes_then_host_reconnects() {
    let (hsms, mut events, peer, listener) = selected_host().await;
    drop(peer);
    let e = expect_event(&mut events, |e| matches!(e, Event::Disconnected { .. })).await;
    assert_eq!(
        e,
        Event::Disconnected {
            reason: DisconnectReason::PeerClosed
        }
    );
    let mut again = accept(&listener).await;
    again.answer_select(SelectStatus::Ok).await;
    selected(&hsms).await;
    hsms.close().await;
}

#[tokio::test]
async fn row5_2_separate_req_from_peer() {
    let (hsms, mut events, mut peer, listener) = selected_host().await;
    peer.send(&hsms::Frame::control(hsms::Header::control(
        SType::SeparateReq,
        77,
    )))
    .await;
    peer.expect_closed().await;
    let e = expect_event(&mut events, |e| matches!(e, Event::Disconnected { .. })).await;
    assert_eq!(
        e,
        Event::Disconnected {
            reason: DisconnectReason::Separated
        }
    );
    // Separate ends the session, not the host: it connects again after T5.
    let mut again = accept(&listener).await;
    again.answer_select(SelectStatus::Ok).await;
    hsms.close().await;
}

#[tokio::test]
async fn row5_1_close_sends_separate_req() {
    let (hsms, mut events, mut peer, listener) = selected_host().await;
    hsms.close().await;
    let separate = peer.recv().await;
    assert_eq!(separate.header.stype, SType::SeparateReq);
    assert_eq!(separate.header.session_id, 0xFFFF);
    peer.expect_closed().await;
    assert_eq!(hsms.state(), State::Closed);
    let e = expect_event(&mut events, |e| matches!(e, Event::Disconnected { .. })).await;
    assert_eq!(
        e,
        Event::Disconnected {
            reason: DisconnectReason::Shutdown
        }
    );

    // Closed for good: no reconnect, calls fail with Closed.
    assert!(
        tokio::time::timeout(Duration::from_millis(500), listener.accept())
            .await
            .is_err()
    );
    let s1f1 = Message::new(1, 1, true, None).unwrap();
    assert!(matches!(hsms.send(s1f1).await, Err(Error::Closed)));
    assert!(matches!(hsms.wait_selected().await, Err(Error::Closed)));
    assert!(matches!(hsms.linktest().await, Err(Error::Closed)));
    hsms.close().await; // idempotent
}

#[tokio::test]
async fn events_end_after_close_even_while_a_reader_holds_a_handle() {
    let (hsms, events, _peer, _listener) = selected_host().await;
    // The usual pattern: a task owns a clone (to reply) and drains the events.
    let reader = tokio::spawn({
        let hsms = hsms.clone();
        let mut events = events;
        async move {
            let mut last = None;
            while let Some(event) = events.recv().await {
                last = Some(event);
            }
            drop(hsms);
            last
        }
    });
    hsms.close().await;
    let last = tokio::time::timeout(PROMPT, reader)
        .await
        .expect("the event stream ends after close")
        .unwrap();
    assert_eq!(
        last,
        Some(Event::Disconnected {
            reason: DisconnectReason::Shutdown
        })
    );
}

#[tokio::test]
async fn dropping_every_handle_closes_the_connection() {
    let (hsms, _events, mut peer, _listener) = selected_host().await;
    let clone = hsms.clone();
    drop(hsms);
    // One clone left: still connected.
    assert!(peer.recv_within(Duration::from_millis(300)).await.is_none());
    drop(clone);
    let separate = peer.recv().await;
    assert_eq!(separate.header.stype, SType::SeparateReq);
    peer.expect_closed().await;
}

#[tokio::test]
async fn close_while_connecting_stops_retrying() {
    let (listener, addr) = equipment().await;
    drop(listener);
    let (hsms, _events) = Hsms::start(active_config(addr)).await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    tokio::time::timeout(PROMPT, hsms.close())
        .await
        .expect("close is prompt");
    assert_eq!(hsms.state(), State::Closed);
}

#[tokio::test]
async fn invalid_config_is_refused() {
    let mut config = active_config("127.0.0.1:1".parse().unwrap());
    config.device_id = 0x8000;
    assert!(matches!(
        Hsms::start(config).await,
        Err(Error::InvalidConfig(_))
    ));
}
