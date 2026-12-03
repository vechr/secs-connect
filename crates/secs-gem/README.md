# secs-gem

A SECS/GEM (SEMI E30) **host** for one piece of equipment, over HSMS-SS ([`hsms`](../hsms))
or SECS-I ([`secs1`](../secs1)), carrying SECS-II messages ([`secs2`](../secs2)).

The transport is chosen by the configuration given to `GemHost::start`; everything else is
the same on both:

```rust,no_run
# async fn run() -> Result<(), secs_gem::Error> {
use secs_gem::{GemConfig, GemHost};

// HSMS-SS
let transport = hsms::Config::active("192.168.0.10:5000".parse().unwrap(), 0);
let (host, events) = GemHost::start(transport, GemConfig::default()).await?;

// SECS-I: an RS-232 tool behind a terminal server (or `secs1::Link::Serial`, feature
// `serial` of `secs1`; or any stream through `secs1::Secs1::attach` and `GemHost::attach_secs1`)
let link = secs1::Link::TcpClient { remote: "192.168.0.20:4001".parse().unwrap() };
let (host, events) = GemHost::start(secs1::Config::host(link, 0), GemConfig::default()).await?;
# Ok(())
# }
```

Over SECS-I, initialization starts when the line opens, since SECS-I has no Select;
`GemEvent::Transport` carries `TransportEvent::Secs1(..)` events, and primaries passed on as
`GemEvent::Unhandled` carry the SECS-I header in `incoming.origin`.

