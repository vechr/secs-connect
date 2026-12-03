# Internals: `secs-gem`

How the GEM host is built. For using it, see [Tutorial 4](../tutorial/04-gem-host.md); for its
behaviour, [GEM behaviour](../concepts/gem-behaviour.md).

## Modules

| File | Holds |
| ---- | ----- |
| `src/host.rs` | `GemHost`, `GemEvent`, `GemEvents`, `InitReport`; the dispatcher; initialization; every request method |
| `src/transport.rs` | `Transport`, `Link` (HSMS or SECS-I handle), `LinkEvents`, `Incoming`, `Origin`, `TransportEvent` |
| `src/messages/` | typed builders and parsers, one module per stream: `s1`, `s2`, `s5`, `s6`, `s7`, `s9`, `s10`; shared helpers in `mod.rs` |
| `src/reports.rs` | `ReportDefinition`, `EventLink`, `ReportRegistry`, `CollectionEvent`, `Report` |
| `src/config.rs` | `GemConfig`, `InitSteps`, `Establish`, `Unhandled`, `Clock` |
| `src/ack.rs` | `Ack`, `AckKind`, E5's meaning of every code |
| `src/id.rs` | `Id` (number or text), `IdFormat`, `IdFormats` |
| `src/state.rs`, `src/time.rs` | `CommState`, `ControlState`; TIME strings without a date library |
| `src/error.rs` | `Error` |

## Layering

```text
 GemHost methods  ──▶ messages::sN builders ──▶ Link::send ──▶ hsms::Hsms | secs1::Secs1
       ▲                                                              │
       └── messages::sN parsers ◀── reply ◀─────────────────────────────┘

 LinkEvents ──▶ dispatcher task ──▶ answers (Link::reply) + ReportRegistry ──▶ GemEvents
```

The typed messages know nothing of the transport; the transport knows nothing of GEM;
`GemHost` joins them.

## Typed messages

Each message has a **builder** returning a `secs2::Message` and, for replies and equipment
primaries, a **parser** returning Rust values:

```rust
use secs_gem::messages::s2;
use secs_gem::{IdFormats, ReportDefinition};
use secs2::Message;

let define = s2::s2f33(&1u32.into(), &[ReportDefinition::new(100u32, [1001u32])], &IdFormats::default())?;
assert_eq!(define.to_string(), "S2F33 W <L [2] <U4 1> <L [1] <L [2] <U4 100> <L [1] <U4 1001>>>>> .");

let drack = s2::parse_s2f34(&Message::from_sml("S2F34 <B 4>")?)?;
assert_eq!(drack.to_string(), "DRACK 4 (denied: at least one VID does not exist)");
# Ok::<(), Box<dyn std::error::Error>>(())
```

The helpers in `messages/mod.rs` set the policy for every parser:

- `expect(reply, s, f)`: the reply must be `SsFf`; `SsF0` becomes `Error::Aborted`, any other
  message `Error::UnexpectedReply`;
- `list_of(m, item, n, what)`: a list of exactly `n`, else `Error::Format` naming `what`;
- `id`: any single integer or text becomes an `Id`, so widths never matter on receipt;
- `ack`, `byte`: a code may be `B` or any small integer;
- `text`: `A`, `J` or `C2`, non-UTF-8 bytes converted lossily.

IDs are **sent** in the format of their kind (`IdFormats`), checked: an ID that does not fit
is `Error::IdFormat` before anything is sent.

## The transport layer

`Link` is an enum over `hsms::Hsms` and `secs1::Secs1` with `send`, `reply`, `abort`,
`close`, `is_ready`, `closed`. `LinkEvents` sorts each transport's events into four kinds:

| `LinkEvent` | HSMS | SECS-I | The dispatcher |
| ----------- | ---- | ------ | -------------- |
| `Primary` | `Event::Primary` | `Event::Primary` | handles it |
| `Ready` | `Event::Selected` | `Event::Connected` | starts initialization |
| `Down` | `Event::Disconnected` | `Event::Disconnected` | aborts initialization, NotCommunicating |
| `Other` | the rest | the rest | passes it on as `GemEvent::Transport` |

