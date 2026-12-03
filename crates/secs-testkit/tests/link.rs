//! The equipment's HSMS-SS, byte by byte, against a raw TCP peer playing the host.

mod common;

use std::time::{Duration, Instant};

use common::*;
use hsms::{Frame, Header, RejectReason, SType, SelectStatus, read_frame};
use secs2::Item;
use secs_testkit::Error;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

struct Peer(TcpStream);

impl Peer {
    async fn connect(eq: &secs_testkit::Equipment) -> Peer {
        Peer(TcpStream::connect(eq.addr()).await.unwrap())
    }

    async fn send(&mut self, frame: Frame) {
        self.0.write_all(&frame.to_bytes()).await.unwrap();
    }

    async fn recv(&mut self) -> Frame {
        tokio::time::timeout(PROMPT, read_frame(&mut self.0, u32::MAX, PROMPT))
            .await
            .expect("a frame within PROMPT")
            .expect("a well-formed frame")
            .expect("a frame, not EOF")
    }

    /// Waits for the equipment to close; returns how long it took.
    async fn closed(&mut self) -> Duration {
        let started = Instant::now();
        let mut buf = [0u8; 64];
        loop {
            match tokio::time::timeout(PROMPT, self.0.read(&mut buf)).await {
                Err(_) => panic!("the equipment did not close the connection"),
                Ok(Ok(0)) | Ok(Err(_)) => return started.elapsed(),
                Ok(Ok(_)) => {}
            }
        }
    }

    async fn select(&mut self, system: u32) -> Frame {
        self.send(Frame::control(Header::control(SType::SelectReq, system)))
            .await;
        self.recv().await
    }
}

fn data(stream: u8, function: u8, w: bool, system: u32, body: Option<Item>) -> Frame {
    Frame {
        header: Header::data(0, stream, function, w, system),
        body: body.map(|b| b.to_bytes().unwrap()).unwrap_or_default(),
    }
}