- [Quick start](#quick-start)
- [What happens after connecting](#what-happens-after-connecting)
- [Events from the equipment](#events-from-the-equipment)
- [Requests](#requests)
- [IDs and their formats](#ids-and-their-formats)
- [Configuration](#configuration)
- [Typed messages without the host](#typed-messages-without-the-host)
- [Errors](#errors)
- [Trying it](#trying-it)
- [How it is tested](#how-it-is-tested)

GEM behaviour in detail, and what real equipment does differently: [`docs/concepts/gem-behaviour.md`](../../docs/concepts/gem-behaviour.md); every message and acknowledge code: [`docs/reference/gem-messages.md`](../../docs/reference/gem-messages.md); a step-by-step tutorial: [`docs/tutorial/04-gem-host.md`](../../docs/tutorial/04-gem-host.md).

## Quick start

```rust,no_run
use secs_gem::{EventLink, GemConfig, GemEvent, GemHost, Id, ReportDefinition};

# async fn run() -> Result<(), secs_gem::Error> {
let mut config = GemConfig::default();
// RPTID 100 = VIDs 1001 (LotId) and 1002 (Recipe), sent with CEID 2001 (LotStarted).
config.reports = vec![ReportDefinition::new(100u32, [1001u32, 1002])];
config.links = vec![EventLink::new(2001u32, [100u32])];
config.init.enable_alarms = true;

let transport = hsms::Config::active("192.168.0.10:5000".parse().unwrap(), 0);
let (host, mut events) = GemHost::start(transport, config).await?;

while let Some(event) = events.recv().await {
    match event {
        GemEvent::Initialized(report) if !report.succeeded() => eprintln!("{:#?}", report.steps),
        GemEvent::Collection(e) if e.ceid == Id::from(2001u32) => {
            println!("lot started: {:?}", e.value(&Id::from(1001u32)));
        }
        GemEvent::Alarm(a) if a.is_set() => println!("ALARM {}: {}", a.alid, a.text),
        _ => {}
    }
}
# Ok(())
# }
```

## What happens after connecting

Every time the connection is selected (first connect and every reconnect), the host runs:

1. **S1F13** establish communications, repeated every `establish_retry` (10 s) until COMMACK 0.
   If the equipment sends its own S1F13 first, the host accepts it and that counts.
2. `init.request_online` → **S1F17**.
3. `init.set_time` → **S2F31** with `config.clock()` (UTC `YYYYMMDDhhmmsscc` by default).
4. When `reports` or `links` are configured (`init.define_reports`, on by default):
   **S2F37** disable all events → **S2F33** delete all reports → **S2F33** define
   `reports` → **S2F35** link `links` → **S2F37** enable the linked CEIDs (skipped when linking
   was refused).
5. `init.enable_alarms` → **S5F3** for all alarms; equipment that refuses or aborts that form
   gets S5F5 and one S5F3 per alarm.
6. `control_state_svid` → **S1F3** of that SV, read as the E30 control state.

Then `GemEvent::Initialized(report)` tells what each step got back (`report.steps`, each an
acknowledge code or an error). A refused step does not stop the others. A dropped connection
stops the sequence, which starts over on the next connection.

## Events from the equipment

The host answers these itself, **before** the application sees them, so an application that
is slow to read never makes the equipment's T3 expire:

| Equipment sends | Host answers | Application gets |
| --------------- | ------------ | ---------------- |
| S6F11 event report | S6F12 ACKC6 0 (1 if malformed) | `Collection(CollectionEvent)` with values named by VID |
| S6F13 annotated event report | S6F14 ACKC6 0 (1 if malformed) | `Collection(CollectionEvent)`, named by the VIDs it carries |
| S6F1 trace data | S6F2 ACKC6 0 (1 if malformed) | `Trace(TraceData)` — `trid`, `sample`, `time`, `values` |
| S6F5 multi-block inquire | S6F6 GRANT6 0 | — (the long message follows) |
| S2F17 date and time request | S2F18 with `GemConfig::clock` | — |
| S5F1 alarm | S5F2 ACKC5 0 (1 if malformed) | `Alarm(Alarm)` — `is_set()`, `category()`, `alid`, `text` |
| S10F1 terminal text | S10F2 ACKC10 0 | `Terminal(TerminalText)` |
| S1F13 | S1F14 COMMACK 0 | `Communicating` |
| S1F1 | S1F2 `<L [0]>` | — |
| S9Fx | — (S9 needs no reply) | `EquipmentError(S9Message)`; the request it names has already failed |
| anything else | `SxF0` abort (or nothing, with `Unhandled::Forward`) | `Unhandled(Incoming)` |

Replies are only sent when the equipment set the W-bit. Also: `Communicating` /
`NotCommunicating`, `Initialized`, `Malformed { message, error }`, and
`Transport(TransportEvent)` for connection or line events. `GemEvents::recv` returns `None` once the
host is closed.

**Event report decoding.** S6F11 carries values only. The host remembers the reports it
defined (initialization and `define_reports`), so `CollectionEvent::value(&vid)` finds a value
by VID and `values()` lists them all. A report the host did not define, or one whose value
count does not match its definition, keeps its values with `vids: None`.

## Requests

Each is one `async` call that sends the primary, waits for the reply and parses it:

| Stream | Calls |
| ------ | ----- |
| 1 | `are_you_there`, `establish_communications`, `request_online`, `request_offline`, `status_values`, `status_variable_names`, `data_variable_names`, `event_names`, `control_state` |
| 2 | `equipment_constants`, `set_equipment_constants`, `equipment_constant_names`, `date_time`, `set_date_time`, `define_reports`, `delete_all_reports`, `link_events`, `enable_events`, `host_command`, `enhanced_host_command` (S2F49), `remote_command` (S2F21), `start_trace` / `stop_trace` (S2F23), `loopback` (S2F25), `multi_block_inquire` (S2F39), `reset_spooling` (S2F43), `define_variable_limits` (S2F45), `variable_limits` (S2F47) |
| 5 | `enable_alarms`, `enable_all_alarms`, `list_alarms`, `enabled_alarms` (S5F7) |
| 6 | `request_event_report`, `request_annotated_event_report` (S6F17), `request_report` (S6F19), `request_annotated_report` (S6F21), `request_spooled_data` (S6F23) |
| 7 | `process_program_inquire`, `send_process_program`, `request_process_program`, `delete_process_programs`, `process_program_list` |
| 10 | `terminal_display`, `terminal_display_lines` (S10F5) |
| any | `send` (raw), `reply` / `abort` (for forwarded primaries), `hsms()` / `secs1()` |

A trace reports status variables on a timer, without an event:

```rust,no_run
# async fn run(host: secs_gem::GemHost, mut events: secs_gem::GemEvents) -> Result<(), secs_gem::Error> {
use std::time::Duration;
use secs_gem::messages::s2::TraceRequest;

let trace = TraceRequest {
    trid: 1u32.into(),
    period: Duration::from_secs(1),      // DSPER "000001"
    total_samples: 600,                  // ten minutes
    group_size: 10,                      // one S6F1 every ten samples
    svids: vec![1001u32.into(), 1002u32.into()],
};
let tiaack = host.start_trace(&trace).await?;
assert!(tiaack.is_ok(), "{tiaack}");
while let Some(event) = events.recv().await {
    if let secs_gem::GemEvent::Trace(data) = event {
        // Ten samples of two SVs: twenty values, sample after sample.
        for (i, sample) in data.values.chunks(trace.svids.len()).enumerate() {
            println!("sample {}: {sample:?}", data.sample as usize - data.values.len() / 2 + i + 1);
        }
    }
}
# Ok(())
# }
```

Acknowledge codes come back as `Ack { kind, code }`: `is_ok()` (code 0), `is_accepted()` (also
ONLACK 2, HCACK 4, ACKC7 6), and `Display` with E5's meaning, e.g.
`DRACK 4 (denied: at least one VID does not exist)`.

```rust,no_run
# async fn run(host: secs_gem::GemHost) -> Result<(), secs_gem::Error> {
use secs2::Item;
let reply = host.host_command("PP-SELECT", &[(Item::ascii("PPID"), Item::ascii("ETCH-A"))]).await?;
if !reply.hcack.is_accepted() {
    for (name, cpack) in &reply.parameters {
        eprintln!("{name}: {cpack}");
    }
}
# Ok(())
# }
```

## IDs and their formats

`Id` is a number or a text, without a width: `U2 7` and `U4 7` from the equipment are both
`Id::Num(7)`, so lookups work whatever width a tool uses. The width the host **sends** is set
per kind, from the equipment's GEM manual:

```rust
use secs_gem::{GemConfig, IdFormat, IdFormats};
let mut config = GemConfig::default();
config.ids = IdFormats { ceid: IdFormat::U2, vid: IdFormat::U4, rptid: IdFormat::U4, ..IdFormats::default() };
```

A wrong format is the most common reason for DRACK/LRACK 2 ("invalid format"). An ID that
does not fit its format (300 as `U1`, text as `U4`) is an `Error::IdFormat` before anything is
sent.

## Configuration

| Field | Default | |
| ----- | ------- | - |
| `ids` | all `U4` | ID formats, per kind |
| `dataid` | 1 | DATAID of S2F33/S2F35 |
| `reports`, `links` | none | defined and linked at initialization |
| `predefined_reports` | none | reports built into the equipment (RPTIDs unique): known without S2F33 |
| `predefined_event_reports` | none | (CEID, report) built into the equipment per event: the same RPTID may differ between events |
| `init` | report steps on, others off | `request_online`, `set_time`, `define_reports`, `enable_alarms` |
| `establish` | `S1f13` | or `S1f1`, for equipment without S1F13: communicating once S1F2 arrives |
| `establish_retry` | 10 s | pause between refused or unanswered attempts |
| `unhandled` | `Abort` | or `Forward`: the application answers |
| `control_state_svid` | none | read at initialization and by `control_state(None)` |
| `clock` | UTC, 16 characters | the TIME sent with S2F31 and S2F18 |
| `multi_block_inquire` | off | S2F39 before S2F15/33/35/45/49 longer than 244 bytes |

The transport (address, device id, timers) is `hsms::Config` or `secs1::Config`.

**Reports built into the equipment.** Some tools have fixed reports that the host never
defines, documented in their GEM manual. Listed in `predefined_reports`, their S6F11 are
decoded by VID like the host's own; `delete_all_reports` (and initialization) leaves them.
Tools that number their fixed reports per event, so RPTID 1 of one event is not RPTID 1 of
another, go in `predefined_event_reports`:

```rust
use secs_gem::{GemConfig, ReportDefinition};

let config = GemConfig {
    predefined_reports: vec![ReportDefinition::new(1u32, [1001u32, 1002])],
    predefined_event_reports: vec![
        (500u32.into(), ReportDefinition::new(1u32, [3001u32])),   // RPTID 1 of CEID 500
        (501u32.into(), ReportDefinition::new(1u32, [3002u32])),   // RPTID 1 of CEID 501
    ],
    init: secs_gem::InitSteps { define_reports: false, ..Default::default() },
    ..GemConfig::default()
};
```

## Typed messages without the host

`secs_gem::messages::{s1, s2, s5, s6, s7, s9, s10}` hold the builders and parsers the host uses, for
applications driving `hsms` directly:

```rust
use secs_gem::messages::{s2, s6};
use secs_gem::{IdFormats, ReportDefinition};

let define = s2::s2f33(&1u32.into(), &[ReportDefinition::new(100u32, [1001u32])], &IdFormats::default()).unwrap();
assert_eq!(define.to_string(), "S2F33 W <L [2] <U4 1> <L [1] <L [2] <U4 100> <L [1] <U4 1001>>>>> .");

let s6f11 = secs2::Message::from_sml("S6F11 W <L [3] <U4 1> <U4 2001> <L [0]>>").unwrap();
assert_eq!(s6::parse_s6f11(&s6f11).unwrap().ceid, 2001u32.into());
```

Parsers are lenient where equipment legitimately differ (ID width, `B` or `U1` codes, `A` or
`J` text) and strict about structure.

## Errors

| Error | When |
| ----- | ---- |
| `Hsms(e)` | HSMS transport: not selected, T3, connection lost, Reject, **`Refused(S9Error)`** (the equipment answered with S9F1/3/5/7/11), closed |
| `Secs1(e)` | SECS-I transport: not connected, `SendFailed` (retry limit), T3, T4, line lost, `Refused(S9Error)`, closed |
| `OtherTransport` | `reply`/`abort` given a message received by a host on another transport |
| `Aborted { stream }` | the equipment answered `SxF0` |
| `UnexpectedReply { expected, got }` | another message came back |
| `Format { message, detail }` | the reply's structure is not E5's |
| `IdFormat { id, format }` | an ID does not fit its configured format |
| `NotConfigured(what)` | e.g. `control_state(None)` without `control_state_svid` |
| `NotGranted(grant)` | with `multi_block_inquire`: the equipment did not grant a long stream 2 message (S2F40), which was not sent |

## Trying it

```bash
cargo run -p secs-gem --example gem_host -- 192.168.0.10:5000 \
    --report 100:1001,1002 --link 2001:100 --online --alarms --control 1002
```

prints the initialization steps with their acknowledge codes, then every event report (values
by VID), alarm and terminal message. Add `--secs1` to speak SECS-I to a terminal server at
that address instead.

## How it is tested

| Suite | What it proves |
| ----- | -------------- |
| unit tests | every builder's exact SML and every parser's accepted variants and refusals, ACK meanings, IDs in every format, report decoding, the TIME calendar (every day for 1,000 years) |
| `tests/initialization.rs` | the sequence step by step, byte-exact, against a scripted equipment: S1F13 retries (refused, aborted), equipment-initiated S1F13, the full order, refused and aborted steps, re-run after reconnect, disconnect mid-sequence, ID formats per kind, an ID that does not fit, the alarm fallback |
| `tests/equipment_messages.rs` | S6F11 acknowledged and named (narrower ID widths too), 50 reports acknowledged while the application reads nothing, no reply without W-bit, malformed reports/alarms, alarms, terminal text, S1F1, Abort vs Forward, S9 failing the named request at once, transport events, the stream ending, drop closes |
| `tests/requests.rs` | every request: the exact message sent and the reply parsed; abort, wrong shape, T3, ID misfit, after close |
| `tests/properties.rs` | every parser on arbitrary bodies never panics; IDs round-trip and misfit exactly per format; builders accept exactly the IDs that fit; decoding keeps every value |
| `tests/more_messages.rs` | built-in reports (unique and per event) decoded without S2F33 and kept by delete-all, S1F1 instead of S1F13; traces (S2F23, S6F1 acknowledged and passed on), annotated reports (S6F13, S6F17), individual reports, enabled alarms, multi-line terminal text, spooling (S2F43, S6F23), S2F21, S2F49 with nested values, variable limits, loopback, S6F5 granted, S2F17 answered with the host clock, S2F39 before long messages only when configured and nothing sent when not granted |
| `tests/secs1.rs` | the host over SECS-I, against a `secs1` line in the equipment role: initialization, a three-block S6F11 decoded and acknowledged, alarms, requests, unhandled primaries aborted, line loss, `start` with a `secs1::Config` over TCP/IP |
| `tests/interop.rs` | against an independent open-source GEM equipment (Python): full initialization accepted, a collection event decoded with the VIDs defined, an alarm, a host command (HCACK 4 and 1), S6F15, S2F29, an unsupported request refused with S9F5 at once |

Fifteen bugs injected into the GEM layer and the S9 matcher were each caught. The interop test
runs when `SECS_INTEROP_PYTHON` points at a Python with
`tests/interop/requirements.txt` installed.
