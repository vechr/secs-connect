# Tutorial 3: talking HSMS with `hsms`

**Goal**: connect to a tool over HSMS-SS, send requests, receive what the tool sends, and
answer it, by hand. This is what `gem` automates in the next tutorial.
**You need**: [Tutorial 2](02-messages.md).
**Time**: 30 minutes.

[← Messages](02-messages.md) · [Next: A GEM host →](04-gem-host.md)

HSMS (SEMI E37) carries SECS-II messages over TCP/IP; HSMS-SS (E37.1) is its single-session
form, the one equipment uses. One TCP connection, a 10-byte header per message, and a few
**control messages**: *Select* opens the session, *Linktest* checks it is alive, *Separate*
closes it. The `hsms` crate runs all of that in the background; you send and receive
messages.

Every example below runs against a simulated tool that `testkit` starts inside the program,
so you can paste it into a `#[tokio::test]` or a `main` and run it. With a real tool, only the
address changes.

```toml
[dependencies]
hsms = { git = "https://github.com/zulfikar4568/secs-connect" }
secs2 = { git = "https://github.com/zulfikar4568/secs-connect" }
tokio = { version = "1", features = ["rt-multi-thread", "macros"] }

[dev-dependencies]
testkit = { git = "https://github.com/zulfikar4568/secs-connect" }
```

## Step 1: connect

The equipment usually listens; the host connects (**active** mode):

```rust
use hsms::{Config, Event, Hsms};
use secs2::Item;
use testkit::Equipment;

# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
// A simulated tool listening on a free local port.
let tool = Equipment::builder()
    .identity("REFLOW-SIM", "1.0")
    .status_variable(1001u32, "Temp", "C", Item::f4(245.5))
    .listen("127.0.0.1:0".parse()?)
    .await?;

// (1) Where the tool is, and its device ID (from the tool's GEM settings).
let config = Config::active(tool.addr(), 0);

// (2) Start. This returns at once: connecting, selecting and reconnecting run in the
//     background for as long as the handle lives.
let (hsms, mut events) = Hsms::start(config).await?;

// (3) Wait for the session: TCP connected, then Select.req answered with Select.rsp.
hsms.wait_selected().await?;
assert!(matches!(events.recv().await, Some(Event::Connected { .. })));
assert!(matches!(events.recv().await, Some(Event::Selected)));

hsms.close().await;
# Ok(())
# }
```

`start` never waits for the tool, and never fails because the tool is not there: an
unreachable tool is retried every T5 (10 s) and reported as `Event::Disconnected`. It fails
only on an invalid configuration, or when a passive (listening) address cannot be bound.

If the tool connects to the host instead, use `Config::passive("0.0.0.0:5000".parse()?, 0)`.

## Step 2: send a request, get the reply

`send` takes a `secs2::Message`. With the W-bit set it waits for the reply (up to T3, 45 s
by default) and returns it:

```rust
use hsms::{Config, Hsms};
use secs2::{Item, Message};
use testkit::Equipment;

# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
# let tool = Equipment::builder()
#     .identity("REFLOW-SIM", "1.0")
#     .status_variable(1001u32, "Temp", "C", Item::f4(245.5))
#     .listen("127.0.0.1:0".parse()?)
#     .await?;
# let (hsms, _events) = Hsms::start(Config::active(tool.addr(), 0)).await?;
# hsms.wait_selected().await?;
// S1F13: establish communications. GEM equipment answers little else before this.
let s1f14 = hsms.send(Message::from_sml("S1F13 W <L [0]>")?).await?.unwrap();
let commack = s1f14.body().and_then(|b| b.get(0)).and_then(Item::to_u64);
assert_eq!(commack, Some(0), "accepted");

// S1F1: who are you? S1F2 carries the model and software revision.
let s1f2 = hsms.send(Message::new(1, 1, true, None)?).await?.unwrap();
println!("{s1f2}"); // S1F2 <L [2] <A "REFLOW-SIM"> <A "1.0">> .

// S1F3: the current value of status variable 1001.
let s1f4 = hsms.send(Message::from_sml("S1F3 W <L [1] <U4 1001>>")?).await?.unwrap();
assert_eq!(s1f4.body().and_then(|b| b.get(0)).and_then(Item::to_f64), Some(245.5));

// Without the W-bit, send returns as soon as the message is written: nothing to wait for.
assert!(hsms.send(Message::new(10, 9, false, Some(Item::ascii("hi")))?).await?.is_none());
# hsms.close().await;
# Ok(())
# }
```

How the reply finds its request: every primary gets fresh **system bytes** (a 4-byte
transaction number in the header), and the reply echoes them. `hsms` keeps a table of open
transactions, so any number of `send`s may be in flight at once, from any number of tasks;
the handle is cheap to clone.

## Step 3: receive what the tool sends, and answer it

The tool sends its own primaries: event reports (S6F11), alarms (S5F1), terminal text
(S10F1). They arrive on the event stream as `Event::Primary`, and the host must answer every
one with the W-bit set, within the tool's T3:

