//! The GEM host over SECS-I: the same behaviour as over HSMS, against an equipment that is a
//! `secs1` line in the equipment role (the master), over a pipe and over TCP/IP.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use secs_gem::{
    CommState, Error, EventLink, GemConfig, GemEvent, GemEvents, GemHost, Id, Incoming, Origin,
    ReportDefinition, TransportEvent,
};
use secs1::{Config, Event, Link, Role, Secs1, Timeouts};
use secs2::{Item, Message};

const PROMPT: Duration = Duration::from_secs(5);
const DEVICE: u16 = 3;

fn line_config(role: Role) -> Config {
    let unused = Link::TcpClient {
        remote: "127.0.0.1:1".parse().unwrap(),
    };
    let mut config = match role {
        Role::Host => Config::host(unused, DEVICE),
        Role::Equipment => Config::equipment(unused, DEVICE),
    };
    config.timeouts = Timeouts {
        t1: Duration::from_millis(200),
        t2: Duration::from_millis(500),
        t3: Duration::from_secs(3),
        t4: Duration::from_secs(1),
    };
    config
}

fn gem_config() -> GemConfig {
    GemConfig {
        reports: vec![ReportDefinition::new(100u32, [1001u32, 1002])],
        links: vec![EventLink::new(2001u32, [100u32])],
        establish_retry: Duration::from_millis(200),
        ..GemConfig::default()
    }
}

/// The equipment: answers what a GEM host sends during initialization and requests, and
/// records the name of every primary it receives.
struct Tool {
    line: Secs1,
    seen: Arc<Mutex<Vec<String>>>,
}

impl Tool {
    fn start(line: Secs1, mut events: secs1::Events) -> Tool {
        let seen = Arc::new(Mutex::new(Vec::new()));
        tokio::spawn({
            let line = line.clone();
            let seen = seen.clone();
            async move {
                while let Some(event) = events.recv().await {
                    let Event::Primary(incoming) = event else {
                        continue;
                    };
                    let m = &incoming.message;
                    seen.lock().unwrap().push(m.name());
                    let ok = Item::binary_byte(0);
                    let body = match (m.stream(), m.function()) {
                        (1, 13) => Item::list([
                            Item::binary_byte(0),
                            Item::list([Item::ascii("OVEN-I"), Item::ascii("2.1")]),
                        ]),
                        (1, 1) => Item::list([Item::ascii("OVEN-I"), Item::ascii("2.1")]),
                        (1, 3) => Item::list([Item::f4(245.5), Item::ascii("IDLE")]),
                        (2, 33) | (2, 35) | (2, 37) | (5, 3) => ok,
                        _ => {
                            if m.w_bit() {
                                let _ = line.abort(&incoming).await;
                            }
                            continue;
                        }
                    };
                    if m.w_bit() {
                        let _ = line.reply(&incoming, Some(body)).await;
                    }
                }
            }
        });
        Tool { line, seen }
    }

    fn seen(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }
}

