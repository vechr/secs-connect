# Tutorial 4: a GEM host with `gem`

**Goal**: a host that initializes a tool and receives its events and alarms, with GEM done
for you.
**You need**: [Tutorial 3](03-talking-hsms.md).
**Time**: 30 minutes.

[← Talking HSMS](03-talking-hsms.md) · [Next: Requests and commands →](05-requests-and-commands.md)

In Tutorial 3 the host had to send S1F13, define reports, link them, enable events, and
answer every S6F11 by hand. `GemHost` does all of that, keeps doing it after every
reconnection, and hands you decoded events.

```toml
[dependencies]
gem = { git = "https://github.com/zulfikar4568/secs-connect" }
hsms = { git = "https://github.com/zulfikar4568/secs-connect" }
secs2 = { git = "https://github.com/zulfikar4568/secs-connect" }
tokio = { version = "1", features = ["rt-multi-thread", "macros", "signal"] }
```

The examples run against this simulated oven, the same as in Tutorial 1:

| ID | Kind | Name |
| -- | ---- | ---- |
| 1001 | status variable | `Temp` (F4) |
| 1099 | status variable | ControlState |
| 3001 | data variable | `LotId` (A) |
| 5001 | collection event | `LotStarted`, offers 3001 and 1001 |
| 7001 | alarm | `Overheat`, sets event 5002, clears with 5003 |

## Step 1: describe what you want

A `GemConfig` says what the host should set up on the tool. Here: *when a lot starts (event
5001), send me the lot ID (3001) and the temperature (1001)*.

```rust
use gem::{EventLink, GemConfig, Id, ReportDefinition};

let config = GemConfig {
    // Report 100 carries LotId and Temp, in this order.
    reports: vec![ReportDefinition::new(100u32, [3001u32, 1001])],
    // Send report 100 with event 5001 (LotStarted).
    links: vec![EventLink::new(5001u32, [100u32])],
    // Where the tool keeps its control state.
    control_state_svid: Some(Id::from(1099u32)),
    ..GemConfig::default()
};
assert!(config.init.define_reports); // on by default
```

The IDs (RPTID 100 is yours to choose; CEIDs and VIDs come from the tool's GEM manual or
from the probe of Tutorial 1) are `Id`s: numbers or text, whatever width the tool uses on the
wire. `config.ids` says in which formats to *send* them, `U4` by default.

## Step 2: start the host and wait for initialization

```rust
use gem::{EventLink, GemConfig, GemEvent, GemHost, Id, ReportDefinition};
use secs2::Item;
use testkit::Equipment;

# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
let tool = Equipment::builder()
    .identity("REFLOW-SIM", "1.0")
    .status_variable(1001u32, "Temp", "C", Item::f4(245.0))
    .control_state_svid(1099u32)
    .data_variable(3001u32, "LotId", "", Item::ascii(""))
    .collection_event(5001u32, "LotStarted", [3001u32, 1001])
    .listen("127.0.0.1:0".parse()?)
    .await?;

let config = GemConfig {
    reports: vec![ReportDefinition::new(100u32, [3001u32, 1001])],
    links: vec![EventLink::new(5001u32, [100u32])],
    control_state_svid: Some(Id::from(1099u32)),
    ..GemConfig::default()
};
let transport = hsms::Config::active(tool.addr(), 0);
let (host, mut events) = GemHost::start(transport, config).await?;

// Initialization runs by itself after every (re)connection and reports each step.
let report = loop {
    match events.recv().await {
        Some(GemEvent::Initialized(report)) => break report,
        Some(_) => continue,
        None => return Err("host closed".into()),
    }
};
println!("{} {}", report.online.mdln, report.online.softrev); // REFLOW-SIM 1.0
for step in &report.steps {
    println!("{:<28} {:?}", step.step, step.outcome);
}
assert!(report.succeeded());
assert_eq!(report.control_state, Some(gem::ControlState::OnlineRemote));

// What the host did to the tool, seen from the tool's side.
let state = tool.state();
assert!(state.communicating);
assert_eq!(state.links[&testkit::Id::from(5001u32)], [testkit::Id::from(100u32)]);
assert!(state.enabled_events.contains(&testkit::Id::from(5001u32)));
# host.close().await;
# Ok(())
# }
```

The initialization sequence, in order:

