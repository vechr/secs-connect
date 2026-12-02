//! A scripted equipment peer that speaks HSMS at the byte level, for driving the host
//! through every transition of E37.1 Tables 1 and 2.

#![allow(dead_code)]

use std::net::SocketAddr;
use std::time::Duration;

use hsms::{Config, Event, Events, Frame, Header, Hsms, SType, SelectStatus, Timeouts, read_frame};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};

/// Generous upper bound for anything that should happen "promptly".
pub const PROMPT: Duration = Duration::from_secs(5);

/// Short timers so the tests run in seconds.
pub fn fast() -> Timeouts {
    Timeouts {
        t3: Duration::from_millis(400),
        t5: Duration::from_millis(200),
        t6: Duration::from_millis(300),
        t7: Duration::from_millis(300),
        t8: Duration::from_millis(200),
        linktest: None,
    }
}

pub fn active_config(addr: SocketAddr) -> Config {
    let mut config = Config::active(addr, 1);
    config.timeouts = fast();
    config
}

pub fn passive_config() -> Config {
    let mut config = Config::passive("127.0.0.1:0".parse().unwrap(), 1);
    config.timeouts = fast();
    config
}

/// The equipment side of one TCP connection.
pub struct Peer {
    rd: OwnedReadHalf,
    wr: OwnedWriteHalf,
}

impl Peer {
    pub fn new(stream: TcpStream) -> Peer {
        let (rd, wr) = stream.into_split();
        Peer { rd, wr }
    }

    pub async fn connect(addr: SocketAddr) -> Peer {
        Peer::new(TcpStream::connect(addr).await.expect("connect to the host"))
    }

    /// The next frame; panics after [`PROMPT`].
    pub async fn recv(&mut self) -> Frame {
        tokio::time::timeout(PROMPT, read_frame(&mut self.rd, u32::MAX, PROMPT))
            .await
            .expect("a frame within PROMPT")
            .expect("a well-formed frame")
            .expect("a frame, not EOF")
    }

    /// The next frame within `limit`, or `None`.
    pub async fn recv_within(&mut self, limit: Duration) -> Option<Frame> {
        match tokio::time::timeout(limit, read_frame(&mut self.rd, u32::MAX, PROMPT)).await {
            Ok(Ok(Some(frame))) => Some(frame),
            _ => None,
        }
    }

    pub async fn send(&mut self, frame: &Frame) {
        self.wr.write_all(&frame.to_bytes()).await.expect("write");
    }

    pub async fn send_raw(&mut self, bytes: &[u8]) {
        self.wr.write_all(bytes).await.expect("write");
    }

    /// Waits until the host closes the connection; panics after [`PROMPT`].
    pub async fn expect_closed(&mut self) {
        let mut buf = [0u8; 64];
        let deadline = tokio::time::Instant::now() + PROMPT;
        loop {
            match tokio::time::timeout_at(deadline, self.rd.read(&mut buf)).await {
                Err(_) => panic!("the host did not close the connection"),
                Ok(Ok(0)) | Ok(Err(_)) => return,
                Ok(Ok(_)) => continue,
            }
        }
    }

    /// Expects Select.req and answers it with `status`; returns the request.
    pub async fn answer_select(&mut self, status: SelectStatus) -> Frame {
        let request = self.recv().await;
        assert_eq!(request.header.stype, SType::SelectReq, "{}", request.header);
        self.send(&Frame::control(Header::select_rsp(
            status,
            request.header.system_bytes,
        )))
        .await;
        request
    }

    /// Sends Select.req (passive host) and returns the Select.rsp.
    pub async fn select(&mut self, system_bytes: u32) -> Frame {
        self.send(&Frame::control(Header::control(
            SType::SelectReq,
            system_bytes,
        )))
        .await;
        self.recv().await
    }

    /// Answers a data primary: same session, stream, function + 1, system bytes.
    pub async fn reply_to(&mut self, primary: &Frame, body: Vec<u8>) {
        let h = primary.header;
        self.send(&Frame {
            header: Header {
                session_id: h.session_id,
                ..Header::data(0, h.stream(), h.function() + 1, false, h.system_bytes)
            },
            body,
        })
        .await;
    }
}

/// Logs the host's tracing output when `RUST_LOG` is set (e.g. `RUST_LOG=hsms=trace`).
pub fn init_tracing() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_test_writer()
        .try_init();
}

/// A listening "equipment" for an active host.
pub async fn equipment() -> (TcpListener, SocketAddr) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    (listener, addr)
}

pub async fn accept(listener: &TcpListener) -> Peer {
    let (stream, _) = tokio::time::timeout(PROMPT, listener.accept())
        .await
        .expect("the host connects within PROMPT")
        .unwrap();
    Peer::new(stream)
}

/// An active host already SELECTED with a peer, with `config` adjusted by `tweak`.
pub async fn selected_host_with(
    tweak: impl FnOnce(&mut Config),
) -> (Hsms, Events, Peer, TcpListener) {
    init_tracing();
    let (listener, addr) = equipment().await;
    let mut config = active_config(addr);
    tweak(&mut config);
    let (hsms, mut events) = Hsms::start(config).await.unwrap();
    let mut peer = accept(&listener).await;
    peer.answer_select(SelectStatus::Ok).await;
    tokio::time::timeout(PROMPT, hsms.wait_selected())
        .await
        .expect("selected within PROMPT")
        .unwrap();
    expect_event(&mut events, |e| matches!(e, Event::Connected { .. })).await;
    expect_event(&mut events, |e| matches!(e, Event::Selected)).await;
    (hsms, events, peer, listener)
}

pub async fn selected_host() -> (Hsms, Events, Peer, TcpListener) {
    selected_host_with(|_| {}).await
}

/// Waits until `hsms` is SELECTED; panics after [`PROMPT`] instead of hanging.
pub async fn selected(hsms: &Hsms) {
    tokio::time::timeout(PROMPT, hsms.wait_selected())
        .await
        .expect("selected within PROMPT")
        .expect("not closed");
}

/// The next event; panics after [`PROMPT`].
pub async fn next_event(events: &mut Events) -> Event {
    tokio::time::timeout(PROMPT, events.recv())
        .await
        .expect("an event within PROMPT")
        .expect("the event stream is open")
}

/// Skips events until one matches; panics after [`PROMPT`].
pub async fn expect_event(events: &mut Events, wanted: impl Fn(&Event) -> bool) -> Event {
    let deadline = tokio::time::Instant::now() + PROMPT;
    loop {
        let event = tokio::time::timeout_at(deadline, events.recv())
            .await
            .expect("the expected event within PROMPT")
            .expect("the event stream is open");
        if wanted(&event) {
            return event;
        }
    }
}

/// Asserts no event arrives within `limit`.
pub async fn expect_quiet(events: &mut Events, limit: Duration) {
    if let Ok(Some(event)) = tokio::time::timeout(limit, events.recv()).await {
        panic!("unexpected event {event:?}");
    }
}