async fn expect_event(events: &mut GemEvents, wanted: impl Fn(&GemEvent) -> bool) -> GemEvent {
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

/// A GEM host and a tool over a pipe, the host initialized.
async fn initialized() -> (GemHost, GemEvents, Tool) {
    let (a, b) = tokio::io::duplex(4096);
    let (tool_line, tool_events) = Secs1::attach(b, line_config(Role::Equipment)).unwrap();
    let tool = Tool::start(tool_line, tool_events);
    let (line, line_events) = Secs1::attach(a, line_config(Role::Host)).unwrap();
    let (host, mut events) = GemHost::attach_secs1(line, line_events, gem_config());
    let GemEvent::Initialized(report) =
        expect_event(&mut events, |e| matches!(e, GemEvent::Initialized(_))).await
    else {
        unreachable!()
    };
    assert!(report.succeeded(), "{report:?}");
    assert_eq!(report.online.mdln, "OVEN-I");
    (host, events, tool)
}

#[tokio::test]
async fn initialization_runs_over_secs1() {
    let (host, _events, tool) = initialized().await;
    assert_eq!(host.comm_state(), CommState::Communicating);
    assert!(host.secs1().is_some() && host.hsms().is_none());
    assert_eq!(
        tool.seen(),
        ["S1F13", "S2F37", "S2F33", "S2F33", "S2F35", "S2F37"]
    );
    host.close().await;
    tool.line.close().await;
}

#[tokio::test]
async fn an_event_report_of_several_blocks_is_decoded_and_acknowledged() {
    let (host, mut events, tool) = initialized().await;
    let lot = "L".repeat(500); // the report spans three blocks
    let s6f11 = Item::list([
        Item::u4(1),
        Item::u4(2001),
        Item::list([Item::list([
            Item::u4(100),
            Item::list([Item::ascii(lot.as_str()), Item::ascii("RECIPE-7")]),
        ])]),
    ]);
    let ack = tool
        .line
        .send(Message::new(6, 11, true, Some(s6f11)).unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ack.to_string(), "S6F12 <B 0x00> .");
    let GemEvent::Collection(event) =
        expect_event(&mut events, |e| matches!(e, GemEvent::Collection(_))).await
    else {
        unreachable!()
    };
    assert_eq!(event.ceid, Id::from(2001u32));
    assert_eq!(
        event.value(&Id::from(1001u32)),
        Some(&Item::ascii(lot.as_str()))
    );
    assert_eq!(
        event.value(&Id::from(1002u32)),
        Some(&Item::ascii("RECIPE-7"))
    );
    host.close().await;
    tool.line.close().await;
}

#[tokio::test]
async fn alarms_requests_and_unhandled_primaries() {
    let (host, mut events, tool) = initialized().await;

    let s5f1 = Item::list([
        Item::binary_byte(0x84),
        Item::u4(7),
        Item::ascii("door open"),
    ]);
    let ack = tool
        .line
        .send(Message::new(5, 1, true, Some(s5f1)).unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ack.to_string(), "S5F2 <B 0x00> .");
    let GemEvent::Alarm(alarm) =
        expect_event(&mut events, |e| matches!(e, GemEvent::Alarm(_))).await
    else {
        unreachable!()
    };
    assert!(alarm.is_set());
    assert_eq!(alarm.text, "door open");

    let values = host
        .status_values(&[Id::from(1u32), Id::from(2u32)])
        .await
        .unwrap();
    assert_eq!(values, [Item::f4(245.5), Item::ascii("IDLE")]);

    // A primary GEM does not handle is aborted by default.
    let reply = tool
        .line
        .send(Message::new(7, 1, true, None).unwrap())
        .await
        .unwrap()
        .unwrap();
    assert!(reply.is_abort());
    let GemEvent::Unhandled(incoming) =
        expect_event(&mut events, |e| matches!(e, GemEvent::Unhandled(_))).await
    else {
        unreachable!()
    };
    assert!(matches!(incoming.origin, Origin::Secs1(h) if h.device_id == DEVICE));

    // A request the tool aborts.
    let r = host.date_time().await;
    assert!(matches!(r, Err(Error::Aborted { stream: 2 })), "{r:?}");
    host.close().await;
    tool.line.close().await;
}

#[tokio::test]
async fn a_message_from_another_transport_cannot_be_answered() {
    let (host, _events, tool) = initialized().await;
    let foreign = Incoming {
        message: Message::new(1, 1, true, None).unwrap(),
        origin: Origin::Hsms(hsms::Header::data(DEVICE, 1, 1, true, 9)),
    };
    assert!(matches!(
        host.reply(&foreign, None).await,
        Err(Error::OtherTransport)
    ));
    assert!(matches!(
        host.abort(&foreign).await,
        Err(Error::OtherTransport)
    ));
    host.close().await;
    tool.line.close().await;
}

#[tokio::test]
async fn the_end_of_the_line_ends_communications() {
    let (host, mut events, tool) = initialized().await;
    tool.line.close().await;
    expect_event(&mut events, |e| matches!(e, GemEvent::NotCommunicating)).await;
    expect_event(&mut events, |e| {
        matches!(
            e,
            GemEvent::Transport(TransportEvent::Secs1(Event::Disconnected { .. }))
        )
    })
    .await;
    let r = host.wait_communicating().await;
    assert!(
        matches!(r, Err(Error::Secs1(secs1::Error::Closed))),
        "{r:?}"
    );
    let r = host.are_you_there().await;
    assert!(
        matches!(r, Err(Error::Secs1(secs1::Error::Closed))),
        "{r:?}"
    );
}

#[tokio::test]
async fn start_takes_a_secs1_config_and_reconnects() {
    let mut tool_config = line_config(Role::Equipment);
    tool_config.link = Link::TcpServer {
        local: "127.0.0.1:0".parse().unwrap(),
    };
    let (tool_line, tool_events) = Secs1::start(tool_config).await.unwrap();
    let addr = tool_line.local_addr().unwrap();
    let tool = Tool::start(tool_line, tool_events);

    let mut config = line_config(Role::Host);
    config.link = Link::TcpClient { remote: addr };
    config.reconnect = Duration::from_millis(100);
    let (host, mut events) = GemHost::start(config, gem_config()).await.unwrap();
    expect_event(&mut events, |e| {
        matches!(
            e,
            GemEvent::Transport(TransportEvent::Secs1(Event::Connected { .. }))
        )
    })
    .await;
    expect_event(&mut events, |e| matches!(e, GemEvent::Initialized(_))).await;
    tokio::time::timeout(PROMPT, host.wait_communicating())
        .await
        .unwrap()
        .unwrap();
    let online = host.are_you_there().await.unwrap();
    assert_eq!(online.softrev, "2.1");
    host.close().await;
    tool.line.close().await;
}
