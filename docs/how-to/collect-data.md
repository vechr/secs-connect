# Collect data

Every way GEM gets data from a tool to the host, when to use which, and how to set each up.
Assumes [Tutorial 4](../tutorial/04-gem-host.md). Every example runs against `secs-testkit`.

| You want | Use | Section |
| -------- | --- | ------- |
| values when something happens | reports linked to events | [1](#1-reports-linked-to-events) |
| events from reports the tool has built in | built-in reports | [2](#2-built-in-reports) |
| events that name their own values | annotated reports | [3](#3-annotated-reports) |
| values on a timer, without an event | traces | [4](#4-traces) |
| nothing lost while the host is away | spooling | [5](#5-spooling) |
| the current values, now | requests | [6](#6-reading-on-demand) |

Data collection fails most often on ID formats: [section 7](#7-id-formats).

## 1. Reports linked to events

The normal way. Define reports (sets of VIDs), link them to events (CEIDs); the host does
both at every connection, then enables the linked events:

```rust
use secs_gem::{EventLink, GemConfig, GemEvent, GemHost, Id, ReportDefinition};
use secs2::Item;
use secs_testkit::Equipment;

# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
let tool = Equipment::builder()
    .status_variable(1001u32, "Temp", "C", Item::f4(245.0))
    .data_variable(3001u32, "LotId", "", Item::ascii("LOT-1"))
    .data_variable(3002u32, "Recipe", "", Item::ascii("PROFILE-A"))
    .collection_event(5001u32, "LotStarted", [3001u32, 3002, 1001])
    .collection_event(5004u32, "LotCompleted", [3001u32])
    .listen("127.0.0.1:0".parse()?)
    .await?;

let config = GemConfig {
    reports: vec![
        ReportDefinition::new(100u32, [3001u32, 3002]), // identity of the lot
        ReportDefinition::new(101u32, [1001u32]),       // process value
    ],
    links: vec![
        EventLink::new(5001u32, [100u32, 101]), // LotStarted: both reports
        EventLink::new(5004u32, [100u32]),      // LotCompleted: the lot only
    ],
    ..GemConfig::default()
};
let (host, mut events) = GemHost::start(hsms::Config::active(tool.addr(), 0), config).await?;
while !matches!(events.recv().await, Some(GemEvent::Initialized(_))) {}

tool.trigger(5001u32).await?;
let e = loop {
    if let Some(GemEvent::Collection(e)) = events.recv().await { break e; }
};
assert_eq!(e.reports.len(), 2);
assert_eq!(e.value(&Id::from(3002u32)), Some(&Item::ascii("PROFILE-A")));
assert_eq!(e.value(&Id::from(1001u32)), Some(&Item::f4(245.0)));

// Ask for an event's report at any time, as if it had just happened (S6F15):
let now = host.request_event_report(&Id::from(5004u32)).await?;
assert_eq!(now.value(&Id::from(3001u32)), Some(&Item::ascii("LOT-1")));
# host.close().await;
# Ok(())
# }
```

Design notes:

- A report may be linked to several events, and an event may carry several reports.
- Use VIDs the event **offers** (S1F24 lists them): a variable that is not valid at that
  event is reported with whatever value it last had.
- Changing reports at run time: `define_reports`, `link_events`, `enable_events` do what
  initialization does, one step each. `delete_all_reports` clears everything the host
  defined.
- The host decodes S6F11 with the definitions it made. `host.reports()` shows them.

## 2. Built-in reports

Some tools come with fixed reports that the host never defines, documented in the GEM
manual ("report 1 is sent with every event and contains…"). Declare them, so their values
are named:

```rust
use secs_gem::{GemConfig, InitSteps, ReportDefinition};

let config = GemConfig {
    // RPTIDs unique across the tool:
    predefined_reports: vec![ReportDefinition::new(1u32, [1001u32, 1002])],
    // RPTIDs numbered per event (report 1 of event 500 is not report 1 of event 501):
    predefined_event_reports: vec![
        (500u32.into(), ReportDefinition::new(1u32, [3001u32])),
        (501u32.into(), ReportDefinition::new(1u32, [3002u32])),
    ],
    // Nothing to define: do not touch the tool's reports.
    init: InitSteps { define_reports: false, ..InitSteps::default() },
    ..GemConfig::default()
};
# let _ = config;
```

A report is looked up for its event first, then among the host's definitions, then among
the built-in ones. Deleting the host's reports leaves the built-in ones. A report that is
in none of them still arrives, with `vids: None` and its values in order.

## 3. Annotated reports

S6F13 (annotated event report) carries each value **with** its VID, so no definition is
needed to read it. The host acknowledges it with S6F14 and delivers it as an ordinary
`GemEvent::Collection`. Tools that send S6F13 usually let you choose it in their settings.
On request, `request_annotated_event_report` (S6F17) and `request_annotated_report` (S6F21)
return the same form:

```rust
use secs_gem::{EventLink, GemConfig, GemEvent, GemHost, Id, ReportDefinition};
use secs2::Item;
use secs_testkit::Equipment;

# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
let tool = Equipment::builder()
    .data_variable(3001u32, "LotId", "", Item::ascii("LOT-1"))
    .collection_event(5001u32, "LotStarted", [3001u32])
    .listen("127.0.0.1:0".parse()?)
    .await?;
let config = GemConfig {
    reports: vec![ReportDefinition::new(100u32, [3001u32])],
    links: vec![EventLink::new(5001u32, [100u32])],
    ..GemConfig::default()
};
let (host, mut events) = GemHost::start(hsms::Config::active(tool.addr(), 0), config).await?;
while !matches!(events.recv().await, Some(GemEvent::Initialized(_))) {}

tool.trigger_annotated(5001u32).await?; // S6F13
let e = loop {
    if let Some(GemEvent::Collection(e)) = events.recv().await { break e; }
};
assert_eq!(e.value(&Id::from(3001u32)), Some(&Item::ascii("LOT-1")));

let pairs = host.request_annotated_report(&Id::from(100u32)).await?; // S6F21
assert_eq!(pairs, [(Id::from(3001u32), Item::ascii("LOT-1"))]);
# host.close().await;
# Ok(())
# }
```

## 4. Traces

A trace samples status variables on a timer, with no event: temperatures every second
during a process, for instance. `start_trace` sends S2F23; the samples arrive as
`GemEvent::Trace`, each already acknowledged (S6F2):

```rust
use std::time::Duration;

use secs_gem::messages::s2::TraceRequest;
use secs_gem::{GemConfig, GemEvent, GemHost, Id};
use secs2::Item;
use secs_testkit::Equipment;

# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
let tool = Equipment::builder()
    .status_variable(1001u32, "Temp", "C", Item::f4(245.0))
    .status_variable(1002u32, "ConveyorSpeed", "mm/s", Item::u2(80))
    .listen("127.0.0.1:0".parse()?)
    .await?;
let (host, mut events) = GemHost::start(hsms::Config::active(tool.addr(), 0), GemConfig::default()).await?;
host.wait_communicating().await?;

let trace = TraceRequest {
    trid: 1u32.into(),                          // your name for the trace
    period: Duration::from_millis(100),         // DSPER "00000010": every 0.1 s
    total_samples: 6,                           // TOTSMP: then it stops by itself
    group_size: 3,                              // REPGSZ: 3 samples per S6F1
    svids: vec![Id::from(1001u32), Id::from(1002u32)],
};
let tiaack = host.start_trace(&trace).await?;
assert!(tiaack.is_ok(), "{tiaack}"); // e.g. TIAACK 4 (unknown SVID)

for _ in 0..2 {
    let data = loop {
        if let Some(GemEvent::Trace(data)) = events.recv().await { break data; }
    };
    // 3 samples × 2 SVs, sample after sample; SMPLN is the group's last sample.
    for (i, sample) in data.values.chunks(trace.svids.len()).enumerate() {
        let n = data.sample as usize - 3 + i + 1;
        println!("sample {n} at {}: Temp {} Speed {}", data.time, sample[0], sample[1]);
    }
}
// A trace can also be stopped early: host.stop_trace(&Id::from(1u32)) (TOTSMP 0).
# host.close().await;
# Ok(())
# }
```

Choose the group size so that S6F1 arrives every few seconds, not every sample: each S6F1
is a transaction on the link.

## 5. Spooling

When the link is down, a tool that supports spooling keeps the messages of the streams the
host chose, and sends them when asked. Set it up once with S2F43, then after a reconnection
ask for the spool with S6F23:

```rust
use std::time::Duration;

use secs_gem::{EventLink, GemConfig, GemEvent, GemHost, ReportDefinition};
use secs2::Item;
use secs_testkit::{Delivery, Equipment};

# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
let tool = Equipment::builder()
    .data_variable(3001u32, "LotId", "", Item::ascii("LOT-1"))
    .collection_event(5001u32, "LotStarted", [3001u32])
    .listen("127.0.0.1:0".parse()?)
    .await?;
let mut transport = hsms::Config::active(tool.addr(), 0);
transport.timeouts.t5 = Duration::from_millis(500);
let config = GemConfig {
    reports: vec![ReportDefinition::new(100u32, [3001u32])],
    links: vec![EventLink::new(5001u32, [100u32])],
    ..GemConfig::default()
};
let (host, mut events) = GemHost::start(transport, config).await?;
while !matches!(events.recv().await, Some(GemEvent::Initialized(_))) {}

// Spool S6F11 (stream 6, function 11) while the host is away.
let reply = host.reset_spooling(&[(6, vec![11])]).await?;
assert!(reply.rspack.is_ok());

// The link drops; the tool keeps working.
tool.disconnect();
while tool.is_selected() {
    tokio::time::sleep(Duration::from_millis(5)).await; // until the drop has taken effect
}
assert_eq!(tool.trigger(5001u32).await?, Delivery::Spooled);

// The host reconnects and initializes; then it asks for what it missed.
while !matches!(events.recv().await, Some(GemEvent::Initialized(_))) {}
assert!(host.request_spooled_data(false).await?.is_ok()); // RSDA 0; `true` would purge
let missed = loop {
    if let Some(GemEvent::Collection(e)) = events.recv().await { break e; }
};
assert_eq!(missed.value(&3001u32.into()), Some(&Item::ascii("LOT-1")));
# host.close().await;
# Ok(())
# }
```

Spooled messages arrive as ordinary events, with the values they had when they happened. A
real tool's spool has a size limit (often a status variable reports how full it is); request
it soon after reconnecting. Stream 1 is never spooled.

## 6. Reading on demand

When a value is needed now rather than at an event:

| Request | Gives |
| ------- | ----- |
| `status_values(&svids)` (S1F3) | current values of status variables |
| `equipment_constants(&ecids)` (S2F13) | current settings |
| `request_event_report(&ceid)` (S6F15) | an event's linked reports, now |
| `request_report(&rptid)` (S6F19) | one report's values, now |

Polling with these instead of events is possible, but every call is a transaction: prefer
events and traces for anything periodic.

## 7. ID formats

IDs travel as one item each, and every tool has its own formats: CEIDs as `U2`, VIDs as `U4`,
text IDs as `A`. Sending an ID in the wrong format is the most common reason for DRACK 2 or
LRACK 2 ("invalid format"). Take the formats from the GEM manual, or from the probe's output
(the S1F24 reply shows how the tool writes its CEIDs and VIDs):

```rust
use secs_gem::{EventLink, GemConfig, IdFormat, IdFormats, ReportDefinition};

let config = GemConfig {
    ids: IdFormats {
        ceid: IdFormat::U2,
        vid: IdFormat::U4,
        rptid: IdFormat::U2,
        dataid: IdFormat::U4,
        ..IdFormats::default()
    },
    // Text IDs work the same way, with IdFormat::A:
    reports: vec![ReportDefinition::new(100u32, [3001u32])],
    links: vec![EventLink::new(5001u32, [100u32])],
    ..GemConfig::default()
};
# let _ = config;
```

Receiving is lenient: `U2 7`, `U4 7` and `I4 7` are the same `Id`, so values are found
whatever width the tool sends.

## 8. Large setups and multi-block inquire

Some tools (SECS-I ones especially) refuse a stream 2 message longer than one SECS-I block
(244 bytes) unless asked first with S2F39. With `multi_block_inquire`, the host asks before
every S2F15, S2F33, S2F35, S2F45 and S2F49 that long, and sends only on GRANT 0; otherwise
the call fails with `Error::NotGranted`:

```rust
let config = secs_gem::GemConfig { multi_block_inquire: true, ..secs_gem::GemConfig::default() };
# let _ = config;
```