#[tokio::test]
async fn select_linktest_and_data() {
    let eq = start(tool()).await;
    let mut peer = Peer::connect(&eq).await;

    // Data before select: Reject.req reason 4, byte 2 = the SType (0).
    peer.send(data(1, 1, true, 7, None)).await;
    let reject = peer.recv().await;
    assert_eq!(
        reject.header,
        Header::reject(
            &Header::data(0, 1, 1, true, 7),
            RejectReason::EntityNotSelected
        )
    );
    assert_eq!(reject.header.to_bytes(), [0, 0, 0, 4, 0, 7, 0, 0, 0, 7]);

    let rsp = peer.select(0x1234).await;
    assert_eq!(
        rsp.to_bytes(),
        [0, 0, 0, 10, 0xFF, 0xFF, 0, 0, 0, 2, 0, 0, 0x12, 0x34]
    );
    eq.wait_selected().await.unwrap();
    // Select again: status 1, session kept.
    assert_eq!(
        peer.select(5).await.header,
        Header::select_rsp(SelectStatus::AlreadyActive, 5)
    );

    peer.send(Frame::control(Header::control(SType::LinktestReq, 0x55)))
        .await;
    assert_eq!(
        peer.recv().await.header,
        Header::control(SType::LinktestRsp, 0x55)
    );

    peer.send(data(1, 1, true, 0xBEEF, None)).await;
    let reply = peer.recv().await;
    assert_eq!(reply.header, Header::data(0, 1, 2, false, 0xBEEF));
    assert_eq!(
        Item::decode(&reply.body).unwrap(),
        item(r#"<L [2] <A "SIM-7"> <A "2.1">>"#)
    );
    // The reply echoes the session id as received (R-bit set by a converter).
    peer.send(Frame {
        header: Header {
            session_id: 0x8000,
            ..Header::data(0, 1, 1, true, 9)
        },
        body: vec![],
    })
    .await;
    assert_eq!(peer.recv().await.header.session_id, 0x8000);
}

#[tokio::test]
async fn control_messages_it_does_not_take_are_rejected() {
    let eq = start(tool()).await;
    let mut peer = Peer::connect(&eq).await;
    peer.select(1).await;
    // Deselect.req (not used in HSMS-SS): reason 1, byte 2 = 3.
    peer.send(Frame::control(Header::control(SType::DeselectReq, 2)))
        .await;
    assert_eq!(
        peer.recv().await.header.to_bytes(),
        [0xFF, 0xFF, 3, 1, 0, 7, 0, 0, 0, 2]
    );
    // An undefined SType.
    peer.send(Frame::control(Header::control(SType::from_code(42), 3)))
        .await;
    assert_eq!(
        peer.recv().await.header.to_bytes(),
        [0xFF, 0xFF, 42, 1, 0, 7, 0, 0, 0, 3]
    );
    // A PType other than SECS-II: reason 2, byte 2 = the PType.
    peer.send(Frame {
        header: Header {
            ptype: 9,
            ..Header::data(0, 1, 1, true, 4)
        },
        body: vec![],
    })
    .await;
    assert_eq!(
        peer.recv().await.header.to_bytes(),
        [0, 0, 9, 2, 0, 7, 0, 0, 0, 4]
    );
    // A response to nothing: reason 3.
    peer.send(Frame::control(Header::control(SType::LinktestRsp, 5)))
        .await;
    assert_eq!(
        peer.recv().await.header.to_bytes(),
        [0xFF, 0xFF, 6, 3, 0, 7, 0, 0, 0, 5]
    );
    // A reply to nothing is dropped, and the session goes on.
    peer.send(data(1, 2, false, 6, Some(Item::empty_list())))
        .await;
    peer.send(Frame::control(Header::control(SType::LinktestReq, 7)))
        .await;
    assert_eq!(peer.recv().await.header.stype, SType::LinktestRsp);
}

#[tokio::test]
async fn t7_closes_a_connection_that_never_selects() {
    let eq = start(tool()).await;
    let mut peer = Peer::connect(&eq).await;
    let waited = peer.closed().await;
    assert!(
        waited >= fast().t7 - Duration::from_millis(50),
        "{waited:?}"
    );
    assert!(waited < fast().t7 * 3, "{waited:?}");
    // Accepting again afterwards.
    let mut again = Peer::connect(&eq).await;
    assert_eq!(again.select(1).await.header.byte3, 0);
}

#[tokio::test]
async fn one_connection_at_a_time() {
    let eq = start(tool()).await;
    let mut first = Peer::connect(&eq).await;
    first.select(1).await;
    let mut second = Peer::connect(&eq).await;
    assert!(second.closed().await < Duration::from_secs(1));
    // The first is still served.
    first
        .send(Frame::control(Header::control(SType::LinktestReq, 2)))
        .await;
    assert_eq!(first.recv().await.header.stype, SType::LinktestRsp);
    drop(first);
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mut third = Peer::connect(&eq).await;
    assert_eq!(third.select(3).await.header.byte3, 0);
}

#[tokio::test]
async fn separate_from_the_host_and_close_from_the_equipment() {
    let eq = start(tool()).await;
    let mut peer = Peer::connect(&eq).await;
    peer.select(1).await;
    eq.wait_selected().await.unwrap();
    peer.send(Frame::control(Header::control(SType::SeparateReq, 2)))
        .await;
    peer.closed().await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(!eq.is_selected());

    let mut peer = Peer::connect(&eq).await;
    peer.select(3).await;
    eq.wait_selected().await.unwrap();
    eq.close().await;
    assert_eq!(peer.recv().await.header.stype, SType::SeparateReq);
    peer.closed().await;
    assert!(matches!(
        eq.trigger(5001u32).await,
        Ok(_) | Err(Error::Closed)
    ));
    assert!(matches!(
        eq.send(secs2::Message::new(1, 1, true, None).unwrap())
            .await,
        Err(Error::Closed)
    ));
    // The listener is gone too.
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(TcpStream::connect(eq.addr()).await.is_err());
}

#[tokio::test]
async fn dropping_the_last_handle_stops_the_equipment() {
    let eq = start(tool()).await;
    let addr = eq.addr();
    let mut peer = Peer::connect(&eq).await;
    peer.select(1).await;
    eq.wait_selected().await.unwrap();
    let clone = eq.clone();
    drop(eq);
    peer.send(Frame::control(Header::control(SType::LinktestReq, 2)))
        .await;
    assert_eq!(
        peer.recv().await.header.stype,
        SType::LinktestRsp,
        "a clone keeps it alive"
    );
    drop(clone);
    assert_eq!(peer.recv().await.header.stype, SType::SeparateReq);
    peer.closed().await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(TcpStream::connect(addr).await.is_err());
}

#[tokio::test]
async fn active_mode_selects_and_reconnects_after_t5() {
    init_tracing();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let eq = tool().connect(listener.local_addr().unwrap()).unwrap();

    // Select.req first; a refusal makes the equipment close.
    let (stream, _) = listener.accept().await.unwrap();
    let mut host = Peer(stream);
    let request = host.recv().await;
    assert_eq!(request.header.stype, SType::SelectReq);
    host.send(Frame::control(Header::select_rsp(
        SelectStatus::NotReady,
        request.header.system_bytes,
    )))
    .await;
    host.closed().await;
    let closed = Instant::now();

    // It comes back after T5, and selects.
    let (stream, _) = tokio::time::timeout(PROMPT, listener.accept())
        .await
        .unwrap()
        .unwrap();
    assert!(
        closed.elapsed() >= fast().t5 - Duration::from_millis(20),
        "{:?}",
        closed.elapsed()
    );
    let mut host = Peer(stream);
    let request = host.recv().await;
    host.send(Frame::control(Header::select_rsp(
        SelectStatus::Ok,
        request.header.system_bytes,
    )))
    .await;
    eq.wait_selected().await.unwrap();
    host.send(data(1, 1, true, 1, None)).await;
    assert_eq!(host.recv().await.header.function(), 2);

    // No Select.rsp within T6: closed, and tried again.
    drop(host);
    let (stream, _) = tokio::time::timeout(PROMPT, listener.accept())
        .await
        .unwrap()
        .unwrap();
    let mut silent = Peer(stream);
    assert_eq!(silent.recv().await.header.stype, SType::SelectReq);
    let waited = silent.closed().await;
    assert!(
        waited >= fast().t6 - Duration::from_millis(50),
        "{waited:?}"
    );
}

#[tokio::test]
async fn active_mode_against_a_passive_host() {
    init_tracing();
    let mut config = hsms::Config::passive("127.0.0.1:0".parse().unwrap(), 0);
    config.timeouts = fast();
    let (hsms, events) = hsms::Hsms::start(config).await.unwrap();
    let eq = tool().connect(hsms.local_addr().unwrap()).unwrap();
    hsms.wait_selected().await.unwrap();
    eq.wait_selected().await.unwrap();
    let reply = hsms.send(sml("S1F1 W")).await.unwrap().unwrap();
    assert_eq!(reply, sml(r#"S1F2 <L [2] <A "SIM-7"> <A "2.1">>"#));
    drop(events);
}

#[tokio::test]
async fn t8_and_bad_lengths_end_the_connection() {
    let eq = start(tool()).await;
    let mut peer = Peer::connect(&eq).await;
    peer.select(1).await;
    // Half a length field, then silence longer than T8.
    peer.0.write_all(&[0, 0]).await.unwrap();
    peer.closed().await;

    let mut peer = Peer::connect(&eq).await;
    peer.select(2).await;
    peer.0.write_all(&[0, 0, 0, 9]).await.unwrap();
    peer.closed().await;
}

#[tokio::test]
async fn a_reply_must_match_stream_and_function_not_only_system_bytes() {
    let eq = start(tool()).await;
    let mut peer = Peer::connect(&eq).await;
    peer.select(1).await;
    eq.wait_selected().await.unwrap();
    let sender = eq.clone();
    let sending = tokio::spawn(async move { sender.send_terminal(0, "x").await });
    let primary = peer.recv().await;
    assert_eq!(
        (primary.header.stream(), primary.header.function()),
        (10, 1)
    );
    let system = primary.header.system_bytes;
    // Same system bytes, wrong stream, then wrong function: neither is the reply.
    peer.send(data(1, 2, false, system, Some(Item::binary_byte(0))))
        .await;
    peer.send(data(10, 4, false, system, Some(Item::binary_byte(0))))
        .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        !sending.is_finished(),
        "a reply of another message was accepted"
    );
    peer.send(data(10, 2, false, system, Some(Item::binary_byte(0))))
        .await;
    assert_eq!(
        sending.await.unwrap().unwrap(),
        secs_testkit::Delivery::Acknowledged(0)
    );
}
