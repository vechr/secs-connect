# secs-connect

SECS/GEM for Rust: talk to semiconductor and electronics equipment from a host.

SECS/GEM is the protocol family wafer-fab tools, test handlers, SMT lines and die bonders
speak to their host (MES, cell controller). It is three layers, and this workspace builds
them bottom-up as separate crates so a project takes only what it needs:

| Layer | Standard | Crate | Status |
| ----- | -------- | ----- | ------ |
| Message format: items, lists, SxFy, SML text | SEMI E5 (SECS-II) | [`secs2`](crates/secs2) | **done** (phase 1) |
| Transport over TCP/IP: framing, sessions, timers | SEMI E37 / E37.1 (HSMS-SS) | [`hsms`](crates/hsms) | **done** (phase 2) |
| Transport over RS-232 or a terminal server: blocks, handshakes, timers | SEMI E4 (SECS-I) | [`secs1`](crates/secs1) | **done** (phase 5) |
| Behaviour: host-side GEM, event reports, alarms, remote commands | SEMI E30 (GEM) | [`gem`](crates/gem) | **done** (phase 3) |
| Testing without a machine: a simulated GEM equipment, scripts, faults | E30 / E37, equipment side | [`testkit`](crates/testkit) | **done** (phase 4) |

Scope: **host side**, over HSMS-SS or SECS-I (RS-232, or a TCP/IP terminal server). HSMS-GS
and GEM300 are out of scope. The equipment side exists only as `testkit`'s simulator, for
testing hosts; it is not a GEM equipment implementation to certify. `gem` runs on either
transport: `GemHost::start` takes an `hsms::Config` or a `secs1::Config`. `testkit`'s
simulator speaks HSMS only.

**New here? Start with the [documentation](docs/README.md)**: a step-by-step tutorial from a
simulated tool to your own tested host, how-to guides for real tools and production,
concepts, byte-level references, and the implementation of each crate.

## Quick look

```rust
use secs2::{Item, Message};

// S1F3 W: "send me status variables 1001 and 1002"
let request = Message::new(1, 3, true, Some(Item::list([Item::u4(1001), Item::u4(1002)])))?;
let bytes = request.encode_body()?;            // what goes on the wire after the HSMS header
println!("{request}");                         // S1F3 W <L [2] <U4 1001> <U4 1002>> .

let reply = Message::from_sml(r#"S1F4 <L [2] <A "IDLE"> <F4 72.5>> ."#)?;
assert_eq!(reply.body().unwrap().get(1).and_then(|v| v.to_f64()), Some(72.5));
# Ok::<(), secs2::Error>(())
```

Over the wire, with `hsms`:

```rust,no_run
use hsms::{Config, Event, Hsms};
use secs2::{Item, Message};

# async fn run() -> Result<(), Box<dyn std::error::Error>> {
let (hsms, mut events) = Hsms::start(Config::active("192.168.0.10:5000".parse()?, 0)).await?;
hsms.wait_selected().await?;                   // connected and selected; reconnects by itself

let s1f4 = hsms.send(Message::from_sml("S1F3 W <L [2] <U4 1001> <U4 1002>>")?).await?;
println!("{:#}", s1f4.unwrap());

while let Some(event) = events.recv().await {
    if let Event::Primary(incoming) = event {   // S6F11, S5F1, … from the equipment
        hsms.reply(&incoming, Some(Item::binary_byte(0))).await?;
    }
}
# Ok(())
# }
```

And as a GEM host, which initializes the tool and names event report values by VID:

```rust,no_run
use gem::{EventLink, GemConfig, GemEvent, GemHost, Id, ReportDefinition};

# async fn run() -> Result<(), gem::Error> {
let mut config = GemConfig::default();
config.reports = vec![ReportDefinition::new(100u32, [1001u32, 1002])];
config.links = vec![EventLink::new(2001u32, [100u32])];
let transport = hsms::Config::active("192.168.0.10:5000".parse().unwrap(), 0);
let (host, mut events) = GemHost::start(transport, config).await?;

while let Some(event) = events.recv().await {
    if let GemEvent::Collection(e) = event {        // already acknowledged with S6F12
        println!("CEID {}: lot {:?}", e.ceid, e.value(&Id::from(1001u32)));
    }
}
# Ok(())
# }
```

And a host tested without a machine, against `testkit`'s simulated tool:

