//! Passive mode: E37.1 Table 1, row by row, and R1-2 (one connection at a time).

mod common;

use std::time::{Duration, Instant};

use common::*;
use hsms::{DisconnectReason, Error, Event, Frame, Header, Hsms, SType, SelectStatus, State};
use secs2::Message;

async fn passive_host() -> (Hsms, hsms::Events, std::net::SocketAddr) {
    let (hsms, events) = Hsms::start(passive_config()).await.unwrap();
    let addr = hsms.local_addr().expect("passive mode has a local address");
    assert_eq!(hsms.state(), State::NotConnected);
    (hsms, events, addr)
}

#[tokio::test]
async fn row3_select_req_is_answered_with_status_zero() {
    let (hsms, mut events, addr) = passive_host().await;
    let mut peer = Peer::connect(addr).await;
    expect_event(&mut events, |e| matches!(e, Event::Connected { .. })).await;
    assert_eq!(hsms.state(), State::NotSelected);

    let response = peer.select(0x0A0B0C0D).await;
    // Byte-exact Select.rsp: session 0xFFFF, status 0, SType 2, echoed system bytes.
    assert_eq!(
        response.to_bytes(),
        [0, 0, 0, 10, 0xFF, 0xFF, 0, 0, 0, 2, 0x0A, 0x0B, 0x0C, 0x0D]
    );
    selected(&hsms).await;
    expect_event(&mut events, |e| matches!(e, Event::Selected)).await;

    // And data flows: the equipment sends S1F1 W, the host can send too.
    let reply = tokio::spawn({
        let hsms = hsms.clone();
        async move { hsms.send(Message::new(1, 1, true, None).unwrap()).await }
    });
    let primary = peer.recv().await;
    assert_eq!((primary.header.stream(), primary.header.function()), (1, 1));
    peer.reply_to(&primary, vec![0x01, 0x00]).await;
    assert_eq!(reply.await.unwrap().unwrap().unwrap().function(), 2);
    hsms.close().await;
}

#[tokio::test]
async fn row4_1_t7_timeout_waiting_for_select_req() {
    let (hsms, mut events, addr) = passive_host().await;
    let started = Instant::now();
    let mut peer = Peer::connect(addr).await;
    peer.expect_closed().await;
    assert!(
        started.elapsed() >= Duration::from_millis(250),
        "closed before T7"
    );
    match expect_event(&mut events, |e| matches!(e, Event::Disconnected { .. })).await {
        Event::Disconnected {
            reason: DisconnectReason::SelectFailed(m),
        } => assert!(m.contains("T7"), "{m}"),
        other => panic!("{other:?}"),
    }
    // Back to listening: a new connection is accepted and can select.
    let mut again = Peer::connect(addr).await;
    assert_eq!(again.select(1).await.header.byte3, 0);
    selected(&hsms).await;
    hsms.close().await;
}

#[tokio::test]
async fn row4_3_data_before_select_closes() {
    let (hsms, mut events, addr) = passive_host().await;
    let mut peer = Peer::connect(addr).await;
    peer.send(&Frame::control(Header::data(1, 1, 1, true, 5)))
        .await;
    peer.expect_closed().await;
    match expect_event(&mut events, |e| matches!(e, Event::Disconnected { .. })).await {
        Event::Disconnected {
            reason: DisconnectReason::SelectFailed(m),
        } => {
            assert!(m.contains("S1F1"), "{m}")
        }
        other => panic!("{other:?}"),
    }
    hsms.close().await;
}

#[tokio::test]
async fn row4_3_linktest_before_select_closes() {
    let (hsms, _events, addr) = passive_host().await;
    let mut peer = Peer::connect(addr).await;
    peer.send(&Frame::control(Header::control(SType::LinktestReq, 5)))
        .await;
    peer.expect_closed().await;
    hsms.close().await;
}

#[tokio::test]
async fn row4_5_bad_length_before_select_closes() {
    let (hsms, _events, addr) = passive_host().await;
    let mut peer = Peer::connect(addr).await;
    peer.send_raw(&[0, 0, 0, 3]).await;
    peer.expect_closed().await;
    hsms.close().await;
}

#[tokio::test]
async fn r1_2_second_connection_is_closed_at_once() {
    let (hsms, _events, addr) = passive_host().await;
    let mut first = Peer::connect(addr).await;
    first.select(1).await;
    selected(&hsms).await;

    let mut second = Peer::connect(addr).await;
    second.expect_closed().await;

    // The first is untouched.
    assert_eq!(hsms.state(), State::Selected);
    first
        .send(&Frame::control(Header::control(SType::LinktestReq, 9)))
        .await;
    assert_eq!(first.recv().await.header.stype, SType::LinktestRsp);
    hsms.close().await;
}

#[tokio::test]
async fn accepts_again_after_the_equipment_disconnects() {
    let (hsms, mut events, addr) = passive_host().await;
    let mut first = Peer::connect(addr).await;
    first.select(1).await;
    selected(&hsms).await;
    drop(first);
    expect_event(&mut events, |e| {
        matches!(
            e,
            Event::Disconnected {
                reason: DisconnectReason::PeerClosed
            }
        )
    })
    .await;

    let mut second = Peer::connect(addr).await;
    assert_eq!(second.select(2).await.header.byte3, 0);
    selected(&hsms).await;
    hsms.close().await;
}

#[tokio::test]
async fn close_stops_listening() {
    let (hsms, _events, addr) = passive_host().await;
    hsms.close().await;
    assert_eq!(hsms.state(), State::Closed);
    // The listener is gone: connecting fails, or is closed without an answer.
    if let Ok(stream) = tokio::net::TcpStream::connect(addr).await {
        let mut peer = Peer::new(stream);
        peer.expect_closed().await;
    }
}

#[tokio::test]
async fn bind_failure_is_reported() {
    let taken = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut config = passive_config();
    config.mode = hsms::Mode::Passive {
        local: taken.local_addr().unwrap(),
    };
    assert!(matches!(Hsms::start(config).await, Err(Error::Bind(_))));
}

#[tokio::test]
async fn passive_host_answers_select_while_selected_with_status_1() {
    let (hsms, _events, addr) = passive_host().await;
    let mut peer = Peer::connect(addr).await;
    peer.select(1).await;
    selected(&hsms).await;
    let again = peer.select(2).await;
    assert_eq!(again.header.stype, SType::SelectRsp);
    assert_eq!(
        SelectStatus::from_code(again.header.byte3),
        SelectStatus::AlreadyActive
    );
    assert_eq!(again.header.system_bytes, 2);
    assert_eq!(hsms.state(), State::Selected);
    hsms.close().await;
}
