//! Interop against an independent SECS-I/GEM implementation: a Python GEM equipment
//! simulator speaking SECS-I over TCP/IP (`tests/interop/equipment.py`), the way a tool's
//! RS-232 port is reached through a terminal server.
//!
//! Needs a Python with the simulator's library installed; set `SECS_INTEROP_PYTHON` to that
//! interpreter. Without it the test prints a note and passes, so `cargo test` stays
//! self-contained.
//!
//! ```text
//! SECS_INTEROP_PYTHON=/path/to/venv/bin/python cargo test -p secs1 --test interop -- --nocapture
//! ```

mod common;

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use common::init_tracing;
use secs1::{Config, Event, Events, Link, Secs1, State};
use secs2::{Item, Message};

const DEVICE_ID: u16 = 7;

struct Equipment(Child);

impl Drop for Equipment {
    fn drop(&mut self) {
        // Closing stdin asks the simulator to stop; kill it if it does not.
        drop(self.0.stdin.take());
        for _ in 0..50 {
            if let Ok(Some(_)) = self.0.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn start_equipment(python: &str, port: u16) -> Equipment {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/interop/equipment.py");
    let mut child = Command::new(python)
        .args(["-I", script, &port.to_string(), &DEVICE_ID.to_string()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("start the Python equipment simulator");
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    assert_eq!(line.trim(), "READY", "simulator did not start");
    Equipment(child)
}

/// Answers what the equipment sends: S1F13 (establish communications) with COMMACK 0,
/// S1F1 with an empty list, anything else expecting a reply with an abort.
fn answer_equipment(secs1: Secs1, mut events: Events) -> tokio::task::JoinHandle<Vec<String>> {
    tokio::spawn(async move {
        let mut seen = Vec::new();
        while let Some(event) = events.recv().await {
            if let Event::Primary(incoming) = event {
                seen.push(incoming.message.name());
                let m = &incoming.message;
                let body = match (m.stream(), m.function()) {
                    (1, 13) => Some(Item::list([Item::binary_byte(0), Item::empty_list()])),
                    (1, 1) => Some(Item::empty_list()),
                    _ => {
                        if m.w_bit() {
                            let _ = secs1.abort(&incoming).await;
                        }
                        continue;
                    }
                };
                if m.w_bit() {
                    let _ = secs1.reply(&incoming, body).await;
                }
            }
        }
        seen
    })
}

async fn send(secs1: &Secs1, sml: &str) -> Message {
    let request = Message::from_sml(sml).unwrap();
    let reply = secs1.send(request).await.unwrap().expect("a reply");
    eprintln!("{sml}\n  -> {reply}");
    reply
}

#[tokio::test(flavor = "multi_thread")]
async fn host_against_equipment_over_a_terminal_server() {
    let Ok(python) = std::env::var("SECS_INTEROP_PYTHON") else {
        eprintln!("SECS_INTEROP_PYTHON not set: interop test skipped");
        return;
    };
    init_tracing();
    let port = free_port();
    let _equipment = start_equipment(&python, port);

    let link = Link::TcpClient {
        remote: format!("127.0.0.1:{port}").parse().unwrap(),
    };
    let mut config = Config::host(link, DEVICE_ID);
    config.timeouts.t3 = Duration::from_secs(10);
    config.reconnect = Duration::from_millis(500);
    let (secs1, mut events) = Secs1::start(config).await.unwrap();
    tokio::time::timeout(Duration::from_secs(10), secs1.wait_connected())
        .await
        .expect("connected to the simulator")
        .unwrap();

    // The simulator opens with its own S1F13. Answer it before sending anything: its
    // SECS-I end does not handle contention as E4 §5.8.2.1 asks of the master (it takes any
    // character after its ENQ for EOT, so the host's EOT reads as a NAK and the ACK after
    // it as the start of a block), so the test keeps the two ends from sending at once.
    let incoming = loop {
        let event = tokio::time::timeout(Duration::from_secs(10), events.recv())
            .await
            .expect("the simulator's S1F13")
            .expect("events");
        if let Event::Primary(incoming) = event {
            break incoming;
        }
    };
    assert_eq!(incoming.message.name(), "S1F13");
    let commack = Item::list([Item::binary_byte(0), Item::empty_list()]);
    secs1.reply(&incoming, Some(commack)).await.unwrap();
    let answers = answer_equipment(secs1.clone(), events);

    // S1F13: establish communications; COMMACK 0.
    let s1f14 = send(&secs1, "S1F13 W <L [0]>").await;
    assert_eq!(s1f14.name(), "S1F14");
    assert_eq!(
        s1f14.body().and_then(|b| b.get(0)).and_then(Item::to_u64),
        Some(0)
    );

    // S1F1: are you there; MDLN and SOFTREV.
    let s1f2 = send(&secs1, "S1F1 W").await;
    assert_eq!(s1f2.name(), "S1F2");

    // S1F11: status variable namelist, all of them: a reply of several blocks.
    let s1f12 = send(&secs1, "S1F11 W <L [0]>").await;
    let svs = s1f12.body().and_then(Item::as_list).expect("a list of SVs");
    assert!(!svs.is_empty(), "the simulator has standard SVs");

    // S1F3: their values.
    let ids: Vec<Item> = svs.iter().filter_map(|sv| sv.get(0).cloned()).collect();
    let request = Message::new(1, 3, true, Some(Item::List(ids.clone()))).unwrap();
    let s1f4 = secs1.send(request).await.unwrap().unwrap();
    eprintln!("S1F3 W <{} SVIDs>\n  -> {s1f4}", ids.len());
    assert_eq!(s1f4.body().map(Item::len), Some(ids.len()));

    // A request of several blocks: S2F15 with a long, unknown constant. Any reply will do.
    let long = Item::list([Item::list([
        Item::u4(999_999),
        Item::ascii("x".repeat(600)),
    ])]);
    let s2f16 = secs1
        .send(Message::new(2, 15, true, Some(long)).unwrap())
        .await
        .unwrap()
        .unwrap();
    eprintln!("S2F15 W <600-character value>\n  -> {s2f16}");
    assert_eq!(s2f16.stream(), 2);

    send(&secs1, "S2F29 W <L [0]>").await;
    assert_eq!(secs1.state(), State::Connected);

    secs1.close().await;
    let seen = answers.await.unwrap();
    eprintln!("equipment primaries: {seen:?}");
}