An `Incoming` keeps the message and its `Origin` (the HSMS or SECS-I header). To reply,
`Link::reply` rebuilds the transport's own `Incoming` from the header and a body-less copy of
the message (all a transport's `reply` reads), so answering never clones a large body. An
`Incoming` from the other transport is `Error::OtherTransport`.

## The dispatcher

One task per host (`dispatch`) reads `LinkEvents` in order. For a primary, `handle_primary`:

1. parses it (`parse_s6f11`, `parse_s5f1`, …);
2. **answers** it (S6F12 0, S5F2 0, …, or a non-zero code when malformed), only when the
   W-bit is set;
3. then emits the `GemEvent`.

The answer goes out before the event is queued, so the application's pace never delays it.
Other cases: S1F13 → COMMACK 0 and Communicating; S1F1 → `<L [0]>`; S2F17 → the clock; S6F5 →
GRANT6 0; stream 9 → `EquipmentError`; anything else → `SxF0` (with `Unhandled::Abort`) and
`Unhandled`.

On `Ready` the dispatcher aborts any running initialization and spawns a new one; on `Down`
it aborts it and sets NotCommunicating.

## Initialization

`run_initialization` is an async function spawned per connection. It holds only a
`Weak<Shared>` and upgrades it for each step, so a host dropped mid-sequence stops it.

1. Establish: `S1F13` (or `S1F1` with `Establish::S1f1`) until accepted, sleeping
   `establish_retry` between attempts; it stops early if the equipment's own S1F13 got
   there first.
2. The optional steps, through a small `step!` macro that runs one request, records an
   `InitStep { step, outcome }`, and returns from the sequence only if the connection is
   gone (`connection_gone`: not selected, connection lost, closed, for either transport).
   A refused step is recorded and the sequence continues; enabling linked events is skipped
   when linking failed.
3. The control state, when configured.

The `InitReport` is emitted as `GemEvent::Initialized`.

## The report registry

`ReportRegistry` is three maps behind the host's mutex:

| Map | Key | Filled by |
| --- | --- | --------- |
| `per_event` | (CEID, RPTID) | `predefined_event_reports` |
| `reports` | RPTID | S2F33 accepted (`define_reports`, initialization); cleared by delete-all |
| `predefined` | RPTID | `predefined_reports` |

`decode(EventReport)` looks each report up in that order and names its values when the
VID count matches; otherwise `vids: None`. `Id` compares numbers by value, so `U2 7` from the
tool finds the definition sent as `U4 7`.

## Long stream 2 messages

`transact_long` wraps S2F15, S2F33, S2F35, S2F45 and S2F49: with `multi_block_inquire`, when
the encoded body exceeds one SECS-I block (244 bytes), it sends S2F39 with the configured
DATAID and the body length first and returns `Error::NotGranted` unless GRANT is 0.

## Lifetimes

`GemHost` is `Arc<Shared>`; the dispatcher and initialization hold `Weak`. Dropping the last
`GemHost` drops the transport handle, which stops the transport; the transport's event
stream ends, and so does the dispatcher, which then ends `GemEvents`.

## How it is tested

| Suite | Proves |
| ----- | ------ |
| unit tests | every builder's exact SML, every parser's accepted and refused shapes, ack meanings, IDs, the registry, TIME |
| `tests/initialization.rs` | every step and its order against a scripted equipment; retries; refusals; ID formats |
| `tests/equipment_messages.rs` | every message the host answers by itself, before the application sees it |
| `tests/requests.rs`, `tests/more_messages.rs` | every request: the message sent and the reply parsed; built-in reports; S1F1 establishment; multi-block inquire |
| `tests/secs1.rs` | the host over SECS-I |
| `tests/properties.rs` | every parser survives arbitrary bodies; IDs round-trip in every format; report decoding never loses a value |
| `tests/interop.rs` | an independent Python GEM equipment |
| `testkit/tests/gem_host.rs` | end to end against the simulated equipment |
