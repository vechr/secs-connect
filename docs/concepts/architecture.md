# Architecture

How the workspace is divided, how a message travels through it, and the decisions behind
the design. For the code of each crate, see [Internals](../README.md#internals).

## The layers

SECS/GEM is three standards stacked on each other, plus a transport alternative. The
workspace has one crate per layer, so an application takes only what it needs:

```text
 ┌──────────────────────────────────────────────────────────────┐
 │ your application                                             │
 ├──────────────────────────────────────────────────────────────┤
 │ gem       SEMI E30  GEM host: initialization, reports,       │   testkit
 │                     events, alarms, typed requests           │   simulated GEM
 ├────────────────────────────────┬─────────────────────────────┤   equipment, for
 │ hsms      SEMI E37/E37.1       │ secs1     SEMI E4           │   testing hosts
 │           TCP/IP, sessions     │           RS-232 blocks,    │   (its own HSMS
 │                                │           half duplex       │   implementation)
 ├────────────────────────────────┴─────────────────────────────┤
 │ secs2     SEMI E5   items, messages, SML; no I/O             │
 └──────────────────────────────────────────────────────────────┘
```

| Crate | Depends on | Does | Does not |
| ----- | ---------- | ---- | -------- |
| `secs2` | nothing | encode, decode, print, parse SECS-II | I/O, know what a message means |
| `hsms` | `secs2`, tokio | one HSMS-SS connection: connect/listen, select, linktest, transactions, timers, reconnection | GEM, split messages |
| `secs1` | `secs2`, tokio (tokio-serial with `serial`) | one SECS-I line: block transfer, message assembly, transactions, timers | GEM |
| `secs-gem` | `secs2`, `hsms`, `secs1`, tokio | the E30 host: communication state, initialization, answering the tool, decoding reports, typed requests | the equipment side |
| `secs-testkit` | `secs2`, `hsms` (frame types only), tokio | a simulated equipment with a GEM model, scripts and faults | certify equipment |

`hsms` and `secs1` have the same API (`start`, `send`, `reply`, `abort`, `close`, an
`Events` stream); `secs-gem` runs on either through a small transport layer.

## The path of a message

### What the tool sends: an event report

```text
 tool ──S6F11 W──▶ TCP ──▶ hsms reader task ──frame──▶ hsms driver
                                                        │ not a reply to us: a primary
                                                        ▼
                                         Event::Primary(incoming) on hsms::Events
                                                        │
                                                        ▼
                                         gem dispatcher task
                                           1. parse S6F11 (secs_gem::messages::s6)
                                           2. reply S6F12 <B 0>  ──▶ hsms writer ──▶ tool
                                           3. decode with the ReportRegistry (values → VIDs)
                                                        │
                                                        ▼
                                         GemEvent::Collection on GemEvents ──▶ your loop
```

The order in the dispatcher matters: the acknowledgement is sent **before** the event is
handed over, so an application that is slow to read never makes the tool's T3 expire.

### What the host asks: a request

```text
 your code: host.host_command("START", &params).await
   │
   ▼  secs_gem::messages::s2::s2f41()          builds the Message (typed → secs2::Item)
   ▼  GemHost::transact()                 send with the W-bit, expect a reply
   ▼  hsms::Hsms::send()                  new system bytes; register the transaction;
   │                                      queue the frame for the writer task; wait (T3)
   │       … tool replies S2F42 …
   │  hsms driver: reply matches the open transaction (system bytes + SxF(y+1)) → oneshot
   ▼  secs_gem::messages::s2::parse_s2f42()    Message → HostCommandReply { hcack, parameters }
   ▼
 Result<HostCommandReply, secs_gem::Error>
```

Every request is one such round trip. Requests from many tasks run concurrently: the
transaction table matches each reply to its caller.

## The async model

- **Everything runs on tokio.** Each connection or line is driven by background tasks the
  library spawns; the application holds **handles** (`Hsms`, `Secs1`, `GemHost`, `Equipment`)
  that are cheap to clone and talk to those tasks through channels.
- **Callers never touch the socket.** A `send` registers its transaction and waits on a
  oneshot that the driver completes with the reply, an error, or the connection's end.
  Dropping the future abandons the transaction cleanly.
- **Events are a stream.** `Events::recv()` / `GemEvents::recv()` deliver, in order,
  everything that is not a reply: primaries and state changes. The queues are unbounded;
  the application must keep reading.
- **Lifetimes follow the handles.** The background tasks hold only weak references to the
  application side: dropping the last handle stops them; `close().await` stops them and
  waits.
- **Reconnection is internal.** A dropped connection is reopened by the driver (after T5 for
  HSMS active mode, `reconnect` for SECS-I); `secs-gem` re-runs initialization each time.

## Errors

Each layer has its own error type and wraps the one below:

```text
secs2::Error          encode / decode / SML
  └─ hsms::Error      + timeouts, refusal (S9), rejection, connection state
  └─ secs1::Error     + send failed (retries), T3/T4, connection state
      └─ secs_gem::Error   Hsms(..) | Secs1(..) + aborted (SxF0), unexpected reply,
                      body format, ID format, not configured, not granted
```

A refusal by the tool (DRACK 4, HCACK 2, …) is **not** an error: it is the answer, returned
as an `Ack` value. Errors are for when there was no proper answer.

## Design decisions

**A dynamic item tree.** `secs2::Item` holds any body, the way it arrives. Equipment differs
in formats and dialects (an ID as `U2` here, `U4` there), so a strict static type per message
would refuse real traffic. Typing happens one level up, in `secs_gem::messages`, with parsers that
are lenient about widths and strict about structure.

**The host answers before the application sees.** S6F12, S5F2, S10F2, S6F14, S6F2 are sent by
the dispatcher, so the application's speed never causes a timeout on the tool. The cost: the
host acknowledges before you have stored the data; use [spooling](../how-to/collect-data.md#5-spooling)
and your own persistence for delivery guarantees.

**Initialization resets the tool.** Disable all events, delete all reports, then define the
configured ones, at every connection. The tool's state then never depends on history (a
previous host, a crash halfway), at the cost of two extra messages per connection, and of
forbidding two hosts on one tool.

**`secs-testkit` is an independent peer.** It does not use the `hsms` connection code, only its
frame types: the simulator is a second implementation of the protocol, so a bug in `hsms`
cannot hide itself in the tests, and the simulator can break the protocol on purpose.

**Same API for both transports.** `secs1` copies `hsms`'s handle, events and errors, so `secs-gem`
needs one thin adapter (`secs_gem::transport`) and applications switch transport by changing
the configuration.

**No `unsafe`, bounded input.** Every crate forbids `unsafe`. Decoding is iterative and
bounded by `DecodeLimits`; frames and SECS-I messages have a maximum length checked before
allocation.

## How the workspace is tested

| Level | What |
| ----- | ---- |
| unit tests | every header, frame and block layout, codes, config ranges, each parser |
| golden and reference vectors | E5's own examples, byte for byte |
| property tests | encode/decode and print/parse round trips over random trees; block splitting |
| robustness | arbitrary and mutated bytes never panic a decoder or a connection |
| protocol tests | each state table row of E37.1 and each branch of E4 against byte-level fake peers |
| end to end | the `secs-gem` host against `secs-testkit`; `secs1` host against `secs1` equipment over pipes and TCP |
| conformance | `secs-testkit` replies and `secs-gem` requests against a SEMI E5 definition file |
| interop | against an independent open-source Python SECS/GEM implementation (HSMS and SECS-I) |
| fuzzing | cargo-fuzz targets for the decoder and the SML parser |
| documentation | every Rust example in these pages and the READMEs runs as a doctest |

The suites were also checked by injecting bugs into the code: each injected bug was caught.
