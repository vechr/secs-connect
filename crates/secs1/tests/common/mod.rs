//! A scripted other end that speaks SECS-I at the character level, for driving the line
//! through every branch of E4 Figures 2 and 4.

#![allow(dead_code)]

use std::time::Duration;

use secs1::{ACK, Block, Config, ENQ, EOT, Event, Events, Header, Link, Role, Secs1, Timeouts};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, DuplexStream};

/// Generous upper bound for anything that should happen "promptly".
pub const PROMPT: Duration = Duration::from_secs(5);

/// The device id every test uses.
pub const DEVICE: u16 = 7;

/// Short timers so the tests run in seconds.
pub fn fast() -> Timeouts {
    Timeouts {
        t1: Duration::from_millis(100),
        t2: Duration::from_millis(300),
        t3: Duration::from_millis(500),
        t4: Duration::from_millis(400),
    }
}

/// An unused link: attached lines ignore it.
pub fn unused_link() -> Link {
    Link::TcpClient {
        remote: "127.0.0.1:1".parse().unwrap(),
    }
}

pub fn config(role: Role) -> Config {
    let mut config = match role {
        Role::Host => Config::host(unused_link(), DEVICE),
        Role::Equipment => Config::equipment(unused_link(), DEVICE),
    };
    config.timeouts = fast();
    config.retry_limit = 2;
    config
}

/// Logs the line's tracing output when `RUST_LOG` is set (e.g. `RUST_LOG=secs1=trace`).
pub fn init_tracing() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_test_writer()
        .try_init();
}

/// The other end of the line, byte by byte.
pub struct Peer<S = DuplexStream> {
    pub io: S,
    /// The R-bit this end sends: true when it plays the equipment.
    pub r_bit: bool,
}

/// A host line attached to a pipe, and the equipment end of the pipe.
pub async fn host_with(tweak: impl FnOnce(&mut Config)) -> (Secs1, Events, Peer) {
    init_tracing();
    let (a, b) = tokio::io::duplex(64 * 1024);
    let mut config = config(Role::Host);
    tweak(&mut config);
    let (secs1, mut events) = Secs1::attach(a, config).unwrap();
    expect_event(&mut events, |e| matches!(e, Event::Connected { .. })).await;
    (secs1, events, Peer { io: b, r_bit: true })
}

pub async fn host() -> (Secs1, Events, Peer) {
    host_with(|_| {}).await
}

/// An equipment line attached to a pipe, and the host end of the pipe.
pub async fn equipment() -> (Secs1, Events, Peer) {
    init_tracing();
    let (a, b) = tokio::io::duplex(64 * 1024);
    let (secs1, mut events) = Secs1::attach(a, config(Role::Equipment)).unwrap();
    expect_event(&mut events, |e| matches!(e, Event::Connected { .. })).await;
    (
        secs1,
        events,
        Peer {
            io: b,
            r_bit: false,
        },
    )
}

impl<S: AsyncRead + AsyncWrite + Unpin> Peer<S> {
    /// The next character; panics after [`PROMPT`].
    pub async fn byte(&mut self) -> u8 {
        tokio::time::timeout(PROMPT, self.io.read_u8())
            .await
            .expect("a character within PROMPT")
            .expect("the line is open")
    }

    /// The next character within `limit`, or `None`.
    pub async fn byte_within(&mut self, limit: Duration) -> Option<u8> {
        tokio::time::timeout(limit, self.io.read_u8())
            .await
            .ok()
            .and_then(Result::ok)
    }

    pub async fn expect(&mut self, wanted: u8, what: &str) {
        let got = self.byte().await;
        assert_eq!(got, wanted, "expected {what}, got {got:#04x}");
    }

    pub async fn write(&mut self, bytes: &[u8]) {
        self.io.write_all(bytes).await.expect("write");
        self.io.flush().await.expect("flush");
    }

    /// After the line's ENQ was read: EOT, then the block, which is returned unchecked
    /// along with the raw bytes.
    pub async fn grant(&mut self) -> Vec<u8> {
        self.write(&[EOT]).await;
        let length = self.byte().await;
        let mut bytes = vec![length];
        for _ in 0..usize::from(length) + 2 {
            bytes.push(self.byte().await);
        }
        bytes
    }

    /// Receives one block the line sends: ENQ, EOT, block, ACK.
    pub async fn recv_block(&mut self) -> Block {
        self.expect(ENQ, "ENQ").await;
        let bytes = self.grant().await;
        let block = Block::from_bytes(&bytes[1..]).expect("a valid block");
        self.write(&[ACK]).await;
        block
    }

    /// Receives a whole message the line sends: its blocks and the joined data.
    pub async fn recv_message(&mut self) -> (Vec<Block>, Vec<u8>) {
        let mut blocks = Vec::new();
        let mut data = Vec::new();
        loop {
            let block = self.recv_block().await;
            data.extend_from_slice(&block.data);
            let last = block.header.e_bit;
            blocks.push(block);
            if last {
                return (blocks, data);
            }
        }
    }

    /// Sends raw block bytes: ENQ, wait for EOT, bytes; returns the answer (ACK or NAK).
    pub async fn send_raw_block(&mut self, bytes: &[u8]) -> u8 {
        self.write(&[ENQ]).await;
        self.expect(EOT, "EOT").await;
        self.send_raw_after_eot(bytes).await
    }

    /// Sends raw block bytes once EOT was read; returns the answer (ACK or NAK).
    pub async fn send_raw_after_eot(&mut self, bytes: &[u8]) -> u8 {
        self.write(bytes).await;
        self.byte().await
    }

    /// Sends one block and expects ACK.
    pub async fn send_block(&mut self, block: &Block) {
        let answer = self.send_raw_block(&block.to_bytes()).await;
        assert_eq!(answer, ACK, "block {} not acknowledged", block.header);
    }

    /// A header from this end to the line: the right R-bit and device id.
    pub fn header(&self, stream: u8, function: u8, w_bit: bool, system_bytes: u32) -> Header {
        Header::new(self.r_bit, DEVICE, stream, function, w_bit, system_bytes)
    }

    /// Sends a message in as many blocks as it needs.
    pub async fn send_message(&mut self, header: Header, body: &[u8]) {
        for block in Block::split(header, body) {
            self.send_block(&block).await;
        }
    }

    /// Replies to a primary the line sent.
    pub async fn reply_to(&mut self, primary: &Header, body: &[u8]) {
        let header = Header {
            r_bit: self.r_bit,
            w_bit: false,
            function: primary.function + 1,
            ..*primary
        };
        self.send_message(header, body).await;
    }

    /// Asserts the line sends nothing within `limit`.
    pub async fn expect_silence(&mut self, limit: Duration) {
        if let Some(b) = self.byte_within(limit).await {
            panic!("unexpected character {b:#04x}");
        }
    }
}

/// Awaits `future`; panics after [`PROMPT`] instead of hanging.
pub async fn within<T>(future: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(PROMPT, future)
        .await
        .expect("done within PROMPT")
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
