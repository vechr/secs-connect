# secs-testkit

A simulated GEM equipment on HSMS-SS, for testing a SECS/GEM **host** without a machine:
a working GEM model, scripts per message, and the faults real tools produce.

- [Starting a simulated tool](#starting-a-simulated-tool)
- [Testing a host against it](#testing-a-host-against-it)
- [Scripts and faults](#scripts-and-faults)
- [What the model answers](#what-the-model-answers)
- [The equipment's own messages](#the-equipments-own-messages)
- [HSMS](#hsms)
- [Running it by hand](#running-it-by-hand)
- [How it is tested](#how-it-is-tested)

Use it as a dev-dependency:

```toml
[dev-dependencies]
secs-testkit = "0.1"
```

## Starting a simulated tool

```rust
use secs2::Item;
use secs_testkit::Equipment;

# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), secs_testkit::Error> {
let equipment = Equipment::builder()
    .identity("REFLOW-7", "2.1")                                   // MDLN, SOFTREV
    .status_variable(1001u32, "Temp", "C", Item::f4(245.0))        // S1F3, S1F11
    .data_variable(3001u32, "LotId", "", Item::ascii("LOT-1"))     // reports only, S1F21
    .equipment_constant(4001u32, "MaxTemp", "C", Item::u2(260), Item::u2(0), Item::u2(300))
    .control_state_svid(1099u32)                                   // E30 ControlState as an SV
    .collection_event(5001u32, "LotStarted", [3001u32, 1001])      // S1F23
    .alarm(7001u32, 4, "Overheat")
    .alarm_events(7001u32, 5002u32, 5003u32)                       // CEIDs on set / clear
    .collection_event(5002u32, "OverheatSet", [1001u32])
    .collection_event(5003u32, "OverheatCleared", [1001u32])
    .remote_command("START", 0)                                    // S2F41 → HCACK 0
    .process_program("PROFILE-A", Item::ascii("zone1=180"))
    .listen("127.0.0.1:0".parse().unwrap())                        // passive; port 0 picks one
    .await?;
let address = equipment.addr();                                    // point the host here
# Ok(())
# }
```

`connect(addr)` instead of `listen(addr)` makes the equipment the active side, for a host
that listens. The handle is cheap to clone; the equipment stops (Separate.req, then close)
on `close().await` or when the last clone is dropped.

Other settings: `device_id`, `timeouts` (T3, T5, T6, T7, T8), `id_format` (the format the
equipment sends its IDs in, default `U4`), `control_state` (initial, default on-line/remote),
`strict_communication`, `initiate_communication`, `prompt` (how long `expect` waits).

## Testing a host against it

```rust
use std::time::Duration;
use secs_gem::{EventLink, GemConfig, GemEvent, GemHost, Id, ReportDefinition};
use secs2::Item;
use secs_testkit::{Delivery, Equipment};

# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
let equipment = Equipment::builder()
    .status_variable(1001u32, "Temp", "C", Item::f4(245.0))
    .data_variable(3001u32, "LotId", "", Item::ascii("LOT-1"))
    .collection_event(5001u32, "LotStarted", [3001u32, 1001])
    .listen("127.0.0.1:0".parse()?)
    .await?;

// The host under test.
let config = GemConfig {
    reports: vec![ReportDefinition::new(100u32, [3001u32, 1001])],
    links: vec![EventLink::new(5001u32, [100u32])],
    ..GemConfig::default()
};
let transport = hsms::Config::active(equipment.addr(), 0);
let (host, mut events) = GemHost::start(transport, config).await?;
while !matches!(events.recv().await, Some(GemEvent::Initialized(_))) {}

// What the host did, as the tool saw it.
assert_eq!(equipment.state().reports[&secs_testkit::Id::from(100u32)].len(), 2);
assert_eq!(equipment.history().first().map(|m| m.name()), Some("S1F13".into()));

// Make something happen at the tool, and check the host's reaction.
equipment.set_value(3001u32, Item::ascii("LOT-42"))?;
assert_eq!(equipment.trigger(5001u32).await?, Delivery::Acknowledged(0));
let Some(GemEvent::Collection(event)) = events.recv().await else { panic!() };
assert_eq!(event.value(&Id::from(3001u32)), Some(&Item::ascii("LOT-42")));
# host.close().await;
# Ok(())
# }
```

Reading what the host sent:

| Method | |
| ------ | - |
| `recv().await`, `try_recv()` | the next host primary, in order |
| `expect("S2F33").await` | the next one, asserting its name (panics after the prompt time) |
| `expect_quiet(duration).await` | asserts the host sends nothing |
| `history()` | every host primary so far |
| `state()` | the GEM state the host built: reports, links, enabled events and alarms, active alarms, process programs, clock, terminal text, remote commands, control state, communicating |
| `wait_selected()`, `wait_communicating()`, `is_selected()` | the session |

## Scripts and faults

Any host primary `SxFy` can be answered by script instead of by the model:

```rust
use std::time::Duration;
use hsms::{RejectReason, S9Error};
use secs_testkit::{Equipment, Response};

# async fn run() -> Result<(), secs_testkit::Error> {
let equipment = Equipment::builder()
    // Every S2F41 "STOP" is refused with HCACK 2; anything else goes to the model.
    .on(2, 41, |m| match m.body().and_then(|b| b.get(0)).and_then(|r| r.as_str()) {
        Some("STOP") => Response::sml("<L [2] <B 2> <L [0]>>"),
        _ => Response::Default,
    })
    .listen("127.0.0.1:0".parse().unwrap())
    .await?;

// One-off responses, used in order, ahead of handlers:
equipment.once(1, 13, Response::sml("<L [2] <B 1> <L [0]>>"));   // COMMACK 1 the first time
equipment.once(2, 33, Response::Ignore);                        // no reply: host T3
equipment.once(2, 35, Response::Default.after(Duration::from_secs(2)));   // a slow tool
equipment.once(2, 37, Response::Abort);                         // S2F0
equipment.once(5, 3, Response::Refuse(S9Error::UnrecognizedFunction)); // S9F5
equipment.once(1, 3, Response::Reject(RejectReason::EntityNotSelected)); // HSMS Reject.req
equipment.once(1, 11, Response::RawBody(vec![0x01, 0x02]));    // a malformed reply
equipment.once(6, 15, Response::Disconnect);                    // the tool crashes
# Ok(())
# }
```

| Fault | How |
| ----- | --- |
| No reply (host T3) | `Response::Ignore` |
| Late reply | `response.after(duration)`; the model's effect happens at once, the reply later |
| `SxF0` | `Response::Abort` |
| S9F1/3/5/7/11 carrying the message's header | `Response::Refuse(S9Error::…)` |
| HSMS Reject.req | `Response::Reject(reason)` |
| Malformed reply body | `Response::RawBody(bytes)` |
| Connection dropped / separated | `Response::Disconnect` / `Response::Separate`, or `disconnect()` / `separate()` at any time |
| Arbitrary bytes on the wire | `send_raw(bytes)` |
| Select refused | `.select_status(SelectStatus::NotReady)` |
| Linktest unanswered | `.answer_linktest(false)` |
| Off-line, on-line/local | `set_control_state(…)` |
| E30 strict communication | `.strict_communication(true)`: `SxF0` until S1F13 |

## What the model answers

| Host sends | The simulated tool |
| ---------- | ------------------ |
| S1F1 | S1F2 MDLN, SOFTREV |
| S1F3, S1F11 | status variable values / names; an empty list means all; an unknown SVID gets a zero-length item |
| S1F13 | S1F14 COMMACK 0, and communicating |
| S1F15, S1F17 | OFLACK 0 (host off-line); ONLACK 0, 1 (equipment off-line) or 2 (already on-line) |
| S1F21, S1F23 | data variable names; event names and their variables |
| S2F13, S2F15, S2F29 | constant values; set them (EAC 1 unknown, 3 out of range; all or nothing); names, ranges, defaults |
| S2F17, S2F31 | the time (the one S2F31 set, else UTC now); TIACK 0 for 12 or 16 digits, else 1 |
| S2F33 | define reports; DRACK 3 for an RPTID already defined, 4 for an unknown VID; all or nothing; an empty report deletes it and its links; an empty list deletes everything |
| S2F35 | link events; LRACK 3 already linked, 4 unknown CEID, 5 unknown RPTID; an empty RPTID list unlinks |
| S2F37 | enable or disable events (empty list: all); ERACK 1 for an unknown CEID |
| S2F21, S2F41, S2F49 | CMDA / HCACK from `remote_command`, 1 for an unknown command, 2 unless on-line/remote; recorded with their parameters in `state().commands` |
| S2F23 | start a trace: S6F1 every REPGSZ samples, taken every DSPER, until TOTSMP (see below); TOTSMP 0 stops it. TIAACK 1 no SVIDs, 3 bad or zero DSPER, 4 unknown SVID, 5 REPGSZ 0 or above TOTSMP; in `state().traces` |
| S2F25 | S2F26 with the same bytes |
| S2F39 | GRANT 0 |
| S2F43 | set the streams to spool, in `state().spooling`; STRACK 1 for stream 1, 4 for a secondary function (RSPACK 1, nothing changed); an empty list turns spooling off |
| S2F45, S2F47 | define limits of a variable declared with `variable_limits`, in `state().limits` (LVACK 1 unknown VID, 2 no limit capability, 4 with LIMITACK 3 above LIMITMAX, 4 below LIMITMIN, 5 upper below lower; all or nothing; no deadband deletes a limit, no limits all of the variable's); its units, range and limits |
| S5F3, S5F5, S5F7 | enable/disable alarms (zero-length ALID: all; ACKC5 1 unknown); list alarms (with the set bit); enabled alarms |
| S6F15, S6F19 | an event's report with current values; a report's values |
| S6F17, S6F21 | the same, annotated: every value with its VID |
| S6F23 | RSDC 0: RSDA 0, then the spooled messages in order; RSDC 1: RSDA 0, spool purged; RSDA 2 when nothing is spooled |
| S7F1, S7F3, S7F5, S7F17, S7F19 | grant; store; send (empty list if unknown); delete (ACKC7 4 if a PPID is unknown; empty list: all); list |
| S10F3, S10F5 | ACKC10 0; the text is kept in `state().terminal` |
| any other function of streams 1, 2, 5, 6, 7, 10 | S9F5 |
| any other stream | S9F3 |
| a body the message does not allow | S9F7 |

Off-line, every primary but S1F13 and S1F17 gets `SxF0` and the tool sends nothing of its
own. IDs from the host are compared by value whatever their width (`U2 7` is `U4 7`), the way
the `secs-gem` host does, so both sides can be tested with mismatched formats. Lists of IDs are
read either as a list of items (`<L <U4 1> <U4 2>>`) or as one vector (`<U4 1 2>`).

Every message, with its request and reply structure and the codes, is listed in
[`docs/reference/testkit-messages.md`](../../docs/reference/testkit-messages.md). `tests/conformance.rs` checks each of them
against the structures of a SEMI E5 message definition file.

## The equipment's own messages

| Method | Sends | Returns |
| ------ | ----- | ------- |
| `trigger(ceid)` | S6F11 with the reports linked to the event, holding current values; DATAID counts up | `Delivery::Acknowledged(ACKC6)`, or `NotEnabled` / `Offline` / `NotCommunicating` without sending |
| `set_alarm(alid)`, `clear_alarm(alid)` | S5F1 (ALCD with bit 8 on set), then the alarm's set/clear event | the S5F1's delivery; the alarm state changes even when not sent |
| `trigger_annotated(ceid)` | S6F13: as `trigger`, every value with its VID | as `trigger` |
| (a running trace) | S6F1 `<L [4] TRID SMPLN STIME <L SV…>>` for each complete group, SMPLN the group's last sample, the values of every sample of the group in turn | — |
| `send_terminal(tid, text)` | S10F1 | `Acknowledged(ACKC10)` |
| `request_time()` | S2F17 | the host's TIME from S2F18 |

Messages of a stream the host asked to spool (S2F43) are kept in `state().spool` instead,
while the host is not connected or not communicating (`Delivery::Spooled`), and sent in
order on S6F23 RSDC 0 (RSDC 1 throws them away).
| `send(message)` | anything; waits up to T3 with the W-bit | the reply |
| `set_value(vid, item)` | — | changes what S1F3, S2F13 and reports return |

Errors: `NotSelected`, `ReplyTimeout` (T3), `ConnectionLost`, `Rejected`, `Aborted` (the
host sent `SxF0`), `Decode`, `UnexpectedReply`, `UnknownId`, `Closed`.

## HSMS

The equipment speaks HSMS-SS with its own implementation, built only on `hsms`'s frame types,
so it is an independent peer of the host under test (and can break the protocol on purpose).

| Situation | Behaviour |
| --------- | --------- |
| Passive: a host connects | waits T7 for Select.req, answers with the configured status |
| Passive: a second connection while one is served | closed at once |
| Active | Select.req, T6 for the answer; on any end, again after T5 |
| Select.req while selected | Select.rsp status 1 |
| Linktest.req | Linktest.rsp (unless disabled) |
| Separate.req | close |
| Data before select | Reject.req reason 4 |
| A response to nothing | Reject.req reason 3 |
| Deselect.req or an undefined SType | Reject.req reason 1 |
| A PType other than 0 | Reject.req reason 2 |
| Length below 10, T8 between bytes | close |
| A reply to the equipment's own primary | matched by system bytes, stream and function |
| `close()`, last handle dropped | Separate.req when selected, close, stop listening |

## Running it by hand

```bash
cargo run -p secs-testkit --example equipment                       # a reflow oven on 127.0.0.1:5000
cargo run -p secs-gem --example gem_host -- 127.0.0.1:5000 --report 100:3001,1001 --link 5001:100 --alarms --control 1099
cargo run -p hsms --example probe -- 127.0.0.1:5000
```

The example starts a lot (CEID 5001) every 5 s and toggles alarm 7001 every third lot, and
prints everything the host sends.

## How it is tested

| Suite | What it proves |
| ----- | -------------- |
| unit tests | IDs of every width, both shapes of ID lists, the calendar |
| `tests/model.rs` | every message of the table above, request and exact reply, including every acknowledge code, all-or-nothing updates, off-line and strict communication, IDs in other formats, invalid configurations |
| `tests/faults.rs` | every fault, as a plain HSMS host sees it: T3, late replies (also after T3), aborts, each S9 refusal, Reject, malformed bodies, dropped and separated connections and the host's reconnection, the equipment's own transactions failing on T3, abort, a wrong reply and connection loss |
| `tests/link.rs` | HSMS byte by byte against a raw TCP peer: select, linktest, every Reject reason with its byte 2, T7, T8, bad length, one connection at a time, Separate on close and on drop, active mode with T5 and T6 |
| `tests/gem_host.rs` | the `secs-gem` host end to end: full initialization, events named by VID, alarms with their events, terminal text, every host request, init faults (COMMACK 1, T3, DRACK 4, S5F3 aborted), the tool initiating communication, reconnection, mismatched ID formats |
| `tests/robustness.rs` | 3,000 random primaries with random bodies: every one is answered (reply, abort or S9), and the session survives |
| `tests/interop.rs` | an independent open-source GEM **host** (Python) decodes every reply against its own message definitions, and receives the tool's events, alarms and terminal text |

The interop test is skipped unless `SECS_INTEROP_PYTHON` points at a Python with
`tests/interop/requirements.txt` installed:

```bash
SECS_INTEROP_PYTHON=.venv/bin/python cargo test -p secs-testkit --test interop -- --nocapture
```
