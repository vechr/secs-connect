# Tutorial 6: testing your host with `secs-testkit`

**Goal**: automated tests for a host: that it sets the tool up right, handles what the tool
sends, and survives what real tools do wrong.
**You need**: [Tutorial 5](05-requests-and-commands.md).
**Time**: 45 minutes.

[← Requests and commands](05-requests-and-commands.md) · [Next: SECS-I tools →](07-secs1-tools.md)

The tool is rarely available while you write code, and it never fails on demand. `secs-testkit`
puts a simulated tool inside the test: a real HSMS-SS server on a local port, with a GEM
model that answers like equipment does, records what the host did, and produces faults when
asked. Your host connects to it exactly as it would to the real tool.

```toml
[dev-dependencies]
secs-testkit = "0.1"
tokio = { version = "1", features = ["rt-multi-thread", "macros"] }
```

In your project the tests below go in `tests/*.rs` with `#[tokio::test]` on each function;
here they are wrapped in a `main` because this page itself is run as a test.

## Step 1: describe the tool

Write the builder from the tool's GEM manual: the variables, events, alarms, constants and
commands your host uses. Keep it in one helper so every test shares it:

```rust
use std::time::Duration;

use secs2::Item;
use secs_testkit::{Equipment, EquipmentBuilder};

/// The tool, as its GEM manual describes it.
fn tool() -> EquipmentBuilder {
    Equipment::builder()
        .identity("REFLOW-7", "2.1")                       // S1F2 / S1F14
        .device_id(0)
        .status_variable(1001u32, "Temp", "C", Item::f4(245.0))
        .control_state_svid(1099u32)
        .data_variable(3001u32, "LotId", "", Item::ascii(""))
        .collection_event(5001u32, "LotStarted", [3001u32, 1001])
        .alarm(7001u32, 4, "Overheat")
        .remote_command("START", 0)
        .prompt(Duration::from_secs(5))                    // how long expect() waits
}
# let _ = tool();
```

The builder validates itself: an event naming a variable that does not exist is an error at
`listen`, so the description cannot silently disagree with itself.

## Step 2: the first test

Arrange, act, assert, with the tool on one side and your host on the other:

```rust
use secs_gem::{EventLink, GemConfig, GemEvent, GemEvents, GemHost, Id, ReportDefinition};
use secs2::Item;
use secs_testkit::{Delivery, Equipment};

/// Your host's configuration, as your application builds it.
fn host_config() -> GemConfig {
    GemConfig {
        reports: vec![ReportDefinition::new(100u32, [3001u32, 1001])],
        links: vec![EventLink::new(5001u32, [100u32])],
        ..GemConfig::default()
    }
}

/// Waits for the first event matching `wanted`; fails the test after 5 s instead of hanging.
async fn next(events: &mut GemEvents, wanted: impl Fn(&GemEvent) -> bool) -> GemEvent {
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let event = events.recv().await.expect("host running");
            if wanted(&event) {
                return event;
            }
        }
    })
    .await
    .expect("event within 5 s")
}

async fn a_started_lot_reaches_the_host() -> Result<(), Box<dyn std::error::Error>> {
    // Arrange: the tool on a free port, the host pointed at it.
    let tool = Equipment::builder()
        .status_variable(1001u32, "Temp", "C", Item::f4(245.0))
        .data_variable(3001u32, "LotId", "", Item::ascii(""))
        .collection_event(5001u32, "LotStarted", [3001u32, 1001])
        .listen("127.0.0.1:0".parse()?)
        .await?;
    let (host, mut events) =
        GemHost::start(hsms::Config::active(tool.addr(), 0), host_config()).await?;
    next(&mut events, |e| matches!(e, GemEvent::Initialized(_))).await;

    // The host configured the tool as intended.
    let state = tool.state();
    assert_eq!(state.reports[&secs_testkit::Id::from(100u32)].len(), 2);
    assert!(state.enabled_events.contains(&secs_testkit::Id::from(5001u32)));

    // Act: on the tool, a lot starts.
    tool.set_value(3001u32, Item::ascii("LOT-42"))?;
    assert_eq!(tool.trigger(5001u32).await?, Delivery::Acknowledged(0));

    // Assert: the host saw it, with the values named.
    let GemEvent::Collection(e) = next(&mut events, |e| matches!(e, GemEvent::Collection(_))).await
    else { unreachable!() };
    assert_eq!(e.value(&Id::from(3001u32)), Some(&Item::ascii("LOT-42")));

    host.close().await;
    Ok(())
}
# #[tokio::main(flavor = "current_thread")]
# async fn main() { a_started_lot_reaches_the_host().await.unwrap() }
```

