# Go to production

How to structure a host application, and what to check before it runs against production
equipment. Assumes the [tutorial](../README.md#tutorial).

## Structure the application

**One `GemHost` per tool connection.** HSMS-SS is one session per port, and SECS-I one line:
two programs cannot both talk to the same tool. Run one host per tool and share its data
inside your system.

**Read events in one loop, work elsewhere.** The host acknowledges every message before the
event reaches you, so a slow consumer never makes the tool time out; but events queue in
memory while you are slow. Keep the event loop short: turn each event into your own record
and send it on a channel to a task that stores or forwards it (database, MQTT, a queue):

```rust
use std::time::Duration;

use secs_gem::{EventLink, GemConfig, GemEvent, GemHost, Id, ReportDefinition};
use secs2::Item;
use tokio::sync::mpsc;

/// Your record, independent of SECS types.
#[derive(Debug)]
enum ToolRecord {
    LotStarted { tool: String, lot: String, temp: Option<f64> },
    Alarm { tool: String, alid: String, set: bool, text: String },
    Link { tool: String, up: bool },
}

/// One task per tool: reads its events, sends records on.
async fn run_tool(name: String, host: GemHost, mut events: secs_gem::GemEvents, out: mpsc::Sender<ToolRecord>) {
    while let Some(event) = events.recv().await {
        let record = match event {
            GemEvent::Collection(e) if e.ceid == Id::from(5001u32) => ToolRecord::LotStarted {
                tool: name.clone(),
                lot: e.value(&Id::from(3001u32)).and_then(Item::as_str).unwrap_or("").to_string(),
                temp: e.value(&Id::from(1001u32)).and_then(Item::to_f64),
            },
            GemEvent::Alarm(a) => ToolRecord::Alarm {
                tool: name.clone(), alid: a.alid.to_string(), set: a.is_set(), text: a.text,
            },
            GemEvent::Communicating => ToolRecord::Link { tool: name.clone(), up: true },
            GemEvent::NotCommunicating => ToolRecord::Link { tool: name.clone(), up: false },
            _ => continue,
        };
        // A full channel slows this loop, never the tool: acknowledgements are already sent.
        if out.send(record).await.is_err() {
            break; // the consumer is gone: shutting down
        }
    }
    host.close().await;
}

# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
# let tool = secs_testkit::Equipment::builder()
#     .status_variable(1001u32, "Temp", "C", Item::f4(245.0))
#     .data_variable(3001u32, "LotId", "", Item::ascii("LOT-7"))
#     .collection_event(5001u32, "LotStarted", [3001u32, 1001])
#     .listen("127.0.0.1:0".parse()?).await?;
# let address = tool.addr();
let config = GemConfig {
    reports: vec![ReportDefinition::new(100u32, [3001u32, 1001])],
    links: vec![EventLink::new(5001u32, [100u32])],
    ..GemConfig::default()
};
let (records_tx, mut records) = mpsc::channel(1024);
let (host, events) = GemHost::start(hsms::Config::active(address, 0), config).await?;
tokio::spawn(run_tool("OVEN-1".into(), host.clone(), events, records_tx));

// The consumer: here it prints; in production it writes to a database or a broker.
host.wait_communicating().await?;
# tokio::time::sleep(Duration::from_millis(200)).await;
# tool.trigger(5001u32).await?;
while let Some(record) = records.recv().await {
    println!("{record:?}");
    if matches!(record, ToolRecord::LotStarted { .. }) { break; }
}
# host.close().await;
# Ok(())
# }
```

**Requests from elsewhere.** `GemHost` is cheap to clone: hand a clone to the part of your
system that sends commands (an HTTP API, a job runner). Requests made while the link is down
fail at once with `NotSelected` (HSMS) or `NotConnected` (SECS-I); retry after
`host.wait_communicating()`, or report the tool as unavailable.

**Monitoring.** `host.comm_state()` and `host.comm_state_changes()` (a `watch` receiver) give
the communication state at any time; `GemEvent::Transport` gives the connection's events with
their reasons.

## Configure for the plant, not for the test

| Setting | Production value | Why |
| ------- | ---------------- | --- |
| `timeouts.t3` | the E37 default, 45 s, unless the manual says otherwise | some tools are slow on large requests |
| `timeouts.linktest` | `Some(60 s)` (the default) | a dead link is noticed even when the tool is quiet |
| `timeouts.t5` | 10 s (default) | the reconnect pace; lower floods the tool's log |
| `establish_retry` | 10 s (default) | E30's EstablishCommunicationsTimeout |
| `config.ids` | from the GEM manual | the most common cause of DRACK/LRACK 2 |
| `init.set_time` | `true` if the plant wants tool clocks synchronized | S2F31 at every connection |
| `unhandled` | `Abort` (default) | a tool waiting for an answer to a message you ignore would time out |

Keep the configuration in a file per tool (address, device ID, IDs, reports and links) and
build the `GemConfig` from it; tests can then load the same file against a `secs-testkit`
description of the tool.

## Restarts are safe

At every connection the host disables all events, deletes all reports and defines its own
again. Restarting the host, or the tool, always leaves the tool configured as `GemConfig`
says, with nothing to clean up by hand. The flip side: **two hosts must never share a tool**,
because each would delete the other's reports.

## Logging

The crates log with `tracing`. Install any subscriber in `main`:

```rust,no_run
tracing_subscriber::fmt()
    .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| "secs_gem=info,hsms=info,secs1=info".into()))
    .init();
```

| Filter | Shows |
| ------ | ----- |
| `secs_gem=info` | communication state, initialization outcome |
| `secs_gem=debug` | every initialization step, retries |
| `hsms=debug` / `secs1=debug` | connection state changes, refused and discarded messages |
| `hsms=trace` / `secs1=trace` | every frame or block, with its header |

`hsms=trace` (every message with its header) is what a tool vendor asks for when there is a
dispute about who sent what.

## Shutdown

`host.close().await` sends HSMS Separate.req (the tool logs a clean disconnect instead of a
lost connection) and waits until the connection is closed. Dropping the last `GemHost` clone
closes it too, without waiting. On SIGTERM or Ctrl-C, close every host before exiting.

## Checklist

- [ ] One host per tool; no other host connected to the same tool.
- [ ] ID formats, reports and links taken from the GEM manual and tested against `secs-testkit`.
- [ ] The probe and the example host run cleanly against the real tool
  ([Connect a real tool](connect-a-real-tool.md)).
- [ ] Every `Initialized` report with a failed step is logged and alerted on.
- [ ] Linktest on; timers at the standard values unless the manual says otherwise.
- [ ] Events go to a channel; nothing slow runs in the event loop.
- [ ] The equipment network is isolated; passive mode binds to its interface.
- [ ] Logs at `info`, with a way to switch a single tool to `trace`.
- [ ] A test per fault the tool can produce ([Tutorial 6](../tutorial/06-testing-your-host.md)).
- [ ] The dependency is pinned to a revision (`rev = "…"`).