```rust
use gem::{GemEvent, GemHost, GemConfig};
use secs2::Item;
use testkit::{Equipment, Response};

# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
let tool = Equipment::builder()
    .status_variable(1001u32, "Temp", "C", Item::f4(245.0))
    .listen("127.0.0.1:0".parse()?)
    .await?;
tool.once(1, 13, Response::sml("<L [2] <B 1> <L [0]>>"));    // refuse the first S1F13

let (host, mut events) = GemHost::start(hsms::Config::active(tool.addr(), 0), GemConfig {
    establish_retry: std::time::Duration::from_millis(50),
    ..GemConfig::default()
}).await?;
let report = loop {
    if let Some(GemEvent::Initialized(report)) = events.recv().await { break report; }
};
assert_eq!(report.establish_attempts, 2);                    // retried, as E30 requires
# host.close().await;
# Ok(())
# }
```

To see what a real tool says: `cargo run -p hsms --example probe -- 192.168.0.10:5000 0`
(SECS-I: `cargo run -p secs1 --example secs1_probe -- 192.168.0.20:4001 0` through a terminal
server, or `--features serial … -- COM1 0 --baud 9600`), or
`cargo run -p gem --example gem_host -- 192.168.0.10:5000 --report 100:1001,1002 --link 2001:100`.
Without one: `cargo run -p testkit --example equipment` starts a simulated reflow oven on
`127.0.0.1:5000` to point either at.

## Layout

```text
secs-connect/
├── Cargo.toml              workspace
├── crates/
│   ├── secs2/              SECS-II codec + SML (no dependencies)
│   │   ├── src/            format, item, encode, decode, message, sml/{parse,print}, error
│   │   ├── tests/          golden vectors, properties, robustness, reference vectors,
│   │   │                   definition files
│   │   └── fuzz/           cargo-fuzz targets (nightly)
│   ├── hsms/               HSMS-SS transport (tokio)
│   │   ├── src/            header, frame, config, connection (state machine), event, error
│   │   ├── tests/          active, passive, transactions, control, robustness, interop
│   │   └── examples/probe  connect to a tool and print what it says
│   ├── secs1/              SECS-I transport (tokio; serial ports with feature `serial`)
│   │   ├── src/            header, block, config, connection (handle, lifecycle),
│   │   │                   line (block transfer + message protocol), event, error
│   │   ├── tests/          block_transfer, messages, end_to_end, interop
│   │   └── examples/secs1_probe  open a line to a tool and print what it says
│   ├── gem/                GEM host (E30)
│   │   ├── src/            host (init, dispatch, requests), transport (HSMS or SECS-I),
│   │   │                   messages/s1…s10, reports, id, ack
│   │   ├── tests/          initialization, equipment_messages, requests, more_messages,
│   │   │                   secs1, properties, interop
│   │   └── examples/gem_host  initialize a tool and print its events and alarms
│   ├── testkit/            simulated GEM equipment for testing hosts
│   │   ├── src/            equipment (builder, handle), model (GEM), link (HSMS), response
│   │   ├── tests/          model, model_more, faults, link, gem_host, robustness,
│   │   │                   conformance, interop
│   │   └── examples/equipment  a simulated reflow oven to point a host at
│   └── tester-core/        engine of SECS Tester: SML templates with $variables, project
│       ├── src/            file, workspace (first-match auto-reply), session (HSMS + monitor)
│       ├── tests/          loopback (host and equipment sessions through their libraries)
│       └── examples/run_project  run a .secsproj headless
├── apps/
│   └── secs-tester/        J-Tester-style desktop simulator (Tauri + Vue, vechr-ui);
│                           see apps/secs-tester/README.md and docs/PRD.md
├── docs/                   documentation: start at docs/README.md
│   ├── tutorial/           step by step, every example runs: first run, secs2, hsms,
│   │                       a GEM host, requests, testing, SECS-I tools
│   ├── how-to/             connect a real tool, collect data, production, troubleshooting
│   ├── concepts/           architecture, GEM behaviour
│   ├── reference/          SECS-II, HSMS, SECS-I byte by byte; GEM and testkit messages
│   └── internals/          how each crate is implemented
└── references/             local third-party material, git-ignored
```

## Build and test

```bash
cargo test                                   # everything, ~30 s
SECS_INTEROP_PYTHON=.venv/bin/python cargo test -p hsms -p secs1 -p gem -p testkit --test interop
                                             # + an independent Python GEM equipment and host
                                             # (pip install -r crates/gem/tests/interop/requirements.txt)
cargo test --release -- --ignored            # + soak tests: millions of random/mutated inputs
PROPTEST_CASES=100000 cargo test --release   # heavier property tests
cargo clippy --all-targets -- -D warnings
cargo doc --no-deps --open

# Fuzzing (Linux/macOS, nightly):
cd crates/secs2/fuzz && cargo +nightly fuzz run decode
```

`references/` is optional and never committed. When it holds message definition files
(`*.xsc`), `crates/secs2/tests/definition_files.rs` parses every message in them.

## Requirements

Rust 1.85 or newer (edition 2024). `secs2` has no dependencies; `hsms`, `gem` and `testkit`
add `tokio` and `tracing`.