Three ways to check what the host did:

| Check | With |
| ----- | ---- |
| the GEM state it built on the tool | `tool.state()`: reports, links, enabled events and alarms, control state, constants' values via `tool.value(id)`, recipes, terminal text, commands received, traces, spooling |
| the exact messages it sent, in order | `tool.expect("S2F33").await` (fails after the prompt time), `tool.recv()`, `tool.history()` |
| that it sent nothing more | `tool.expect_quiet(Duration::from_millis(500)).await` |

`trigger` returns the host's acknowledgement: `Acknowledged(0)` means your host answered
S6F12 with 0. `NotEnabled` means it never enabled the event, a configuration bug the test
just caught.

## Step 3: script the tool

Without a script the tool answers from its GEM model. A script changes one answer, or every
answer to a kind of message:

```rust
use secs_gem::{GemConfig, GemHost, Id};
use secs2::Item;
use secs_testkit::{Equipment, Response};

# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
let tool = Equipment::builder()
    .status_variable(1001u32, "Temp", "C", Item::f4(245.0))
    // Every S2F41 "STOP" is refused with HCACK 2; anything else goes to the model.
    .on(2, 41, |m| match m.body().and_then(|b| b.get(0)).and_then(|r| r.as_str()) {
        Some("STOP") => Response::sml("<L [2] <B 2> <L [0]>>"),
        _ => Response::Default,
    })
    .listen("127.0.0.1:0".parse()?)
    .await?;
let (host, _events) = GemHost::start(hsms::Config::active(tool.addr(), 0), GemConfig::default()).await?;
host.wait_communicating().await?;

assert_eq!(host.host_command("STOP", &[]).await?.hcack.code, 2);

// Only the next S1F3 gets this reply; the one after is the model's again.
tool.once(1, 3, Response::sml("<L [1] <F4 999.0>>"));
assert_eq!(host.status_values(&[Id::from(1001u32)]).await?, [Item::f4(999.0)]);
assert_eq!(host.status_values(&[Id::from(1001u32)]).await?, [Item::f4(245.0)]);
# host.close().await;
# Ok(())
# }
```

`Response::Default` is the model's answer, so a handler can change one case and leave the
rest. Several `once` for the same message are used in order.

## Step 4: test the faults real tools produce

A host that only ever saw a well-behaved tool is untested. One test per fault:

```rust
use std::time::Duration;

use secs_gem::{Error, GemConfig, GemEvent, GemHost, Id};
use secs2::Item;
use secs_testkit::{ControlState, Equipment, Response};

# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
let tool = Equipment::builder()
    .status_variable(1001u32, "Temp", "C", Item::f4(245.0))
    .remote_command("START", 0)
    .timeouts(hsms::Timeouts { t5: Duration::from_millis(100), ..hsms::Timeouts::default() })
    .listen("127.0.0.1:0".parse()?)
    .await?;

// Short timers on the host, so a timeout test takes a second, not 45.
let mut transport = hsms::Config::active(tool.addr(), 0);
transport.timeouts.t3 = Duration::from_millis(500);
transport.timeouts.t5 = Duration::from_millis(100);
let config = GemConfig { establish_retry: Duration::from_millis(100), ..GemConfig::default() };

// The tool refuses communication at first (COMMACK 1): the host must retry S1F13.
tool.once(1, 13, Response::sml("<L [2] <B 1> <L [0]>>"));
let (host, mut events) = GemHost::start(transport, config).await?;
let report = loop {
    if let Some(GemEvent::Initialized(r)) = events.recv().await { break r; }
};
assert_eq!(report.establish_attempts, 2);

// No answer within T3; then the host must still work.
tool.once(1, 3, Response::Ignore);
assert!(matches!(
    host.status_values(&[Id::from(1001u32)]).await,
    Err(Error::Hsms(hsms::Error::ReplyTimeout { .. }))
));
assert!(host.status_values(&[Id::from(1001u32)]).await.is_ok());

// The operator put the tool in local: remote commands are refused (HCACK 2).
tool.set_control_state(ControlState::OnlineLocal);
assert_eq!(host.host_command("START", &[]).await?.hcack.code, 2);
tool.set_control_state(ControlState::OnlineRemote);

// The tool crashes: the host must notice, reconnect, and initialize again.
tool.disconnect();
while !matches!(events.recv().await, Some(GemEvent::NotCommunicating)) {}
while !matches!(events.recv().await, Some(GemEvent::Initialized(_))) {}
assert!(host.status_values(&[Id::from(1001u32)]).await.is_ok());
# host.close().await;
# Ok(())
# }
```

