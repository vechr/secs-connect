# hsms

HSMS-SS (SEMI E37 / E37.1) for a SECS/GEM **host**: one TCP/IP connection to one piece of
equipment, carrying [`secs2`](../secs2) messages. Async, on tokio.

- [Getting connected](#getting-connected)
- [Sending and receiving](#sending-and-receiving)
- [Events](#events)
- [Configuration](#configuration)
- [What the connection does for you](#what-the-connection-does-for-you)
- [Errors](#errors)
- [Trying it against equipment](#trying-it-against-equipment)
- [How it is tested](#how-it-is-tested)

The wire format and the state tables are in [`docs/reference/hsms.md`](../../docs/reference/hsms.md) (implementation: [`docs/internals/hsms.md`](../../docs/internals/hsms.md)); the API
reference is `cargo doc -p hsms --open`.

## Getting connected

```rust,no_run
use hsms::{Config, Hsms};

# async fn run() -> Result<(), hsms::Error> {
// The equipment listens on 5000; the host connects (active mode), device id 0.
let config = Config::active("192.168.0.10:5000".parse().unwrap(), 0);
let (hsms, events) = Hsms::start(config).await?;
hsms.wait_selected().await?;            // connected and Select procedure done
# Ok(())
# }
```

`start` returns at once; connecting, selecting and **reconnecting** (every T5 after a
failure) happen in the background for as long as the handle lives. The handle is cheap to
clone; the connection ends with `hsms.close().await` (Separate.req, then close) or when the
last clone is dropped.

Some equipment connects to the host instead: use `Config::passive("0.0.0.0:5000".parse()?, 0)`.
`hsms.local_addr()` gives the bound address (useful with port 0).

## Sending and receiving

```rust,no_run
use hsms::{Event, Hsms};
use secs2::{Item, Message};

# async fn run(hsms: Hsms, mut events: hsms::Events) -> Result<(), Box<dyn std::error::Error>> {
// A primary with the W-bit waits up to T3 for its reply.
let s1f4 = hsms.send(Message::from_sml("S1F3 W <L [2] <U4 1001> <U4 1002>>")?).await?;
println!("{:#}", s1f4.unwrap());

// Without the W-bit nothing is awaited.
hsms.send(Message::new(10, 3, false, Some(Item::ascii("hello")))?).await?;

// Primaries from the equipment arrive as events; reply, or abort with SxF0.
while let Some(event) = events.recv().await {
    if let Event::Primary(incoming) = event {
        match (incoming.message.stream(), incoming.message.function()) {
            (5, 1) => hsms.reply(&incoming, Some(Item::binary_byte(0))).await?,   // S5F2 ACKC5
            (6, 11) => hsms.reply(&incoming, Some(Item::binary_byte(0))).await?,  // S6F12 ACKC6
            _ if incoming.message.w_bit() => hsms.abort(&incoming).await?,
            _ => {}
        }
    }
}
# Ok(())
# }
```

- Any number of `send`s may be in flight at once, from any number of tasks; each reply is
  matched to its primary by system bytes.
- A reply may be an abort (`SxF0`): check `reply.is_abort()`.
- `reply` echoes the primary's session id and system bytes and clears the W-bit.
- Dropping a `send` future abandons its transaction cleanly; a late reply then shows up as
  `Event::UnexpectedReply`.

## Events

`Events` must be read: it is an unbounded queue, and a primary with the W-bit needs a reply
within the equipment's T3. It ends (`recv` returns `None`) once the connection is closed.

| Event | Meaning |
| ----- | ------- |
| `Connected { peer }` | TCP up, state NOT SELECTED |
| `Selected` | Select done, data may flow |
| `Disconnected { reason }` | connection ended; `reason` says why (connect failed, T6/T7, Separate, peer closed, T8/length, linktest timeout, I/O, shutdown) |
| `Primary(incoming)` | a primary from the equipment |
| `UnexpectedReply(incoming)` | a reply nobody waits for (late, or never asked) |
| `BadBody { header, error }` | a data message whose body is not valid SECS-II |
| `RejectReceived { header }` | a Reject.req for no open transaction of ours |

The state is also available directly: `hsms.state()` and `hsms.state_changes()`
(`NotConnected`, `NotSelected`, `Selected`, `Closed`).

## Configuration

```rust
use std::time::Duration;
use hsms::Config;

let mut config = Config::active("192.168.0.10:5000".parse().unwrap(), 0);
config.timeouts.t3 = Duration::from_secs(45);      // reply timeout
config.timeouts.t5 = Duration::from_secs(10);      // pause between connection attempts
config.timeouts.t6 = Duration::from_secs(5);       // Select.rsp / Linktest.rsp timeout
config.timeouts.t7 = Duration::from_secs(10);      // passive: time allowed to select
config.timeouts.t8 = Duration::from_secs(5);       // gap allowed between bytes of a message
config.timeouts.linktest = Some(Duration::from_secs(60));   // None: no periodic linktest
config.max_message_length = 32 * 1024 * 1024;     // longer messages end the connection
config.quirks.match_replies_by_order = false;     // see below
assert!(config.validate().is_ok());
```

The defaults are E37's. `validate` (also run by `start`) refuses a device id above 32767 and
timers of zero or beyond E37's ranges (T3 ≤ 120 s, T5/T6/T7 ≤ 240 s, T8 ≤ 120 s).

**Quirks** are tolerances for equipment that bends the standard. `match_replies_by_order`
matches a reply whose system bytes match nothing to the oldest open transaction of the same
stream and function + 1, for equipment that does not echo system bytes. Off by default.

Session ids with the high bit set (some SECS-I ↔ HSMS converters set the R-bit) are accepted;
`incoming.header.device_id()` masks it, and `reply` echoes the session id as received.

## What the connection does for you

| Situation | Behaviour |
| --------- | --------- |
| Active: connect fails or takes longer than T5 | retried every T5 |
| Active: no Select.rsp within T6, a non-zero SelectStatus, or another message first | close, retry after T5 |
| Passive: no Select.req within T7, or another message first | close, wait for the next connection |
| Passive: a second connection while one is in use | closed at once |
| Select.req while selected | Select.rsp status 1, session kept |
| Linktest.req | Linktest.rsp |
| Periodic linktest, or `linktest()`, unanswered within T6 | close |
| No reply within T3 | `Error::ReplyTimeout`, session kept |
| Reject.req for an open transaction | that `send` fails with `Error::Rejected` |
| S9F1/3/5/7/11 whose header names an open transaction | that `send` fails at once with `Error::Refused` |
| A control response for no open transaction | Reject.req reason 3 |
| PType other than 0 | Reject.req reason 2 |
| Deselect.req or an undefined SType | Reject.req reason 1 |
| Separate.req | close (active mode reconnects after T5) |
| Length below 10, above the maximum, or a gap longer than T8 | close |
| Connection lost | every waiting `send` fails at once with `Error::ConnectionLost` |

## Errors

`InvalidConfig`, `Bind` (passive address in use), `NotSelected`, `ReplyTimeout` (T3),
`LinktestTimeout` (T6), `ConnectionLost`, `Rejected(reason)`, `Closed`, `NoReplyExpected`
(`reply` to a primary without the W-bit), `Encode`, `Decode` (reply body).

## Trying it against equipment

```bash
cargo run -p hsms --example probe -- 192.168.0.10:5000 0
RUST_LOG=hsms=trace cargo run -p hsms --example probe -- 192.168.0.10:5000 0   # every frame
```

`probe` selects, sends S1F13, S1F1, S1F11, S1F21, S1F23 and S1F3, prints each reply as SML,
then prints what the equipment sends until Ctrl-C.

Equipment that does not implement a message usually answers with a stream 9 error message
(S9F3 unknown stream, S9F5 unknown function, …) carrying the header of the refused message,
instead of a reply. `hsms` matches that header to the open transaction and fails its `send`
at once with `Error::Refused(S9Error)`, rather than at T3; the S9 itself still arrives as a
`Primary`.

## How it is tested

| Suite | What it proves |
| ----- | -------------- |
| unit tests | header and frame bytes for every message type, every SType/SelectStatus/reason code, T8 between bytes but not before the first, length limits before allocation, config ranges |
| `tests/active.rs` | E37.1 Table 2 row by row against a byte-level fake equipment: Select.req bytes, T6, every non-zero SelectStatus, wrong message, wrong system bytes, bad length, T8, T5 between attempts (measured), separate, close, handle drop |
| `tests/passive.rs` | E37.1 Table 1 row by row: Select.rsp bytes, T7 (measured), data or linktest before select, a second connection refused, re-accept, bind failure |
| `tests/transactions.rs` | reply matching, T3 bounds (lower and upper), replies in any order, 1,000 concurrent transactions, colliding system bytes, abort, reject, bad body, connection loss, cancellation, reply/abort bytes, R-bit, the order quirk |
| `tests/control.rs` | linktest both ways, periodic linktest, T6, Select while selected, Reject reasons 1/2/3 with their byte 2, stray reject, length and T8 violations, many messages per segment, one message over many segments |
| `tests/robustness.rs` | random headers and frames round-trip, arbitrary bytes never panic the reader, every strict prefix is truncated, a selected peer sending garbage never brings the host down |
| `tests/interop.rs` | against an independent open-source GEM equipment (Python), both active and passive: Select, S1F13, S1F1, S1F11, S1F3, S2F29, linktest, an unimplemented message refused with S9F5 at once, Separate |

The suite also runs clean ten times in a row and under 64 parallel test threads, and was
checked by injecting bugs into the connection (select system bytes, select status, reply
matching, Linktest.rsp, W-bit, reject reason, T3, T8, the second passive connection,
Separate on close, failing waiters on disconnect); each was caught.

The interop test needs the Python simulator's library; it is skipped unless
`SECS_INTEROP_PYTHON` points at a Python that has it:

```bash
python -m venv .venv && .venv/bin/pip install -r crates/hsms/tests/interop/requirements.txt
SECS_INTEROP_PYTHON=.venv/bin/python cargo test -p hsms --test interop -- --nocapture
```
