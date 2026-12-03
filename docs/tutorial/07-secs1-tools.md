# Tutorial 7: SECS-I tools with `secs1`

**Goal**: talk to a tool that only speaks SECS-I (RS-232), directly or through a GEM host.
**You need**: [Tutorial 4](04-gem-host.md).
**Time**: 30 minutes.

[← Testing your host](06-testing-your-host.md) · [Back to the index](../README.md)

Older tools, and many simpler ones, have no network port: they speak **SECS-I** (SEMI E4)
over a serial line. The messages are the same SECS-II; only the transport differs:

| | HSMS-SS | SECS-I |
| - | ------- | ------ |
| Medium | TCP/IP | RS-232, 9600 baud typically; often bridged by a TCP/IP **terminal server** |
| Direction | full duplex | half duplex: one block at a time, direction negotiated with ENQ/EOT |
| Unit | one frame per message | blocks of at most 244 data bytes; long messages are split |
| Session | Select / Separate | none: the line is just open |
| Integrity | TCP | a checksum per block, ACK/NAK, retries |

The `secs1` crate runs all of that and has the same API as `hsms`. `GemHost` runs on either.

```toml
[dependencies]
secs1 = { git = "https://github.com/zulfikar4568/secs-connect" }
# For a local serial port (COM1, /dev/ttyUSB0):
# secs1 = { git = "…", features = ["serial"] }
```

## Step 1: choose how to reach the line

| The tool's RS-232 port is… | `Link` |
| -------------------------- | ------ |
| behind a terminal server (Moxa NPort, Lantronix…) in TCP server mode | `Link::TcpClient { remote: "192.168.0.20:4001".parse()? }` |
| behind a terminal server that connects to the host | `Link::TcpServer { local: "0.0.0.0:4001".parse()? }` |
| plugged into this computer | `Link::Serial { port: "COM1".into(), baud: 9600 }` (feature `serial`) |
| reachable some other way (another serial library, a tunnel, a test pipe) | `Secs1::attach(stream, config)` |

```rust,no_run
use secs1::{Config, Link, Secs1};

# #[tokio::main]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
// Device ID 0: the tool's SECS-I device ID, from its settings screen.
let link = Link::TcpClient { remote: "192.168.0.20:4001".parse()? };
let (secs1, events) = Secs1::start(Config::host(link, 0)).await?;
secs1.wait_connected().await?;
# drop(events);
# Ok(())
# }
```

```rust,ignore
// With the `serial` feature: 8 data bits, no parity, 1 stop bit, as E4 requires.
let link = secs1::Link::Serial { port: "COM1".into(), baud: 9600 };
```

Set the baud rate on the terminal server, or here for a local port; it must match the
tool's. A terminal server carries the bytes unchanged, so it needs no SECS knowledge: put it
in "raw TCP" mode, not Telnet.

## Step 2: send and receive, as with HSMS

So that this page runs anywhere, the examples connect two lines through an in-memory pipe:
a host, and a tool played by `secs1` in the equipment role. With a real tool, only the
`start` line of Step 1 differs.

```rust
use secs1::{Config, Event, Link, Secs1};
use secs2::{Item, Message};

# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
let unused = Link::TcpClient { remote: "127.0.0.1:1".parse()? }; // attach() ignores it
let (host_end, tool_end) = tokio::io::duplex(4096);
let (host, _host_events) = Secs1::attach(host_end, Config::host(unused.clone(), 0))?;
let (tool, mut tool_events) = Secs1::attach(tool_end, Config::equipment(unused, 0))?;

// The tool: answer S1F1 with its identity.
tokio::spawn(async move {
    while let Some(event) = tool_events.recv().await {
        if let Event::Primary(incoming) = event {
            let identity = Item::list([Item::ascii("OLD-TOOL"), Item::ascii("1.0")]);
            tool.reply(&incoming, Some(identity)).await.ok();
        }
    }
});

// The host: exactly the calls of Tutorial 3.
host.wait_connected().await?;
let s1f2 = host.send(Message::new(1, 1, true, None)?).await?.unwrap();
assert_eq!(s1f2.to_string(), r#"S1F2 <L [2] <A "OLD-TOOL"> <A "1.0">> ."#);

// A long message is split into blocks and put back together without you noticing.
let long = Item::binary(vec![7u8; 2_000]); // 9 blocks of up to 244 bytes
let reply = host.send(Message::new(1, 1, true, Some(long))?).await?.unwrap();
assert_eq!(reply.name(), "S1F2");
host.close().await;
# Ok(())
# }
```