The faults available:

| Make the tool… | With |
| -------------- | ---- |
| not answer (host T3) | `tool.once(s, f, Response::Ignore)` |
| answer late | `Response::Default.after(Duration::from_secs(60))`, or any response `.after(…)` |
| abort (`SxF0`) | `Response::Abort` |
| refuse with S9F1/3/5/7/11 | `Response::Refuse(S9Error::UnrecognizedFunction)` |
| reject at the HSMS level | `Response::Reject(RejectReason::…)` |
| send a malformed reply | `Response::RawBody(vec![0xFF])` |
| drop the connection | `Response::Disconnect`, `tool.disconnect()`; `Response::Separate`, `tool.separate()` |
| refuse the HSMS Select | `.select_status(SelectStatus::NotReady)` on the builder |
| leave Linktest unanswered | `.answer_linktest(false)` |
| be off-line, local, remote | `.control_state(…)` / `tool.set_control_state(…)` |
| require S1F13 first (abort everything else) | `.strict_communication(true)` |
| open communication itself (send S1F13) | `.initiate_communication(retry)` |
| send any bytes at all | `tool.send_raw(&bytes)` |

## Step 5: make the tool talk

Everything a tool sends on its own has a method, each returning the host's acknowledgement:

```rust
use secs_gem::{GemConfig, GemEvent, GemHost};
use secs2::Item;
use secs_testkit::{Delivery, Equipment};

# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
let tool = Equipment::builder()
    .status_variable(1001u32, "Temp", "C", Item::f4(245.0))
    .collection_event(5002u32, "OverheatSet", [1001u32])
    .alarm(7001u32, 4, "Overheat")
    .alarm_events(7001u32, 5002u32, 5002u32) // the alarm also triggers event 5002
    .listen("127.0.0.1:0".parse()?)
    .await?;
let mut config = GemConfig::default();
config.init.enable_alarms = true;
let (host, mut events) = GemHost::start(hsms::Config::active(tool.addr(), 0), config).await?;
while !matches!(events.recv().await, Some(GemEvent::Initialized(_))) {}

assert_eq!(tool.set_alarm(7001u32).await?, Delivery::Acknowledged(0));   // S5F1
assert_eq!(tool.send_terminal(0, "door open").await?, Delivery::Acknowledged(0)); // S10F1
assert_eq!(tool.request_time().await?.len(), 16);                         // S2F17 → host clock

// Event 5002 was not enabled by this host: not sent.
assert_eq!(tool.trigger(5002u32).await?, Delivery::NotEnabled);
# host.close().await;
# Ok(())
# }
```

| Method | Sends |
| ------ | ----- |
| `trigger(ceid)` / `trigger_annotated(ceid)` | S6F11 / S6F13, when the host enabled the event |
| `set_alarm(alid)` / `clear_alarm(alid)` | S5F1 when enabled, then the alarm's event |
| `send_terminal(tid, text)` | S10F1 |
| `request_time()` | S2F17 |
| (a trace the host started with S2F23) | S6F1 on its timer |
| `send(message)` | anything |

## Step 6: organize the tests

- **One builder helper** for the tool (step 1), one for your host's config, one `next` helper
  with a timeout: no test should be able to hang.
- **Short timers** everywhere: `t3` of 0.5–1 s on the host, `.timeouts(...)` on the tool.
- **One fault per test**, named after what the host must do: `retries_refused_communication`,
  `recovers_from_t3`, `reinitializes_after_reconnect`.
- **Ports**: always `127.0.0.1:0`; tests then run in parallel safely.
- **CI**: these are ordinary `cargo test` tests. They need no network beyond loopback and no
  privileges.

Every message the simulated tool understands, with its request, reply and codes, is listed
in the [testkit messages reference](../reference/testkit-messages.md). How the simulator is
built is in [Internals: `secs-testkit`](../internals/testkit.md).

## Next

[Tutorial 7](07-secs1-tools.md): the same host, for a tool that speaks SECS-I over RS-232.
