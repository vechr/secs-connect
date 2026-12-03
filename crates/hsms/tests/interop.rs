//! Interop against an independent HSMS/GEM implementation: a Python GEM equipment
//! simulator (`tests/interop/equipment.py`).
//!
//! Needs a Python with the simulator's library installed; set `SECS_INTEROP_PYTHON` to that
//! interpreter. Without it the tests print a note and pass, so `cargo test` stays
//! self-contained.
//!
//! ```text
//! SECS_INTEROP_PYTHON=/path/to/venv/bin/python cargo test -p hsms --test interop -- --nocapture
//! ```

mod common;

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use common::*;
use hsms::{Config, Event, Hsms, State};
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

fn python() -> Option<String> {
    let python = std::env::var("SECS_INTEROP_PYTHON").ok();
    if python.is_none() {
        eprintln!("SECS_INTEROP_PYTHON not set: interop test skipped");
    }
    python
}

/// Held for the whole of each test. `free_port` releases the port before Python binds it,
/// and Windows may hand the same port to the other test's `free_port` meanwhile (Python's
/// listener then shares it through SO_REUSEADDR), so the two tests take turns.
static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn start_equipment(python: &str, mode: &str, port: u16) -> Equipment {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/interop/equipment.py");
    let mut child = Command::new(python)
        .args([
            "-I",
            script,
            mode,
            &port.to_string(),
            &DEVICE_ID.to_string(),
        ])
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

fn config(mut config: Config) -> Config {
    config.timeouts = hsms::Timeouts {
        t3: Duration::from_secs(10),
        t5: Duration::from_millis(500),
        t6: Duration::from_secs(5),
        t7: Duration::from_secs(10),
        t8: Duration::from_secs(5),
        linktest: Some(Duration::from_secs(1)),
    };
    config
}

/// Answers what the equipment sends: S1F13 (establish communications) with COMMACK 0,
/// S1F1 with an empty list, anything else expecting a reply with an abort.
fn answer_equipment(hsms: Hsms, mut events: hsms::Events) -> tokio::task::JoinHandle<Vec<String>> {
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
                            let _ = hsms.abort(&incoming).await;
                        }
                        continue;
                    }
                };
                if m.w_bit() {
                    let _ = hsms.reply(&incoming, body).await;
                }
            }
        }
        seen
    })
}

async fn send(hsms: &Hsms, sml: &str) -> Message {
    let request = Message::from_sml(sml).unwrap();
    let reply = hsms.send(request).await.unwrap().expect("a reply");
    eprintln!("{sml}\n  -> {reply}");
    reply
}

#[tokio::test(flavor = "multi_thread")]
async fn host_active_against_passive_equipment() {
    let Some(python) = python() else { return };
    let _turn = ONE_AT_A_TIME.lock().await;
    init_tracing();
    let port = free_port();
    let _equipment = start_equipment(&python, "passive", port);

    let addr = format!("127.0.0.1:{port}").parse().unwrap();
    let (hsms, events) = Hsms::start(config(Config::active(addr, DEVICE_ID)))
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), hsms.wait_selected())
        .await
        .expect("selected by the simulator")
        .unwrap();
    let answers = answer_equipment(hsms.clone(), events);

    // S1F13: establish communications; COMMACK 0.
    let s1f14 = send(&hsms, "S1F13 W <L [0]>").await;
    assert_eq!(s1f14.name(), "S1F14");
    assert_eq!(
        s1f14.body().and_then(|b| b.get(0)).and_then(Item::to_u64),
        Some(0)
    );

    // S1F1: are you there; MDLN and SOFTREV.
    let s1f2 = send(&hsms, "S1F1 W").await;
    assert_eq!(s1f2.name(), "S1F2");
    assert_eq!(
        s1f2.body().and_then(Item::as_list).map(<[Item]>::len),
        Some(2)
    );

    // S1F11: status variable namelist, all of them.
    let s1f12 = send(&hsms, "S1F11 W <L [0]>").await;
    let svs = s1f12.body().and_then(Item::as_list).expect("a list of SVs");
    assert!(!svs.is_empty(), "the simulator has standard SVs");

    // S1F3: their values.
    let ids: Vec<Item> = svs.iter().filter_map(|sv| sv.get(0).cloned()).collect();
    let request = Message::new(1, 3, true, Some(Item::List(ids.clone()))).unwrap();
    let s1f4 = hsms.send(request).await.unwrap().unwrap();
    eprintln!("S1F3 W <{} SVIDs>\n  -> {s1f4}", ids.len());
    assert_eq!(s1f4.body().map(Item::len), Some(ids.len()));

    // S2F29: equipment constant namelist.
    let s2f30 = send(&hsms, "S2F29 W <L [0]>").await;
    assert_eq!(s2f30.name(), "S2F30");

    // Linktest, explicit and periodic (1 s) for a while.
    hsms.linktest().await.unwrap();
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert_eq!(hsms.state(), State::Selected);

    // A message the simulator does not implement: it answers S9F5 (unrecognized function)
    // naming our S2F17, so the request fails at once, not at T3, and the session survives.
    let started = std::time::Instant::now();
    let unknown = hsms.send(Message::from_sml("S2F17 W").unwrap()).await;
    eprintln!("S2F17 W -> {unknown:?} after {:?}", started.elapsed());
    assert!(matches!(
        unknown,
        Err(hsms::Error::Refused(hsms::S9Error::UnrecognizedFunction))
    ));
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(hsms.state(), State::Selected);
    send(&hsms, "S1F1 W").await;

    hsms.close().await;
    let seen = answers.await.unwrap();
    eprintln!("equipment primaries: {seen:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn host_passive_against_active_equipment() {
    let Some(python) = python() else { return };
    let _turn = ONE_AT_A_TIME.lock().await;
    init_tracing();
    let mut cfg = config(Config::passive("127.0.0.1:0".parse().unwrap(), DEVICE_ID));
    cfg.timeouts.linktest = None;
    let (hsms, events) = Hsms::start(cfg).await.unwrap();
    let port = hsms.local_addr().unwrap().port();
    let _equipment = start_equipment(&python, "active", port);

    tokio::time::timeout(Duration::from_secs(15), hsms.wait_selected())
        .await
        .expect("the simulator connects and selects")
        .unwrap();
    let answers = answer_equipment(hsms.clone(), events);

    // GEM equipment answers nothing else before communications are established (E30).
    let s1f14 = send(&hsms, "S1F13 W <L [0]>").await;
    assert_eq!(s1f14.name(), "S1F14");
    let s1f2 = send(&hsms, "S1F1 W").await;
    assert_eq!(s1f2.name(), "S1F2");
    hsms.linktest().await.unwrap();

    hsms.close().await;
    let seen = answers.await.unwrap();
    eprintln!("equipment primaries: {seen:?}");
}