What happened on the wire for the first `send`, one block in each direction:

```text
host                                tool
 ENQ  ─────────────────────────▶            may I send?
      ◀─────────────────────────  EOT       go ahead
 0A 00 00 81 01 80 01 00 00 00 01 01 04 ▶   length 10, header, checksum: S1F1 W, block 1, E-bit
      ◀─────────────────────────  ACK       received correctly
      ◀─────────────────────────  ENQ       the tool's turn
 EOT  ─────────────────────────▶
      ◀───  1B 80 00 01 02 80 01 …  sum     S1F2 (27 bytes: header + 17 of body), R-bit set (to the host)
 ACK  ─────────────────────────▶
```

The [SECS-I reference](../reference/secs1.md) explains every byte.

## Step 3: a GEM host over SECS-I

`GemHost::start` takes a `secs1::Config` as well as an `hsms::Config`; `attach_secs1` takes a
line you opened. Everything of Tutorials 4 and 5 then works unchanged:

```rust
use gem::{EventLink, GemConfig, GemEvent, GemHost, Id, ReportDefinition, TransportEvent};
use secs1::{Config, Event, Link, Secs1};
use secs2::{Item, Message};

# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
let unused = Link::TcpClient { remote: "127.0.0.1:1".parse()? };
let (host_end, tool_end) = tokio::io::duplex(4096);

// A minimal SECS-I GEM tool: accepts communications and every report setup, and starts a
// lot once the host has enabled the event.
let (tool, mut tool_events) = Secs1::attach(tool_end, Config::equipment(unused.clone(), 0))?;
tokio::spawn({
    let tool = tool.clone();
    async move {
        while let Some(event) = tool_events.recv().await {
            let Event::Primary(incoming) = event else { continue }; // skip Connected and the like
            let m = &incoming.message;
            let body = match (m.stream(), m.function()) {
                (1, 13) => Item::list([Item::binary_byte(0), Item::list([Item::ascii("OLD-TOOL"), Item::ascii("1.0")])]),
                (2, 33) | (2, 35) | (2, 37) => Item::binary_byte(0), // DRACK, LRACK, ERACK 0
                _ => { tool.abort(&incoming).await.ok(); continue; }
            };
            tool.reply(&incoming, Some(body)).await.ok();
        }
    }
});

// The host: the configuration of Tutorial 4, on a SECS-I line.
let (line, line_events) = Secs1::attach(host_end, Config::host(unused, 0))?;
let config = GemConfig {
    reports: vec![ReportDefinition::new(100u32, [3001u32])],
    links: vec![EventLink::new(5001u32, [100u32])],
    ..GemConfig::default()
};
let (host, mut events) = GemHost::attach_secs1(line, line_events, config);

let report = loop {
    match events.recv().await {
        Some(GemEvent::Transport(TransportEvent::Secs1(e))) => println!("line: {e:?}"),
        Some(GemEvent::Initialized(report)) => break report,
        Some(_) => {}
        None => return Err("closed".into()),
    }
};
assert!(report.succeeded());
assert_eq!(report.online.mdln, "OLD-TOOL");

// The tool reports a lot: S6F11, acknowledged by the host with S6F12.
let s6f11 = Message::from_sml(
    r#"S6F11 W <L [3] <U4 1> <U4 5001> <L [1] <L [2] <U4 100> <L [1] <A "LOT-7">>>>>"#,
)?;
let ack = tool.send(s6f11).await?.unwrap();
assert_eq!(ack.to_string(), "S6F12 <B 0x00> .");
let event = loop {
    if let Some(GemEvent::Collection(e)) = events.recv().await { break e; }
};
assert_eq!(event.value(&Id::from(3001u32)), Some(&Item::ascii("LOT-7")));
host.close().await;
# Ok(())
# }
```