| Step | Message | Why |
| ---- | ------- | --- |
| establish communications | S1F13, repeated every `establish_retry` (10 s) until COMMACK 0 | GEM equipment ignores most messages before this |
| disable all events | S2F37 `<BOOLEAN FALSE> <L [0]>` | start from a known state |
| delete all reports | S2F33 with an empty list | remove what an earlier host left |
| define reports | S2F33 with `config.reports` | |
| link events | S2F35 with `config.links` | |
| enable linked events | S2F37 with the linked CEIDs | |
| optional: on-line, clock, alarms | S1F17, S2F31, S5F3 (`config.init`) | |
| read control state | S1F3 of `control_state_svid` | |

Because the host always starts from "delete everything", restarting your program, or the
tool, always leaves the tool configured exactly as `GemConfig` says.

## Step 3: receive events

When the lot starts, the tool sends S6F11. The host answers S6F12 **before** you see the
event, then gives you a `CollectionEvent` whose values are named by VID:

```rust
use gem::{EventLink, GemConfig, GemEvent, GemHost, Id, ReportDefinition};
use secs2::Item;
use testkit::{Delivery, Equipment};

# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
# let tool = Equipment::builder()
#     .status_variable(1001u32, "Temp", "C", Item::f4(245.0))
#     .data_variable(3001u32, "LotId", "", Item::ascii(""))
#     .collection_event(5001u32, "LotStarted", [3001u32, 1001])
#     .listen("127.0.0.1:0".parse()?)
#     .await?;
# let config = GemConfig {
#     reports: vec![ReportDefinition::new(100u32, [3001u32, 1001])],
#     links: vec![EventLink::new(5001u32, [100u32])],
#     ..GemConfig::default()
# };
# let (host, mut events) = GemHost::start(hsms::Config::active(tool.addr(), 0), config).await?;
# while !matches!(events.recv().await, Some(GemEvent::Initialized(_))) {}
// On the tool: a lot starts.
tool.set_value(3001u32, Item::ascii("LOT-0042"))?;
assert_eq!(tool.trigger(5001u32).await?, Delivery::Acknowledged(0)); // the host sent S6F12 0

// On the host:
let event = loop {
    if let Some(GemEvent::Collection(event)) = events.recv().await {
        break event;
    }
};
assert_eq!(event.ceid, Id::from(5001u32));
let lot = event.value(&Id::from(3001u32)).and_then(Item::as_str);
let temp = event.value(&Id::from(1001u32)).and_then(Item::to_f64);
assert_eq!((lot, temp), (Some("LOT-0042"), Some(245.0)));

// Every value with its VID:
for (vid, value) in event.values() {
    println!("VID {vid} = {value}");
}
# host.close().await;
# Ok(())
# }
```

S6F11 itself carries values only (`<L [2] <A "LOT-0042"> <F4 245>>`). The host knows which VID
each value is because it defined report 100. A report it did not define comes with
`vids: None` and its values in order; [Collect data](../how-to/collect-data.md) covers built-in
reports and annotated reports, which carry their VIDs.

## Step 4: receive alarms and the rest

```rust
use gem::{GemConfig, GemEvent, GemHost};
use testkit::{Delivery, Equipment};

# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
let tool = Equipment::builder()
    .alarm(7001u32, 4, "Overheat")
    .listen("127.0.0.1:0".parse()?)
    .await?;
let mut config = GemConfig::default();
config.init.enable_alarms = true; // S5F3 at initialization
let (host, mut events) = GemHost::start(hsms::Config::active(tool.addr(), 0), config).await?;
# while !matches!(events.recv().await, Some(GemEvent::Initialized(_))) {}

assert_eq!(tool.set_alarm(7001u32).await?, Delivery::Acknowledged(0)); // S5F1, answered S5F2 0
let alarm = loop {
    if let Some(GemEvent::Alarm(alarm)) = events.recv().await {
        break alarm;
    }
};
assert!(alarm.is_set());
assert_eq!(alarm.category(), 4); // ALCD bits 1-7: parameter control error
println!("ALARM {}: {}", alarm.alid, alarm.text);
# host.close().await;
# Ok(())
# }
```

Everything the host can report:

