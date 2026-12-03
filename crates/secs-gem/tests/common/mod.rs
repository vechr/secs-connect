//! A scripted GEM equipment on a passive HSMS connection, and helpers to drive a GemHost
//! against it.

#![allow(dead_code)]

use std::net::SocketAddr;
use std::time::Duration;

use secs_gem::{GemConfig, GemEvent, GemEvents, GemHost};
use hsms::{Event, Events, Hsms, Incoming, Timeouts};
use secs2::{Item, Message};

pub const PROMPT: Duration = Duration::from_secs(5);

pub fn timeouts() -> Timeouts {
    Timeouts {
        t3: Duration::from_secs(2),
        t5: Duration::from_millis(100),
        t6: Duration::from_millis(500),
        t7: Duration::from_secs(2),
        t8: Duration::from_millis(500),
        linktest: None,
    }
}

pub fn init_tracing() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .with_test_writer()
        .try_init();
}

pub fn sml(text: &str) -> Message {
    Message::from_sml(text).unwrap_or_else(|e| panic!("{text}: {e}"))
}

/// The equipment: a passive HSMS endpoint answering by script.
pub struct Equipment {
    pub hsms: Hsms,
    pub events: Events,
    pub addr: SocketAddr,
}

impl Equipment {
    pub async fn start() -> Equipment {
        Equipment::start_on("127.0.0.1:0".parse().unwrap()).await
    }

    pub async fn start_on(addr: SocketAddr) -> Equipment {
        init_tracing();
        let mut config = hsms::Config::passive(addr, 0);
        config.timeouts = timeouts();
        let (hsms, events) = Hsms::start(config).await.unwrap();
        let addr = hsms.local_addr().unwrap();
        Equipment { hsms, events, addr }
    }

    /// The next primary from the host, skipping transport events; panics after PROMPT.
    pub async fn next(&mut self) -> Incoming {
        let deadline = tokio::time::Instant::now() + PROMPT;
        loop {
            let event = tokio::time::timeout_at(deadline, self.events.recv())
                .await
                .expect("a message from the host within PROMPT")
                .expect("the equipment's event stream is open");
            if let Event::Primary(incoming) = event {
                return incoming;
            }
        }
    }

    /// Expects `name` (e.g. "S2F33") next and returns it.
    pub async fn expect(&mut self, name: &str) -> Incoming {
        let incoming = self.next().await;
        assert_eq!(incoming.message.name(), name, "got {}", incoming.message);
        incoming
    }

    /// Expects `name` and answers it with `reply` (SML of the whole reply). A reply with
    /// function 0 is sent as an abort; any other reply's own stream and function must be
    /// the primary's reply.
    pub async fn answer(&mut self, name: &str, reply: &str) -> Incoming {
        let incoming = self.expect(name).await;
        let reply = sml(reply);
        if reply.is_abort() {
            self.hsms.abort(&incoming).await.unwrap();
        } else {
            assert_eq!(
                (reply.stream(), Some(reply.function())),
                (incoming.message.stream(), incoming.message.reply_function()),
                "the script's reply does not answer {}",
                incoming.message.name()
            );
            self.hsms.reply(&incoming, reply.into_body()).await.unwrap();
        }
        incoming
    }

    /// Answers the host's S1F13 with COMMACK 0.
    pub async fn accept_communications(&mut self) -> Incoming {
        self.answer(
            "S1F13",
            r#"S1F14 <L [2] <B 0> <L [2] <A "SIM-EQ"> <A "1.0">>>"#,
        )
        .await
    }

    /// Sends a primary from the equipment; returns the host's reply.
    pub async fn send(&self, text: &str) -> Option<Message> {
        self.hsms.send(sml(text)).await.unwrap()
    }

    /// Asserts the host sends nothing for `limit`.
    pub async fn quiet(&mut self, limit: Duration) {
        if let Ok(Some(Event::Primary(incoming))) =
            tokio::time::timeout(limit, self.events.recv()).await
        {
            panic!("unexpected {}", incoming.message);
        }
    }
}

pub fn host_config(eq: &Equipment) -> hsms::Config {
    let mut config = hsms::Config::active(eq.addr, 0);
    config.timeouts = timeouts();
    config
}

/// A host connected to `eq`, with `tweak` applied to the default GEM config and a fast
/// establish retry.
pub async fn host_with(eq: &Equipment, tweak: impl FnOnce(&mut GemConfig)) -> (GemHost, GemEvents) {
    let mut config = GemConfig {
        establish_retry: Duration::from_millis(200),
        ..GemConfig::default()
    };
    tweak(&mut config);
    GemHost::start(host_config(eq), config).await.unwrap()
}

/// A host that has established communications and finished a minimal initialization.
pub async fn ready_host(
    eq: &mut Equipment,
    tweak: impl FnOnce(&mut GemConfig),
) -> (GemHost, GemEvents) {
    let (host, mut events) = host_with(eq, tweak).await;
    eq.accept_communications().await;
    expect_event(&mut events, |e| matches!(e, GemEvent::Initialized(_))).await;
    (host, events)
}

pub async fn expect_event(events: &mut GemEvents, wanted: impl Fn(&GemEvent) -> bool) -> GemEvent {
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

pub fn body(item: &str) -> Item {
    Item::from_sml(item).unwrap()
}