```rust
use hsms::{Config, Event, Hsms};
use secs2::{Item, Message};
use testkit::{Delivery, Equipment};

# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
let tool = Equipment::builder()
    .data_variable(3001u32, "LotId", "", Item::ascii("LOT-0042"))
    .collection_event(5001u32, "LotStarted", [3001u32])
    .listen("127.0.0.1:0".parse()?)
    .await?;
let (hsms, mut events) = Hsms::start(Config::active(tool.addr(), 0)).await?;
hsms.wait_selected().await?;

// Tell the tool what to report, the GEM way (Tutorial 4 does this for you):
for request in [
    "S2F33 W <L [2] <U4 1> <L [1] <L [2] <U4 100> <L [1] <U4 3001>>>>>", // report 100 = {3001}
    "S2F35 W <L [2] <U4 1> <L [1] <L [2] <U4 5001> <L [1] <U4 100>>>>>", // event 5001 → report 100
    "S2F37 W <L [2] <BOOLEAN TRUE> <L [1] <U4 5001>>>",                // enable event 5001
] {
    let ack = hsms.send(Message::from_sml(request)?).await?.unwrap();
    assert_eq!(ack.body().and_then(Item::to_u64), Some(0), "{request} refused: {ack}");
}

// The tool starts a lot. `trigger` waits for the host's S6F12, so run it in a task.
let lot = tokio::spawn({
    let tool = tool.clone();
    async move { tool.trigger(5001u32).await }
});

// The S6F11 arrives as an event; answer it with S6F12 ACKC6 0.
let incoming = loop {
    if let Some(Event::Primary(incoming)) = events.recv().await {
        break incoming;
    }
};
println!("{:#}", incoming.message); // S6F11 W <L [3] <U4 1> <U4 5001> <L [1] <L [2] <U4 100> <L [1] <A "LOT-0042">>>>> .
assert_eq!(incoming.message.name(), "S6F11");
hsms.reply(&incoming, Some(Item::binary_byte(0))).await?;

assert_eq!(lot.await??, Delivery::Acknowledged(0));
# hsms.close().await;
# Ok(())
# }
```

`reply` builds `SxF(y+1)` itself, echoing the primary's system bytes and session id. For a
message the host cannot handle, answer `hsms.abort(&incoming)` (`SxF0`) instead: a tool that
gets no answer waits out its T3 and may raise an alarm.

Keep reading `events`: it is an unbounded queue, and a primary waiting there is a tool
waiting for its answer.

## Step 4: when things go wrong

Every failure is an `hsms::Error`. The ones a host meets in practice:

```rust
use std::time::Duration;

use hsms::{Config, Error, Hsms, S9Error};
use secs2::Message;
use testkit::{Equipment, Response};

# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
let tool = Equipment::builder().listen("127.0.0.1:0".parse()?).await?;
let mut config = Config::active(tool.addr(), 0);
config.timeouts.t3 = Duration::from_millis(500); // short, for the example
let (hsms, _events) = Hsms::start(config).await?;
hsms.wait_selected().await?;

// No reply within T3: the request fails, the session stays up.
tool.once(1, 1, Response::Ignore);
let r = hsms.send(Message::new(1, 1, true, None)?).await;
assert!(matches!(r, Err(Error::ReplyTimeout { stream: 1, function: 1 })));

// The tool does not know the message: it answers S9F5 with our header instead of a reply,
// and the request fails at once rather than at T3.
let r = hsms.send(Message::new(1, 99, true, None)?).await;
assert!(matches!(r, Err(Error::Refused(S9Error::UnrecognizedFunction))));

// The tool aborts (SxF0): not an error at this level, the reply is the abort.
tool.once(1, 1, Response::Abort);
let reply = hsms.send(Message::new(1, 1, true, None)?).await?.unwrap();
assert!(reply.is_abort());

// The session is still selected after all of that.
assert_eq!(hsms.state(), hsms::State::Selected);
hsms.close().await;
assert!(matches!(hsms.send(Message::new(1, 1, true, None)?).await, Err(Error::Closed)));
# Ok(())
# }
```

| Error | Means |
| ----- | ----- |
| `ReplyTimeout` | no reply within T3; the connection stays |
| `Refused(S9Error)` | the tool answered with S9F1/3/5/7/11 naming this request |
| `Rejected(reason)` | the tool answered with an HSMS Reject.req |
| `NotSelected` | no session right now (connecting, or the tool is away) |
| `ConnectionLost` | the connection dropped while waiting |
| `Closed` | `close()` was called |

## Step 5: the connection's life

`Event`s report the transport as well as the tool's messages:

| Event | When |
| ----- | ---- |
| `Connected { peer }` | TCP up |
| `Selected` | Select done: messages may flow |
| `Disconnected { reason }` | the connection ended, and why (connect failed, T6/T7, Separate, peer closed, linktest timeout, …) |
| `Primary(incoming)` | a message from the tool |
| `UnexpectedReply(incoming)` | a reply nobody waits for (it came after T3) |

After a disconnection an active host reconnects by itself every T5; `wait_selected` and the
events tell you when it is back. Linktest runs every 60 s while selected, so a dead link is
noticed even when the tool is silent. The timers and every state transition are in the
[HSMS reference](../reference/hsms.md).

## What you learned

- `Hsms::start` runs the connection in the background; `send` is one request and its reply.
- What the tool sends arrives on `events`, and must be answered with `reply` or `abort`.
- Errors say exactly what happened: timeout, refusal, rejection, lost link.
- Configuring GEM by hand (S1F13, S2F33, S2F35, S2F37, S6F12…) works, but is a lot of
  bookkeeping. That bookkeeping is what `gem` does.

## Next

[Tutorial 4](04-gem-host.md) replaces all of the GEM by hand with `GemHost`.