| Event | When | Already answered with |
| ----- | ---- | --------------------- |
| `Communicating` / `NotCommunicating` | S1F13 accepted / link lost | |
| `Initialized(report)` | the sequence of step 2 ended | |
| `Collection(event)` | S6F11 or S6F13 | S6F12 / S6F14 |
| `Alarm(alarm)` | S5F1 | S5F2 |
| `Trace(data)` | S6F1 trace data | S6F2 |
| `Terminal(text)` | S10F1 operator text | S10F2 |
| `EquipmentError(s9)` | S9Fx: the tool refused something | |
| `Unhandled(incoming)` | anything else | `SxF0`, unless `config.unhandled = Unhandled::Forward` |
| `Malformed { message, error }` | an S6F11, S5F1… with a broken body | a non-zero acknowledge code |
| `Transport(event)` | connected, selected, disconnected | |

The acknowledgement goes out before the event reaches you, so a slow consumer never makes
the tool time out. The host also answers S1F1, S1F13, S2F17 (its clock) and S6F5 by itself.

## Step 5: survive the tool going away

```rust
use gem::{CommState, GemConfig, GemEvent, GemHost};
use std::time::Duration;
use testkit::Equipment;

# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
let tool = Equipment::builder().listen("127.0.0.1:0".parse()?).await?;
let mut transport = hsms::Config::active(tool.addr(), 0);
transport.timeouts.t5 = Duration::from_millis(200); // reconnect fast, for the example
let (host, mut events) = GemHost::start(transport, GemConfig::default()).await?;
host.wait_communicating().await?;

tool.disconnect(); // the tool crashes
while !matches!(events.recv().await, Some(GemEvent::NotCommunicating)) {}
assert_eq!(host.comm_state(), CommState::NotCommunicating);

// The host reconnects (every T5), selects, sends S1F13, and initializes again.
while !matches!(events.recv().await, Some(GemEvent::Initialized(_))) {}
assert_eq!(host.comm_state(), CommState::Communicating);
host.close().await;
# Ok(())
# }
```

Nothing to do on your side but keep reading events. Requests made while the link is down
fail at once with `NotSelected`; retry them after `wait_communicating()`.

## Step 6: the whole program

Put together, a host process for one tool:

```rust,no_run
use gem::{EventLink, GemConfig, GemEvent, GemHost, Id, ReportDefinition};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let transport = hsms::Config::active("192.168.0.10:5000".parse()?, 0);
    let config = GemConfig {
        reports: vec![ReportDefinition::new(100u32, [3001u32, 1001])],
        links: vec![EventLink::new(5001u32, [100u32])],
        control_state_svid: Some(Id::from(1099u32)),
        ..GemConfig::default()
    };
    let (host, mut events) = GemHost::start(transport, config).await?;

    loop {
        tokio::select! {
            event = events.recv() => match event {
                Some(GemEvent::Initialized(report)) if !report.succeeded() => {
                    eprintln!("the tool refused part of the setup: {:#?}", report.steps);
                }
                Some(GemEvent::Collection(e)) if e.ceid == Id::from(5001u32) => {
                    let lot = e.value(&Id::from(3001u32)).and_then(|v| v.as_str());
                    let temp = e.value(&Id::from(1001u32)).and_then(|v| v.to_f64());
                    println!("lot {lot:?} started at {temp:?} °C");
                }
                Some(GemEvent::Alarm(a)) => {
                    println!("alarm {} {}: {}", a.alid, if a.is_set() { "SET" } else { "cleared" }, a.text);
                }
                Some(GemEvent::NotCommunicating) => eprintln!("link lost; reconnecting"),
                Some(_) => {}
                None => break,
            },
            _ = tokio::signal::ctrl_c() => break,
        }
    }
    host.close().await; // Separate.req: tell the tool you are leaving
    Ok(())
}
```

To store events (a database, a queue, MQTT), send them on a channel from this loop to a task
of your own instead of writing from inside the loop; see [Go to production](../how-to/production.md).

## What you learned

- `GemConfig` describes what you want; `GemHost::start` makes it so, after every connection.
- Events arrive decoded and already acknowledged; you only read them.
- Reconnection and re-initialization are automatic.

What the host does in detail (state models, what it answers by itself, stream 9) is in
[GEM behaviour](../concepts/gem-behaviour.md); how it is built is in
[Internals: `gem`](../internals/gem.md).

## Next

[Tutorial 5](05-requests-and-commands.md): asking the tool for values and commanding it.
