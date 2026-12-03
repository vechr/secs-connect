//! Interop: the GEM host against an independent GEM equipment implementation (Python,
//! `tests/interop/gem_equipment.py`), with real data values, a collection event and an alarm.
//!
//! Set `SECS_INTEROP_PYTHON` to a Python with `tests/interop/requirements.txt` installed;
//! without it the test prints a note and passes.

mod common;

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::Duration;

use common::*;
use secs_gem::{EventLink, GemConfig, GemEvent, GemHost, Id, InitSteps, ReportDefinition};
use secs2::Item;

struct Equipment {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Equipment {
    fn start(python: &str, port: u16) -> Equipment {
        let script = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/interop/gem_equipment.py"
        );
        let mut child = Command::new(python)
            .args(["-I", script, &port.to_string()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("start the Python GEM equipment");
        let stdin = child.stdin.take().unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        stdout.read_line(&mut line).unwrap();
        assert_eq!(line.trim(), "READY");
        Equipment {
            child,
            stdin,
            stdout,
        }
    }

    fn command(&mut self, command: &str) {
        writeln!(self.stdin, "{command}").unwrap();
        self.stdin.flush().unwrap();
        let mut line = String::new();
        self.stdout.read_line(&mut line).unwrap();
        assert_eq!(line.trim(), "OK", "after {command}");
    }
}

impl Drop for Equipment {
    fn drop(&mut self) {
        let _ = writeln!(self.stdin, "quit");
        let _ = self.stdin.flush();
        for _ in 0..50 {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn gem_host_against_an_independent_equipment() {
    let Ok(python) = std::env::var("SECS_INTEROP_PYTHON") else {
        eprintln!("SECS_INTEROP_PYTHON not set: interop test skipped");
        return;
    };
    init_tracing();
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut equipment = Equipment::start(&python, port);

    // S2F31 is not implemented by this equipment (it cannot even decode it), so no clock step.
    let config = GemConfig {
        reports: vec![ReportDefinition::new(9001u32, [3001u32, 3002])],
        links: vec![EventLink::new(5001u32, [9001u32])],
        init: InitSteps {
            request_online: true,
            ..InitSteps::default()
        },
        control_state_svid: Some(Id::from(1002u32)),
        ..GemConfig::default()
    };
    let mut transport = hsms::Config::active(format!("127.0.0.1:{port}").parse().unwrap(), 0);
    transport.timeouts.t3 = Duration::from_secs(10);
    transport.timeouts.t5 = Duration::from_millis(500);
    let (host, mut events) = GemHost::start(transport, config).await.unwrap();

    // Initialization: every step accepted by the other implementation.
    let report = loop {
        match tokio::time::timeout(Duration::from_secs(20), events.recv())
            .await
            .unwrap()
            .unwrap()
        {
            GemEvent::Initialized(report) => break report,
            other => eprintln!("{other:?}"),
        }
    };
    for step in &report.steps {
        eprintln!("{:<28} {:?}", step.step, step.outcome);
    }
    eprintln!(
        "online: {:?}, control state: {:?}",
        report.online, report.control_state
    );
    assert!(report.succeeded(), "{report:#?}");
    assert!(report.control_state.is_some());

    // This implementation does not accept S5F3 with a zero-length ALID ("all alarms",
    // E5) nor S5F5 as one ALID vector (it expects a list), so enable the one alarm by ALID.
    assert!(
        host.enable_alarms(true, Some(&7001u32.into()))
            .await
            .unwrap()
            .is_ok()
    );

    // A collection event, decoded with the VIDs the host defined.
    equipment.command("event");
    let event = wait(&mut events, |e| matches!(e, GemEvent::Collection(_))).await;
    let GemEvent::Collection(event) = event else {
        unreachable!()
    };
    eprintln!("collection event: {event:?}");
    assert_eq!(event.ceid, Id::from(5001u32));
    assert_eq!(event.value(&3001u32.into()), Some(&Item::ascii("LOT-42")));
    assert_eq!(event.value(&3002u32.into()), Some(&Item::f4(72.5)));

    // An alarm set.
    equipment.command("alarm");
    let GemEvent::Alarm(set) = wait(&mut events, |e| matches!(e, GemEvent::Alarm(_))).await else {
        unreachable!()
    };
    assert!(set.is_set());
    assert_eq!(
        (set.alid.clone(), set.text.as_str()),
        (Id::from(7001u32), "OVERHEAT")
    );
    // (Clearing is not exercised here: this library marks the alarm set only after waiting
    // out its own T3 for an S5F2 to an S5F1 sent without the W-bit, so a clear right after
    // does nothing. Clear reports are covered by the scripted tests.)

    // Requests.
    // S1F21/S1F23 are not implemented there: it answers S9F5, and the request fails at
    // once with the refusal instead of waiting for T3.
    let started = std::time::Instant::now();
    let refused = host.event_names(&[]).await;
    eprintln!("S1F23 -> {refused:?} after {:?}", started.elapsed());
    assert!(matches!(
        refused,
        Err(secs_gem::Error::Hsms(hsms::Error::Refused(
            hsms::S9Error::UnrecognizedFunction
        )))
    ));
    assert!(started.elapsed() < Duration::from_secs(5));
    let GemEvent::EquipmentError(s9) =
        wait(&mut events, |e| matches!(e, GemEvent::EquipmentError(_))).await
    else {
        unreachable!()
    };
    eprintln!("equipment error event: {s9}");
    let requested = host.request_event_report(&5001u32.into()).await.unwrap();
    assert_eq!(requested.value(&3002u32.into()), Some(&Item::f4(72.5)));
    let svs = host.status_values(&[]).await.unwrap();
    eprintln!("status values: {svs:?}");
    let constants = host.equipment_constant_names(&[]).await.unwrap();
    assert!(!constants.is_empty());
    let command = host.host_command("START", &[]).await.unwrap();
    eprintln!("START -> {}", command.hcack);
    assert!(command.hcack.is_accepted());
    let unknown = host.host_command("NO-SUCH-COMMAND", &[]).await.unwrap();
    eprintln!("NO-SUCH-COMMAND -> {}", unknown.hcack);
    assert_eq!(unknown.hcack.code, 1);

    host.close().await;
}

async fn wait(events: &mut secs_gem::GemEvents, wanted: impl Fn(&GemEvent) -> bool) -> GemEvent {
    loop {
        let event = tokio::time::timeout(Duration::from_secs(10), events.recv())
            .await
            .expect("the expected event")
            .expect("open");
        if wanted(&event) {
            return event;
        }
        eprintln!("(skipped) {event:?}");
    }
}
