# secs1

SECS-I (SEMI E4) for a SECS/GEM **host**: one RS-232 line to one piece of equipment,
carrying [`secs2`](../secs2) messages. Async, on tokio. The line is reached through a TCP/IP
terminal server (the usual way on a modern host), a local serial port (feature `serial`), or
any byte stream you open yourself.

- [Opening the line](#opening-the-line)
- [Sending and receiving](#sending-and-receiving)
- [Events](#events)
- [Configuration](#configuration)
- [What the line does for you](#what-the-line-does-for-you)
- [Errors](#errors)
- [Trying it against equipment](#trying-it-against-equipment)
- [How it is tested](#how-it-is-tested)

The wire format and the protocol are in [`docs/reference/secs1.md`](../../docs/reference/secs1.md) (implementation: [`docs/internals/secs1.md`](../../docs/internals/secs1.md)); the API
reference is `cargo doc -p secs1 --open`. The API is the `hsms` crate's: code written for one
moves to the other by changing the handle type and the configuration.

## Opening the line

```rust,no_run
use secs1::{Config, Link, Secs1};

# async fn run() -> Result<(), secs1::Error> {
// The tool's RS-232 port sits behind a terminal server on 192.168.0.20:4001; device id 0.
let link = Link::TcpClient { remote: "192.168.0.20:4001".parse().unwrap() };
let (secs1, events) = Secs1::start(Config::host(link, 0)).await?;
secs1.wait_connected().await?;
# Ok(())
# }
```

`start` returns at once; connecting and **reconnecting** (every `reconnect`, 10 s by
default) happen in the background for as long as the handle lives. The handle is cheap to
clone; the line ends with `secs1.close().await` or when the last clone is dropped.

| Link | When |
| ---- | ---- |
| `Link::TcpClient { remote }` | a terminal server (Moxa NPort, Lantronix, …) in TCP server mode: the host connects |
| `Link::TcpServer { local }` | the terminal server connects to the host; `secs1.local_addr()` gives the bound address |
| `Link::Serial { port, baud }` | a local port, `COM1` or `/dev/ttyUSB0`, 8N1 (needs `features = ["serial"]`) |

Any other stream (a serial port from another library, an SSH tunnel, a test pipe) goes
through `Secs1::attach(stream, config)`. There is no reopening then: when the stream ends,
the handle closes.

SECS-I has no session to set up: the state is `Connected` as soon as the bytes can flow.
Whether the equipment is really there shows only when it answers (S1F1, S1F13).

## Sending and receiving

```rust,no_run
use secs1::{Event, Secs1};
use secs2::{Item, Message};

# async fn run(secs1: Secs1, mut events: secs1::Events) -> Result<(), Box<dyn std::error::Error>> {
// A primary with the W-bit waits up to T3 for its reply.
let s1f4 = secs1.send(Message::from_sml("S1F3 W <L [2] <U4 1001> <U4 1002>>")?).await?;
println!("{:#}", s1f4.unwrap());

// Without the W-bit, `send` returns once the last block is acknowledged.
secs1.send(Message::new(10, 3, false, Some(Item::ascii("hello")))?).await?;

// Primaries from the equipment arrive as events; reply, or abort with SxF0.
while let Some(event) = events.recv().await {
    if let Event::Primary(incoming) = event {
        match (incoming.message.stream(), incoming.message.function()) {
            (5, 1) => secs1.reply(&incoming, Some(Item::binary_byte(0))).await?,   // S5F2 ACKC5
            (6, 11) => secs1.reply(&incoming, Some(Item::binary_byte(0))).await?,  // S6F12 ACKC6
            _ if incoming.message.w_bit() => secs1.abort(&incoming).await?,
            _ => {}
        }
    }
}
# Ok(())
# }
```

- Messages of any length are split into blocks of 244 bytes and put back together on
  receipt; the application only sees whole messages.
- Any number of `send`s may be in flight at once, from any number of tasks. They go out one
  message at a time; each reply is matched to its primary by system bytes.
- `send`, `reply` and `abort` return once the other end has acknowledged the last block,
  and fail with `Error::SendFailed` when it does not within the retry limit.
- A reply may be an abort (`SxF0`): check `reply.is_abort()`.

## Events

`Events` must be read: it is an unbounded queue, and a primary with the W-bit needs a reply
within the equipment's T3. It ends (`recv` returns `None`) once the line is closed.

| Event | Meaning |
| ----- | ------- |
| `Connected { peer }` | the line is open |
| `Disconnected { reason }` | the line closed: cannot open, peer closed, I/O error, shutdown |
| `Primary(incoming)` | a primary from the equipment |
| `UnexpectedReply(incoming)` | a reply nobody waits for (late, or never asked) |
| `BadBody { header, error }` | a message whose body is not valid SECS-II |
| `Discarded { header, reason }` | a block or message thrown away: routing error (device id, R-bit), unexpected block, T4, too long |

`secs1.state()` and `secs1.state_changes()` give `NotConnected`, `Connected` or `Closed`.

## Configuration

```rust
use std::time::Duration;
use secs1::{Config, Link};

let link = Link::TcpClient { remote: "192.168.0.20:4001".parse().unwrap() };
let mut config = Config::host(link, 0);
config.timeouts.t1 = Duration::from_millis(500);   // gap allowed between characters of a block
config.timeouts.t2 = Duration::from_secs(10);      // EOT after ENQ, length after EOT, ACK after a block
config.timeouts.t3 = Duration::from_secs(45);      // first block of a reply
config.timeouts.t4 = Duration::from_secs(45);      // gap allowed between blocks of a message
config.retry_limit = 3;                            // RTY, 0-31
config.duplicate_detection = true;                 // off for 1980-era equipment
config.source_id = 0;                              // upper half of the system bytes
config.reconnect = Duration::from_secs(10);        // pause before reopening the line
assert!(config.validate().is_ok());
```

The defaults are the typical values of E4 Table 4. `validate` (also run by `start`) refuses a
device id above 32767, timers of zero or beyond E4's ranges (T1 ≤ 10 s, T2 ≤ 25 s, T3 and
T4 ≤ 120 s) and a retry limit above 31. Baud rate and device id must match the equipment's
settings; the baud rate is set on the terminal server when there is one.

`Config::equipment(link, device_id)` makes the other end, the master: it sends with R-bit 1
and wins contention. It exists for simulators and tests.

## What the line does for you

| Situation | Behaviour |
| --------- | --------- |
| ENQ while idle | EOT, then receive the block |
| ENQ answered with ENQ (contention) | the host gives way: EOT, receive, then send its block |
| No EOT, or no ACK, within T2 | retry from ENQ; after RTY retries the send fails |
| Any character but ACK after a block | treated as NAK |
| No length byte within T2, a gap above T1 inside a block | NAK |
| Illegal length (not 10–254) or wrong checksum | NAK once the sender stops (T1 of silence) |
| A block from another device id, or with the host's own R-bit | `Event::Discarded` (routing error) |
| A block equal to the previous one | dropped as a duplicate |
| A block that is neither the next one of an open message nor a first block | `Event::Discarded` |
| No next block within T4 | the message is discarded; a reply fails with `Error::ReplyDiscarded` |
| No first reply block within T3 | `Error::ReplyTimeout`; the line stays open |
| S9F1/3/5/7/11 whose header names an open transaction | that `send` fails at once with `Error::Refused` |
| TCP connection or port fails | every waiting call fails with `Error::ConnectionLost`; reopened after `reconnect` |

## Errors

`InvalidConfig`, `Bind` (TCP server address in use), `NotConnected`, `SendFailed` (retry
limit), `ReplyTimeout` (T3), `ReplyDiscarded` (T4 or too long), `ConnectionLost`,
`Refused(S9Error)`, `Closed`, `NoReplyExpected` (`reply` to a primary without the W-bit),
`MessageTooLong` (above 244 × 32,767 bytes), `Encode`, `Decode` (reply body).

## Trying it against equipment

```bash
cargo run -p secs1 --example secs1_probe -- 192.168.0.20:4001 0                     # terminal server
cargo run -p secs1 --features serial --example secs1_probe -- COM1 0 --baud 9600    # local port
RUST_LOG=secs1=trace cargo run -p secs1 --example secs1_probe -- 192.168.0.20:4001 0   # every block
```

`secs1_probe` sends S1F13, S1F1, S1F11, S1F21, S1F23 and S1F3, prints each reply as SML, then
prints what the equipment sends until Ctrl-C.

Nothing at all coming back (`SendFailed` after the T2 retries) usually means wrong baud rate,
wrong wiring (TX/RX not crossed), or a terminal server in the wrong mode. Blocks NAKed or
discarded as routing errors usually mean the wrong device id.

## How it is tested

| Suite | What it proves |
| ----- | -------------- |
| unit tests | header bytes per E4 Figure 3, checksum, length limits, blocking and reassembly of random bodies, config ranges |
| `tests/block_transfer.rs` | E4 Figure 2 against a character-level fake equipment: ENQ/EOT/ACK, NAK and non-ACK retried, retry limit (timed), contention as slave and as master, ACK followed by ENQ, noise between ENQ and EOT cleared, bad checksum NAKed after the sender stops (timed), illegal lengths, T1 and T2 on receive (timed), the header of every block of a message |
| `tests/messages.rs` | E4 Figure 4: reply matching, multi-block replies and primaries, interleaved messages, system bytes, duplicates (on and off), routing errors, blocks out of sequence, T3, the first reply block stopping T3, T4 in a primary and in a reply, aborts, S9 refusals, reply/abort bytes, length limits, bad bodies, end of stream, close |
| `tests/end_to_end.rs` | a host and an equipment line sending 20 transactions each at once, multi-block included, over a pipe and over TCP/IP; TCP reconnect; one TCP connection at a time |
| `tests/interop.rs` | against an independent open-source GEM equipment speaking SECS-I over TCP/IP (Python): S1F13 both ways, S1F1, S1F11, S1F3, a multi-block S2F15, S2F29 |

The suite was also checked by injecting bugs into the line (the host not giving way in
contention, the retry count, any character taken for ACK, the checksum, duplicate detection,
the R-bit check, T4, the first reply block stopping T3, NAK before the sender stops,
clearing the buffer before EOT, the transaction id, the E-bit, the block number check); each
was caught.

The interop test needs the Python simulator's library; it is skipped unless
`SECS_INTEROP_PYTHON` points at a Python that has it:

```bash
python -m venv .venv && .venv/bin/pip install -r crates/secs1/tests/interop/requirements.txt
SECS_INTEROP_PYTHON=.venv/bin/python cargo test -p secs1 --test interop -- --nocapture
```

The simulator does not handle contention correctly as the master (it takes any character
after its ENQ for EOT), so the interop test answers the simulator's opening S1F13 before
sending its own.
