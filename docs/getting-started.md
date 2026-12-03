# Getting started, step by step

From nothing to a host that reads a tool's events, then to tests that run without the tool.
Each step builds on the one before; steps 1–2 need no equipment at all.

1. [Install](#1-install)
2. [See it work with a simulated tool](#2-see-it-work-with-a-simulated-tool)
3. [Add the library to your project](#3-add-the-library-to-your-project)
4. [Gather what you need from the equipment](#4-gather-what-you-need-from-the-equipment)
5. [Probe the real tool](#5-probe-the-real-tool)
6. [Write the host](#6-write-the-host)
7. [Ask the tool things and command it](#7-ask-the-tool-things-and-command-it)
8. [Test your host without the tool](#8-test-your-host-without-the-tool)
9. [Before production](#9-before-production)
10. [When something goes wrong](#10-when-something-goes-wrong)

## 1. Install

- Rust 1.85 or newer (`rustup update`).
- Clone this repository and check it builds:

```bash
git clone https://github.com/zulfikar4568/secs-connect
cd secs-connect
cargo test
```

## 2. See it work with a simulated tool

Two terminals, both in the repository.

**Terminal 1**: a simulated reflow oven, listening on `127.0.0.1:5000`. Every 5 seconds it
starts a lot (event 5001), and every third lot it sets or clears an alarm (7001).

```bash
cargo run -p testkit --example equipment
```

**Terminal 2**: first, the probe. It connects, asks the tool who it is and what it has, and
prints every message as SML:

```bash
cargo run -p hsms --example probe -- 127.0.0.1:5000
```

`S1F2` gives the model and software revision, `S1F12` the status variables, `S1F22` the data
variables and `S1F24` the events with the variables each one carries. Stop it with Ctrl-C,
then run a full GEM host:

```bash
cargo run -p gem --example gem_host -- 127.0.0.1:5000 \
    --report 100:3001,1001 --link 5001:100 --alarms --control 1099
```

What this asks for:

- `--report 100:3001,1001`: define report 100 holding variables 3001 (`LotId`) and 1001 (`Temp`).
- `--link 5001:100`: send report 100 whenever event 5001 (`LotStarted`) happens.
- `--alarms`: enable all alarms.
- `--control 1099`: read the control state from status variable 1099.

You see the initialization steps with their acknowledge codes, then a line every few seconds:

```text
== event CEID 5001 (DATAID 1)
   RPTID 100 VID 3001 = <A "LOT-0001">
   RPTID 100 VID 1001 = <F4 239>
```

That is the whole idea of GEM. You say which values you want with which event, once, and the
tool then pushes them to you when the event happens. You never poll.

## 3. Add the library to your project

In your own project's `Cargo.toml`:

```toml
[dependencies]
gem = { git = "https://github.com/zulfikar4568/secs-connect" }
hsms = { git = "https://github.com/zulfikar4568/secs-connect" }
secs2 = { git = "https://github.com/zulfikar4568/secs-connect" }
tokio = { version = "1", features = ["rt-multi-thread", "macros", "signal"] }

[dev-dependencies]
testkit = { git = "https://github.com/zulfikar4568/secs-connect" }
```

Pin a revision (`rev = "…"`) once you depend on it in earnest. A local checkout works too:
`gem = { path = "../secs-connect/crates/gem" }`.

Which crate you need depends on how much GEM you want done for you:

| You want | Use |
| -------- | --- |
| The tool's events, alarms and values, with GEM handled for you (the usual case) | `gem` |
| To send and receive raw SECS-II messages, and handle GEM yourself | `hsms` |
| Only to encode and decode messages (e.g. a log parser) | `secs2` |
| Tests that need no machine | `testkit`, as a dev-dependency |

## 4. Gather what you need from the equipment

Every tool is different. Get these from its **GEM manual** (the vendor's "SECS/GEM interface
specification") or from the people who run it:

| What | Example | Where it goes |
| ---- | ------- | ------------- |
| IP address and HSMS port | `192.168.0.10:5000` | `hsms::Config::active(address, …)` |
| Or, for an RS-232 (SECS-I) tool: terminal server address, or serial port and baud rate | `192.168.0.20:4001`, `COM1` 9600 | `secs1::Config::host(link, …)`, see below |
| Device ID (session ID) | `0` | second argument of `Config::active` |
| Who connects: host (active) or tool (passive)? | host connects | `Config::active` or `Config::passive` |
| Events you care about (CEID) | 5001 LotStarted | `config.links` |
| Values to report with each (VID: SVID or DVID) | 3001 LotId, 1001 Temp | `config.reports` |
| ID formats | CEID as `U2`, VID as `U4` | `config.ids` |
| Control state variable (SVID) | 1099 | `config.control_state_svid` |
| Remote commands and their parameters | `START`, `PP-SELECT PPID=…` | `host.host_command` |

No manual? The probe in the next step lists the variables and events from the tool itself.

The network has to be prepared as well. HSMS has neither passwords nor encryption, so put
the tool and the host on an isolated equipment network. The tool's GEM settings (usually on
its own screen) must have HSMS enabled, in **passive** mode if the host connects, with the
same port and device ID.

## 5. Probe the real tool

Before writing any code:

```bash
cargo run -p hsms --example probe -- 192.168.0.10:5000 0
```

| You see | It means |
| ------- | -------- |
| `-- selected`, then replies | The link works. Save the `S1F12` and `S1F24` output: it lists the variables and events you can use. |
| `connection refused` | Wrong port, or HSMS is not enabled on the tool |
| `-- connected` but never `selected` | The tool may be active too (both sides waiting): try `--passive` with `0.0.0.0:5000` |
| Reject `… entity not selected` / wrong session | Wrong device ID |
| `S9F…` replies | The tool does not support that message. This is normal for some namelist requests. |
| `S1F14` with COMMACK 1 | The tool refuses communication right now (often off-line on its screen) |

`RUST_LOG=hsms=trace` prints every frame byte by byte.

**A SECS-I (RS-232) tool** is probed the same way, through its terminal server or a local
port: `cargo run -p secs1 --example secs1_probe -- 192.168.0.20:4001 0`, or
`cargo run -p secs1 --features serial --example secs1_probe -- COM1 0 --baud 9600`. Nothing
coming back (`send failed`) usually means a wrong baud rate, TX/RX not crossed, or a terminal
server in the wrong mode; `Discarded … Routing` means a wrong device ID. In the code below,
pass `secs1::Config::host(secs1::Link::TcpClient { remote }, device_id)` to `GemHost::start`
instead of the `hsms::Config`; nothing else changes. See
[`crates/secs1`](../crates/secs1/README.md).

Now run the GEM host against the real tool with the IDs you picked, before you write your own:

```bash
cargo run -p gem --example gem_host -- 192.168.0.10:5000 \
    --report 100:3001,1001 --link 5001:100 --alarms
```

Every initialization step should print `… 0 (accepted)`. Step 10 explains any other code.

## 6. Write the host

`src/main.rs`. It connects, initializes the tool, and handles what the tool sends until Ctrl-C:

```rust,no_run
use gem::{EventLink, GemConfig, GemEvent, GemHost, Id, ReportDefinition};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // (1) Where the tool is, and its device ID.
    let transport = hsms::Config::active("192.168.0.10:5000".parse()?, 0);

    // (2) What you want to hear about.
    let mut config = GemConfig::default();
    config.reports = vec![ReportDefinition::new(100u32, [3001u32, 1001])]; // LotId, Temp
    config.links = vec![EventLink::new(5001u32, [100u32])];                // on LotStarted
    config.init.enable_alarms = true;
    config.control_state_svid = Some(Id::from(1099u32));

    // (3) Start. It connects, initializes, and reconnects by itself whenever the link drops.
    let (host, mut events) = GemHost::start(transport, config).await?;

    // (4) Handle what the tool sends. Each message has already been acknowledged.
    loop {
        tokio::select! {
            event = events.recv() => match event {
                Some(GemEvent::Initialized(report)) => {
                    if !report.succeeded() {
                        eprintln!("initialization had refusals: {:#?}", report.steps);
                    }
                }
                Some(GemEvent::Collection(e)) if e.ceid == Id::from(5001u32) => {
                    let lot = e.value(&Id::from(3001u32)).and_then(|v| v.as_str());
                    let temp = e.value(&Id::from(1001u32)).and_then(|v| v.to_f64());
                    println!("lot {lot:?} started at {temp:?} °C");
                }
                Some(GemEvent::Alarm(a)) => {
                    let state = if a.is_set() { "SET" } else { "cleared" };
                    println!("alarm {} {state}: {}", a.alid, a.text);
                }
                Some(GemEvent::NotCommunicating) => eprintln!("link to the tool lost; reconnecting"),
                Some(_) => {}
                None => break,
            },
            _ = tokio::signal::ctrl_c() => break,
        }
    }
    host.close().await; // (5) Tell the tool you are leaving (Separate.req).
    Ok(())
}
```

Here is what each part does and what you change in it:

1. **Transport.** If the tool connects to you, use `Config::passive("0.0.0.0:5000", 0)`.
   Timers (T3 reply timeout and so on) are in `transport.timeouts`. The E37 defaults suit
   most tools.
2. **What to hear about.** Reports and links are sent to the tool at every connection. The
   host first deletes the tool's old reports, so restarting your program always leaves the
   tool in the state you configured. If the tool uses other ID widths, set `config.ids`
   (step 4).
3. **Start.** `start` returns as soon as the transport is running. It does not wait for the
   tool. Initialization happens in the background and ends with `GemEvent::Initialized`. If
   you want to wait for it, call `host.wait_communicating().await`.
4. **Events.** `e.value(&vid)` finds a value by the VID you defined. Values are `secs2::Item`:
   - `as_str()` for text;
   - `to_f64()`, `to_u64()` and `to_i64()` for numbers;
   - `to_string()` for SML.

   Read events promptly, but you do not have to rush: acknowledgements are already sent, so a
   slow consumer never makes the tool time out.
5. **Close.** The host also closes when it is dropped. `close().await` waits until the tool
   has been told.

To store events (in a database, a queue or MQTT), send them on a channel from this loop to a
task of your own, rather than writing from inside the loop.

## 7. Ask the tool things and command it

`host` is cheap to clone, and every request is one `await`. Requests can run at the same
time from different tasks.

```rust,no_run
use gem::{ControlState, Id};
use secs2::Item;

# async fn run(host: gem::GemHost) -> Result<(), gem::Error> {
// Current values of status variables (S1F3).
let values = host.status_values(&[Id::from(1001u32), Id::from(1002u32)]).await?;
println!("Temp = {}", values[0]);

// Control state: remote commands only work in on-line/remote.
if host.control_state(None).await? != ControlState::OnlineRemote {
    eprintln!("the tool is not in remote; ask the operator to switch it");
}

// A remote command (S2F41) with parameters.
let reply = host
    .host_command("PP-SELECT", &[(Item::ascii("PPID"), Item::ascii("PROFILE-A"))])
    .await?;
if !reply.hcack.is_accepted() {
    eprintln!("refused: {}", reply.hcack); // e.g. "HCACK 1 (command does not exist)"
}

// Change an equipment constant (S2F15).
let ack = host.set_equipment_constants(&[(Id::from(4001u32), Item::u2(250))]).await?;
assert!(ack.is_ok(), "{ack}");
# Ok(())
# }
```

All the requests are listed in [`crates/gem/README.md`](../crates/gem/README.md#requests).
Every one returns `Result`, with the errors listed there:

- `Error::Hsms(ReplyTimeout)`: no answer within T3.
- `Error::Aborted`: the tool answered `SxF0`.
- `Error::Hsms(Refused(..))`: the tool answered with an S9 error.
- Over SECS-I the same come as `Error::Secs1(..)`, plus `SendFailed`: the tool did not
  accept a block within the retry limit.

A refusal is not an error, though. It comes back as an `Ack` whose code you check.

## 8. Test your host without the tool

The tool is rarely available while you write code, and it never produces errors on demand.
`testkit` gives you a simulated tool inside your test: same messages, same acknowledge codes,
and faults when you ask for them.

`tests/host.rs` in your project. Put `#[tokio::test]` above the function so `cargo test`
runs it (left off here because this page's examples are run as doctests):

```rust
use std::time::Duration;

use gem::{EventLink, GemConfig, GemEvent, GemHost, Id, ReportDefinition};
use secs2::Item;
use testkit::{Delivery, Equipment, Response};

async fn lot_started_reaches_the_host() -> Result<(), Box<dyn std::error::Error>> {
    // (1) The tool, described as in its manual. Port 0 picks a free port.
    let tool = Equipment::builder()
        .status_variable(1001u32, "Temp", "C", Item::f4(245.0))
        .data_variable(3001u32, "LotId", "", Item::ascii(""))
        .collection_event(5001u32, "LotStarted", [3001u32, 1001])
        .listen("127.0.0.1:0".parse()?)
        .await?;

    // (2) Your host, pointed at it.
    let config = GemConfig {
        reports: vec![ReportDefinition::new(100u32, [3001u32, 1001])],
        links: vec![EventLink::new(5001u32, [100u32])],
        ..GemConfig::default()
    };
    let mut transport = hsms::Config::active(tool.addr(), 0);
    transport.timeouts.t3 = Duration::from_secs(1); // a timeout test takes 1 s, not 45
    let (host, mut events) = GemHost::start(transport, config).await?;
    host.wait_communicating().await?;
    while !matches!(events.recv().await, Some(GemEvent::Initialized(_))) {}

    // (3) Check what your host did to the tool.
    assert!(tool.state().enabled_events.contains(&testkit::Id::from(5001u32)));

    // (4) Make something happen on the tool.
    tool.set_value(3001u32, Item::ascii("LOT-42"))?;
    assert_eq!(tool.trigger(5001u32).await?, Delivery::Acknowledged(0));

    // (5) Check your host saw it.
    let event = loop {
        if let Some(GemEvent::Collection(e)) = events.recv().await { break e; }
    };
    assert_eq!(event.value(&Id::from(3001u32)), Some(&Item::ascii("LOT-42")));

    // (6) A fault: the tool stops answering S1F3, so the host must hit T3 and recover.
    tool.once(1, 3, Response::Ignore);
    assert!(host.status_values(&[Id::from(1001u32)]).await.is_err());
    assert!(host.status_values(&[Id::from(1001u32)]).await.is_ok());

    host.close().await;
    Ok(())
}
# #[tokio::main(flavor = "current_thread")]
# async fn main() { lot_started_reaches_the_host().await.unwrap() }
```

Faults worth a test each, because real tools produce them:

| Make the tool… | With |
| -------------- | ---- |
| refuse communication at first | `tool.once(1, 13, Response::sml("<L [2] <B 1> <L [0]>>"))` |
| answer late (past T3) | `tool.once(1, 3, Response::Default.after(Duration::from_secs(60)))` |
| reject a message | `tool.once(2, 41, Response::Reject)` |
| not support a message | `tool.once(2, 41, Response::Refuse(S9Error::UnrecognizedFunction))` |
| refuse a remote command | `.remote_command("START", 2)` on the builder (HCACK 2) |
| be in local mode | `tool.set_control_state(ControlState::OnlineLocal)` |
| drop the link | `tool.disconnect().await` |
| answer every S1F3 your way | `.on(1, 3, \|message\| Response::sml("<L [1] <F4 999>>"))` on the builder |

The full list is in [`crates/testkit/README.md`](../crates/testkit/README.md#scripts-and-faults).
In these tests, set short timers (`transport.timeouts.t3 = Duration::from_secs(1)` on the host,
`.timeouts(...)` on the tool) so a timeout test takes a second, not 45.

## 9. Before production

- **Timers.** Keep the E37 defaults (T3 45 s and so on) unless the tool's manual says
  otherwise. Turn linktest on (`timeouts.linktest = Some(Duration::from_secs(60))`) so a dead
  link is noticed even when the tool is quiet.
- **One host per tool connection.** HSMS-SS is one session, so two programs cannot both talk
  to the same port. Run one host per tool and share its events inside your system.
- **Restarts are safe.** At every connection the host clears and redefines its reports.
  Nothing has to be cleaned up by hand.
- **Logs.** Use `tracing`. `RUST_LOG=gem=info,hsms=info` is enough for normal running.
  `hsms=trace` logs every message as SML, which is what a tool vendor asks for when there is
  a dispute.
- **Network.** Use an isolated equipment network. In passive mode, bind to that network's
  interface, not `0.0.0.0`.

## 10. When something goes wrong

| Symptom | Likely cause | What to do |
| ------- | ------------ | ---------- |
| Initialization step `DRACK 2` / `LRACK 2` | ID format differs from the tool's | Set `config.ids` from the manual (e.g. `IdFormat::U2`) |
| `DRACK 4` / `LRACK 4` | A VID or CEID does not exist on the tool | Compare with the probe's `S1F12`/`S1F22`/`S1F24` |
| `ERACK 1` on enabling events | A CEID does not exist | Same as above |
| `HCACK 1` | The command name differs | Check spelling and case in the manual |
| `HCACK 2` | The tool cannot do it now | Check the control state is on-line/remote and the tool is idle |
| `HCACK 3` | A parameter is wrong | `reply.parameters` names it with its CPACK |
| Never `Communicating`, S1F14 COMMACK 1 again and again | The tool is off-line | Put it on-line on its screen. The host keeps retrying every 10 s. |
| `ReplyTimeout` | The tool did not answer within T3 | Check the tool's screen and logs. Some tools are slow on large requests. |
| `Refused(S9F5 …)` | The tool does not support that message | Normal for optional GEM features. Do without it. |
| Connects, then drops every T7 (10 s) | Device ID or active/passive mismatch | Step 5 |
| Events arrive with `vids: None` | The tool sends a report the host did not define | Another host defined it, or reports were changed on the tool. Restart the host to redefine them. |

Background on the behaviour behind these:

- [`docs/gem.md`](gem.md): state models, every message, what tools do differently.
- [`docs/hsms.md`](hsms.md): frames, timers, the state machine.
- [`docs/secs-ii-encoding.md`](secs-ii-encoding.md): the bytes.
