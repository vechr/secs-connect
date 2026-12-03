//! A reference simulated tool, and a plain HSMS host to drive it with.

#![allow(dead_code)]

use std::time::Duration;

use hsms::{Event, Hsms, Timeouts};
use secs2::{Item, Message};
use secs_testkit::{Equipment, EquipmentBuilder};
use tokio::sync::mpsc;

pub const PROMPT: Duration = Duration::from_secs(5);

pub fn fast() -> Timeouts {
    Timeouts {
        t3: Duration::from_secs(2),
        t5: Duration::from_millis(100),
        t6: Duration::from_millis(500),
        t7: Duration::from_secs(1),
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

pub fn item(text: &str) -> Item {
    Item::from_sml(text).unwrap_or_else(|e| panic!("{text}: {e}"))
}

/// The tool every test talks to, unless it builds its own.
pub fn tool() -> EquipmentBuilder {
    init_tracing();
    Equipment::builder()
        .timeouts(fast())
        .identity("SIM-7", "2.1")
        .status_variable(1001u32, "Temp", "C", Item::f4(72.5))
        .status_variable(1002u32, "Pressure", "kPa", Item::u2(101))
        .data_variable(3001u32, "LotId", "", Item::ascii("LOT-1"))
        .data_variable(3002u32, "Recipe", "", Item::ascii("R1"))
        .equipment_constant(
            4001u32,
            "MaxTemp",
            "C",
            Item::u2(250),
            Item::u2(0),
            Item::u2(300),
        )
        .equipment_constant(
            4002u32,
            "Mode",
            "",
            Item::ascii("AUTO"),
            Item::ascii(""),
            Item::ascii(""),
        )
        .control_state_svid(1099u32)
        .collection_event(5001u32, "LotStarted", [3001u32, 1001])
        .collection_event(5002u32, "OverheatSet", [1001u32])
        .collection_event(5003u32, "OverheatCleared", [1001u32])
        .alarm(7001u32, 4, "Overheat")
        .alarm_events(7001u32, 5002u32, 5003u32)
        .alarm(7002u32, 2, "DoorOpen")
        .remote_command("START", 0)
        .remote_command("STOP", 4)
        .process_program("RECIPE-A", Item::ascii("step 1"))
}

pub async fn start(builder: EquipmentBuilder) -> Equipment {
    builder
        .listen("127.0.0.1:0".parse().unwrap())
        .await
        .unwrap()
}

/// A plain HSMS host: what it sends is exactly what a test writes. Primaries from the
/// equipment are acknowledged with `<B 0>` (or aborted) and collected in `primaries`.
pub struct Host {
    pub hsms: Hsms,
    pub primaries: mpsc::UnboundedReceiver<Message>,
    pub transport: mpsc::UnboundedReceiver<Event>,
}

impl Host {
    pub async fn connect(eq: &Equipment) -> Host {
        let mut config = hsms::Config::active(eq.addr(), 0);
        config.timeouts = fast();
        Host::start(config).await
    }

    pub async fn start(config: hsms::Config) -> Host {
        let (hsms, mut events) = Hsms::start(config).await.unwrap();
        let (primaries_tx, primaries) = mpsc::unbounded_channel();
        let (transport_tx, transport) = mpsc::unbounded_channel();
        let responder = hsms.clone();
        tokio::spawn(async move {
            while let Some(event) = events.recv().await {
                match event {
                    Event::Primary(incoming) => {
                        if incoming.message.w_bit() {
                            let _ = responder.reply(&incoming, Some(Item::binary_byte(0))).await;
                        }
                        let _ = primaries_tx.send(incoming.message);
                    }
                    other => {
                        let _ = transport_tx.send(other);
                    }
                }
            }
        });
        let host = Host {
            hsms,
            primaries,
            transport,
        };
        tokio::time::timeout(PROMPT, host.hsms.wait_selected())
            .await
            .expect("selected within PROMPT")
            .unwrap();
        host
    }

    /// Sends `text` (SML, normally with the W-bit) and returns the reply.
    pub async fn ask(&self, text: &str) -> Message {
        self.hsms
            .send(sml(text))
            .await
            .unwrap_or_else(|e| panic!("{text}: {e}"))
            .unwrap_or_else(|| panic!("{text}: no reply"))
    }

    /// Asserts the reply to `request` is `reply` (both SML).
    pub async fn check(&self, request: &str, reply: &str) {
        assert_eq!(self.ask(request).await, sml(reply), "reply to {request}");
    }

    /// The next primary from the equipment.
    pub async fn next(&mut self) -> Message {
        tokio::time::timeout(PROMPT, self.primaries.recv())
            .await
            .expect("a primary from the equipment within PROMPT")
            .expect("the host is running")
    }

    /// Asserts the equipment sends nothing for `period`.
    pub async fn quiet(&mut self, period: Duration) {
        if let Ok(Some(m)) = tokio::time::timeout(period, self.primaries.recv()).await {
            panic!("unexpected {m}");
        }
    }

    /// Skips transport events until one matches.
    pub async fn transport_event(&mut self, wanted: impl Fn(&Event) -> bool) -> Event {
        let deadline = tokio::time::Instant::now() + PROMPT;
        loop {
            let event = tokio::time::timeout_at(deadline, self.transport.recv())
                .await
                .expect("the transport event within PROMPT")
                .expect("the host is running");
            if wanted(&event) {
                return event;
            }
        }
    }
}

/// Defines report 100 = (3001, 1001), links it to 5001 and enables 5001.
pub async fn subscribe_lot_started(host: &Host) {
    host.check(
        "S2F33 W <L [2] <U4 1> <L [1] <L [2] <U4 100> <L [2] <U4 3001> <U4 1001>>>>>",
        "S2F34 <B 0>",
    )
    .await;
    host.check(
        "S2F35 W <L [2] <U4 1> <L [1] <L [2] <U4 5001> <L [1] <U4 100>>>>>",
        "S2F36 <B 0>",
    )
    .await;
    host.check(
        "S2F37 W <L [2] <BOOLEAN True> <L [1] <U4 5001>>>",
        "S2F38 <B 0>",
    )
    .await;
}
