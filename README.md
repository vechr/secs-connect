# secs-connect

SECS/GEM for Rust: talk to semiconductor and electronics equipment from a host.

SECS/GEM is the protocol family wafer-fab tools, test handlers, SMT lines and die bonders
speak to their host (MES, cell controller). It is three layers, and this workspace builds
them bottom-up as separate crates so a project takes only what it needs:

| Layer | Standard | Crate | Status |
| ----- | -------- | ----- | ------ |
| Message format: items, lists, SxFy, SML text | SEMI E5 (SECS-II) | [`secs2`](crates/secs2) | **done** (phase 1) |
| Transport over TCP/IP: framing, sessions, timers | SEMI E37 / E37.1 (HSMS-SS) | `hsms` | planned (phase 2) |
| Behaviour: host-side GEM, event reports, alarms, remote commands, message definitions | SEMI E30 (GEM) | `gem` | planned (phase 3) |

Scope: **host side, TCP/IP only**. SECS-I (RS-232), HSMS-GS, equipment-side GEM and GEM300
are out of scope.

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

## Layout

```text
secs-connect/
├── Cargo.toml              workspace
├── crates/
│   └── secs2/              SECS-II codec + SML (no dependencies)
│       ├── src/            format, item, encode, decode, message, sml/{parse,print}, error
│       ├── tests/          golden vectors, properties, robustness, reference vectors,
│       │                   definition files
│       └── fuzz/           cargo-fuzz targets (nightly)
├── docs/
│   └── secs-ii-encoding.md the wire format, byte by byte
└── references/             local third-party material, git-ignored
```

## Build and test

```bash
cargo test                                   # everything, ~15 s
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

Rust 1.85 or newer (edition 2024). No runtime dependencies.