With a terminal server it is one line:

```rust,no_run
# #[tokio::main]
# async fn main() -> Result<(), gem::Error> {
let link = secs1::Link::TcpClient { remote: "192.168.0.20:4001".parse().unwrap() };
let (host, events) = gem::GemHost::start(secs1::Config::host(link, 0), gem::GemConfig::default()).await?;
# drop((host, events));
# Ok(())
# }
```

Differences to expect from a SECS-I tool:

- There is no Select: initialization starts as soon as the line is open, and S1F13 is the
  first sign that the tool is there.
- Some old tools have no S1F13 at all: set `GemConfig::establish = Establish::S1f1`.
- Some refuse stream 2 messages longer than one block unless asked first: set
  `GemConfig::multi_block_inquire = true` (S2F39 before long S2F33/S2F35/S2F45/S2F49).
- Errors come as `gem::Error::Secs1(..)`; `SendFailed` means the tool did not accept a block
  after the retries.

## Step 4: tune the line

```rust
use std::time::Duration;
use secs1::{Config, Link};

let link = Link::TcpClient { remote: "192.168.0.20:4001".parse().unwrap() };
let mut config = Config::host(link, 0);
config.timeouts.t1 = Duration::from_millis(500); // gap allowed between characters of a block
config.timeouts.t2 = Duration::from_secs(10);    // ENQ→EOT, EOT→length, block→ACK
config.timeouts.t3 = Duration::from_secs(45);    // to the first block of a reply
config.timeouts.t4 = Duration::from_secs(45);    // between blocks of one message
config.retry_limit = 3;                          // RTY: retries before a send fails
config.duplicate_detection = true;               // off for 1980-era tools
config.reconnect = Duration::from_secs(10);      // pause before reopening the line
assert!(config.validate().is_ok());
```

The defaults are SEMI E4's typical values. The device ID must match the tool's: a wrong one
shows as `Event::Discarded { reason: Routing, .. }` for every block the tool sends. Over a
terminal server, raise T1 and T2 if the network adds latency.

## Step 5: probe a real SECS-I tool

```bash
cargo run -p secs1 --example secs1_probe -- 192.168.0.20:4001 0                  # terminal server
cargo run -p secs1 --features serial --example secs1_probe -- COM1 0 --baud 9600 # local port
RUST_LOG=secs1=trace cargo run -p secs1 --example secs1_probe -- 192.168.0.20:4001 0  # every block
```

| You see | It means |
| ------- | -------- |
| replies to S1F13, S1F1… | the line works |
| `send failed` on everything | nothing answers ENQ: baud rate, TX/RX not crossed, terminal server mode, tool not in SECS-I mode |
| `Discarded … Routing` | wrong device ID |
| blocks NAKed in the trace | electrical noise or a baud rate mismatch |

More in [Troubleshooting](../how-to/troubleshooting.md#secs-i).

## What you learned

- SECS-I is the same messages over a half-duplex, block-based serial protocol.
- `secs1` has `hsms`'s API; `GemHost` takes either configuration.
- A terminal server makes an RS-232 tool reachable over the network, byte for byte.

How the line protocol is implemented (one task, the block state machine, message assembly)
is in [Internals: `secs1`](../internals/secs1.md).

You have finished the tutorial. The [how-to guides](../README.md#how-to-guides) cover real
tools, data collection and production.
