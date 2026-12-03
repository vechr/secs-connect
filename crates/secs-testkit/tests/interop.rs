//! Interop: the simulated equipment against an independent GEM host implementation
//! (Python, `tests/interop/gem_host.py`), which decodes every reply against its own
//! definition of the message.
//!
//! Set `SECS_INTEROP_PYTHON` to a Python with `tests/interop/requirements.txt` installed;
//! without it the test prints a note and passes.

mod common;

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::Duration;

use common::*;
use secs2::Item;
use secs_testkit::Delivery;
use tokio::sync::mpsc;

struct PythonHost {
    child: Child,
    stdin: ChildStdin,
    lines: mpsc::UnboundedReceiver<String>,
}

impl PythonHost {
    fn start(python: &str, port: u16) -> PythonHost {
        let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/interop/gem_host.py");
        let mut child = Command::new(python)
            .args(["-I", script, &port.to_string()])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("start the Python GEM host");
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let (sender, lines) = mpsc::unbounded_channel();
        std::thread::spawn(move || {
            for line in stdout.lines().map_while(Result::ok) {
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        PythonHost {
            child,
            stdin,
            lines,
        }
    }

    async fn line(&mut self) -> String {
        tokio::time::timeout(Duration::from_secs(30), self.lines.recv())
            .await
            .expect("a line from the Python host")
            .expect("the Python host is running")
    }
}

impl Drop for PythonHost {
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

/// The value of `"step": "<name>"` in a JSON line.
fn step_name(line: &str) -> Option<String> {
    let rest = line.split_once(r#""step": ""#)?.1;
    Some(rest.split_once('"')?.0.to_string())
}

#[tokio::test(flavor = "multi_thread")]
async fn an_independent_host_decodes_every_reply() {
    let Ok(python) = std::env::var("SECS_INTEROP_PYTHON") else {
        eprintln!("SECS_INTEROP_PYTHON not set: interop test skipped");
        return;
    };
    let eq = start(tool()).await;
    let mut host = PythonHost::start(&python, eq.addr().port());

    let mut steps = HashMap::new();
    loop {
        let line = host.line().await;
        if line == "READY" {
            break;
        }
        eprintln!("{line}");
        let name = step_name(&line).unwrap_or_else(|| panic!("not a step: {line}"));
        assert!(!line.contains(r#""error""#), "{line}");
        steps.insert(name, line);
    }
    assert_eq!(steps.len(), 29, "every step answered");
    let has = |step: &str, text: &str| {
        let line = &steps[step];
        assert!(line.contains(text), "{step}: expected {text} in {line}");
    };
    has("S1F1", r#"["SIM-7", "2.1"]"#);
    has("S1F3", "72.5");
    has("S1F11", r#""SVNAME": "Temp""#);
    has("S1F21", r#""DVVALNAME": "LotId""#);
    has("S1F23", r#""CENAME": "LotStarted""#);
    has("S2F13", "[250]");
    has("S2F15", r#""value": 0"#);
    has("S2F29", r#""ECNAME": "MaxTemp""#);
    has("S2F17", r#""value": "20"#);
    has("S2F33", r#""value": 0"#);
    has("S2F33 again", r#""value": 3"#);
    has("S2F35", r#""value": 0"#);
    has("S2F37", r#""value": 0"#);
    has("S2F41", r#""HCACK": 0"#);
    has("S5F3", r#""value": 0"#);
    has("S5F5", r#""ALTX": "DoorOpen""#);
    has("S5F7", r#""ALID": 7001"#);
    has("S6F15", r#""CEID": 5001"#);
    has("S6F19", "72.5");
    has("S7F5", r#""PPBODY": "body""#);
    has("S7F19", r#"["RECIPE-A", "RECIPE-B"]"#);
    has("S7F17", r#""value": 0"#);
    has("S10F3", r#""value": 0"#);
    has("S1F15", r#""value": 0"#);
    has("S1F17", r#""value": 0"#);
    has("S1F3 all", "[72.5, 101, 5]");
    let state = eq.state();
    assert_eq!(state.commands[0].0, "START");
    assert_eq!(state.terminal, [(0, vec!["hello".to_string()])]);
    assert_eq!(eq.value(4001u32), Some(Item::u2(200)));

    // The equipment's own messages, as the other host sees them.
    eq.set_value(3001u32, Item::ascii("LOT-42")).unwrap();
    assert_eq!(
        eq.trigger(5001u32).await.unwrap(),
        Delivery::Acknowledged(0)
    );
    assert_eq!(
        eq.set_alarm(7001u32).await.unwrap(),
        Delivery::Acknowledged(0)
    );
    assert_eq!(
        eq.send_terminal(0, "check nozzle").await.unwrap(),
        Delivery::Acknowledged(0)
    );
    let mut seen = Vec::new();
    while seen.len() < 3 {
        let line = host.line().await;
        eprintln!("{line}");
        seen.push(line);
    }
    let all = seen.join("\n");
    assert!(
        all.contains(r#""event": "collection", "ceid": 5001, "rptid": 100"#),
        "{all}"
    );
    assert!(all.contains(r#""value": "LOT-42""#), "{all}");
    assert!(
        all.contains(r#""event": "alarm", "alid": 7001, "code": 132, "text": "Overheat""#),
        "{all}"
    );
    assert!(
        all.contains(r#""event": "terminal", "tid": 0, "text": "check nozzle""#),
        "{all}"
    );
}
