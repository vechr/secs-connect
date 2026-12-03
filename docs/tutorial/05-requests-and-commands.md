# Tutorial 5: requests and commands

**Goal**: ask the tool for values and names, change its settings, command it, and manage its
recipes, each with one `await`.
**You need**: [Tutorial 4](04-gem-host.md).
**Time**: 30 minutes.

[← A GEM host](04-gem-host.md) · [Next: Testing your host →](06-testing-your-host.md)

Events (Tutorial 4) are what the tool pushes. **Requests** are what the host pulls or
orders: every `GemHost` method below sends one primary, waits for its reply, and parses it
into Rust values. `host` is cheap to clone; requests may run concurrently from different
tasks.

All examples run against this simulated oven:

```rust
use secs2::Item;
use secs_testkit::{Equipment, EquipmentBuilder};

/// The oven of Tutorial 1, as a builder.
fn oven() -> EquipmentBuilder {
    Equipment::builder()
        .identity("REFLOW-SIM", "1.0")
        .status_variable(1001u32, "Temp", "C", Item::f4(245.0))
        .status_variable(1002u32, "ConveyorSpeed", "mm/s", Item::u2(80))
        .control_state_svid(1099u32)
        .data_variable(3001u32, "LotId", "", Item::ascii("LOT-0042"))
        .equipment_constant(4001u32, "MaxTemp", "C", Item::u2(260), Item::u2(0), Item::u2(300))
        .collection_event(5001u32, "LotStarted", [3001u32, 1001])
        .remote_command("START", 0)
        .remote_command("STOP", 4) // HCACK 4: accepted, will be done later
        .process_program("PROFILE-A", Item::ascii("zone1=180;zone2=220"))
}
# let _ = oven();
```

## Step 1: read values and names (stream 1)

```rust
use secs_gem::{GemConfig, GemHost, Id};
# use secs2::Item;
# use secs_testkit::Equipment;

# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
# let tool = Equipment::builder()
#     .identity("REFLOW-SIM", "1.0")
#     .status_variable(1001u32, "Temp", "C", Item::f4(245.0))
#     .status_variable(1002u32, "ConveyorSpeed", "mm/s", Item::u2(80))
#     .control_state_svid(1099u32)
#     .data_variable(3001u32, "LotId", "", Item::ascii("LOT-0042"))
#     .collection_event(5001u32, "LotStarted", [3001u32, 1001])
#     .listen("127.0.0.1:0".parse()?).await?;
let (host, _events) = GemHost::start(hsms::Config::active(tool.addr(), 0), GemConfig::default()).await?;
host.wait_communicating().await?;

// S1F1: who are you?
let online = host.are_you_there().await?;
assert_eq!((online.mdln.as_str(), online.softrev.as_str()), ("REFLOW-SIM", "1.0"));

// S1F3: current values, in the order asked.
let values = host.status_values(&[Id::from(1001u32), Id::from(1002u32)]).await?;
assert_eq!(values[0].to_f64(), Some(245.0));
assert_eq!(values[1].to_u64(), Some(80));

// S1F11 / S1F21 / S1F23: what the tool has. An empty list asks for everything.
for sv in host.status_variable_names(&[]).await? {
    println!("SVID {} {} [{}]", sv.id, sv.name, sv.units);
}
for dv in host.data_variable_names(&[]).await? {
    println!("DVID {} {}", dv.id, dv.name);
}
for ev in host.event_names(&[]).await? {
    println!("CEID {} {} offers {:?}", ev.ceid, ev.name, ev.vids);
}

// The control state (needs control_state_svid in the config, or pass the SVID).
let state = host.control_state(Some(&Id::from(1099u32))).await?;
assert_eq!(state, secs_gem::ControlState::OnlineRemote);
# host.close().await;
# Ok(())
# }
```

## Step 2: equipment constants and the clock (stream 2)

Equipment constants (ECIDs) are the tool's settings. Changing one is all or nothing, and the
answer is an acknowledge code, not an error:

```rust
use secs_gem::{AckKind, GemConfig, GemHost, Id};
use secs2::Item;
# use secs_testkit::Equipment;

# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
# let tool = Equipment::builder()
#     .equipment_constant(4001u32, "MaxTemp", "C", Item::u2(260), Item::u2(0), Item::u2(300))
#     .listen("127.0.0.1:0".parse()?).await?;
# let (host, _events) = GemHost::start(hsms::Config::active(tool.addr(), 0), GemConfig::default()).await?;
# host.wait_communicating().await?;
// S2F29: names, ranges and defaults.
let max_temp = &host.equipment_constant_names(&[Id::from(4001u32)]).await?[0];
println!("{} in {}..{} {}, default {}", max_temp.name, max_temp.min, max_temp.max, max_temp.units, max_temp.default);

// S2F15: set it. EAC 0 is accepted.
let eac = host.set_equipment_constants(&[(Id::from(4001u32), Item::u2(250))]).await?;
assert!(eac.is_ok());
assert_eq!(host.equipment_constants(&[Id::from(4001u32)]).await?, [Item::u2(250)]);

// Out of range: refused with EAC 3, and nothing changes.
let eac = host.set_equipment_constants(&[(Id::from(4001u32), Item::u2(999))]).await?;
assert_eq!((eac.kind, eac.code), (AckKind::Eac, 3));
println!("{eac}"); // EAC 3 (denied: at least one constant out of range)

// S2F31 / S2F17: set and read the tool's clock.
assert!(host.set_date_time("2026120312000000").await?.is_ok());
assert!(host.date_time().await?.starts_with("20261203"));
# host.close().await;
# Ok(())
# }
```

**Acknowledge codes.** Every refusal comes back as an `Ack { kind, code }`:

- `is_ok()`: code 0;
- `is_accepted()`: also the codes that mean "will do", such as HCACK 4 or ONLACK 2;
- `Display`: the code and E5's meaning, e.g. `DRACK 4 (denied: at least one VID does not exist)`.

An `Err` is for when there was no proper answer at all: timeout, abort, refusal with S9,
lost link. The full list of codes is in the [GEM messages reference](../reference/gem-messages.md#acknowledge-codes).

## Step 3: remote commands

Remote commands make the tool act: start, stop, select a recipe. They work only when the
tool is on-line/**remote**:

```rust
use secs_gem::{GemConfig, GemHost};
use secs2::Item;
use secs_testkit::{ControlState, Equipment};

# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
let tool = Equipment::builder()
    .remote_command("START", 0)
    .remote_command("STOP", 4)
    .listen("127.0.0.1:0".parse()?)
    .await?;
let (host, _events) = GemHost::start(hsms::Config::active(tool.addr(), 0), GemConfig::default()).await?;
host.wait_communicating().await?;

// S2F41: RCMD with named parameters.
let reply = host
    .host_command("START", &[(Item::ascii("LOTID"), Item::ascii("LOT-0042"))])
    .await?;
assert!(reply.hcack.is_ok());

// HCACK 4: accepted, will be done later. Not 0, yet a success.
let reply = host.host_command("STOP", &[]).await?;
assert!(!reply.hcack.is_ok() && reply.hcack.is_accepted());

// An unknown command: HCACK 1.
let reply = host.host_command("JUMP", &[]).await?;
assert_eq!(reply.hcack.code, 1);
println!("{}", reply.hcack); // HCACK 1 (invalid command)

// The operator switched the tool to local: HCACK 2, cannot perform now.
tool.set_control_state(ControlState::OnlineLocal);
assert_eq!(host.host_command("START", &[]).await?.hcack.code, 2);

// S2F49, the enhanced form: an object specifier, parameters that may be lists.
tool.set_control_state(ControlState::OnlineRemote);
let reply = host
    .enhanced_host_command(
        "",
        "START",
        &[(Item::ascii("LOTS"), Item::list([Item::ascii("L1"), Item::ascii("L2")]))],
    )
    .await?;
assert!(reply.hcack.is_ok());

// What the tool received, in order.
let commands = tool.state().commands;
assert_eq!(commands[0].0, "START");
# host.close().await;
# Ok(())
# }
```

When HCACK is 3 (*a parameter is invalid*), `reply.parameters` names each wrong parameter
with its CPACK (1 no such name, 2 illegal value, 3 illegal format).

## Step 4: recipes (process programs, stream 7)

```rust
use secs_gem::messages::s7::ProcessProgram;
use secs_gem::{GemConfig, GemHost};
use secs2::Item;
# use secs_testkit::Equipment;

# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
# let tool = Equipment::builder()
#     .process_program("PROFILE-A", Item::ascii("zone1=180;zone2=220"))
#     .listen("127.0.0.1:0".parse()?).await?;
# let (host, _events) = GemHost::start(hsms::Config::active(tool.addr(), 0), GemConfig::default()).await?;
# host.wait_communicating().await?;
// S7F19: what the tool holds.
assert_eq!(host.process_program_list().await?, ["PROFILE-A"]);

// S7F5: fetch one; None when the tool denies it.
let recipe = host.request_process_program("PROFILE-A").await?.unwrap();
assert_eq!(recipe.body, Item::ascii("zone1=180;zone2=220"));

// S7F1 then S7F3: ask for room, then send a new one.
let new = ProcessProgram { ppid: "PROFILE-B".into(), body: Item::ascii("zone1=170;zone2=210") };
let length = new.body.to_bytes()?.len() as u32;
assert!(host.process_program_inquire(&new.ppid, length).await?.is_ok()); // PPGNT 0
assert!(host.send_process_program(&new).await?.is_ok()); // ACKC7 0
assert_eq!(host.process_program_list().await?, ["PROFILE-A", "PROFILE-B"]);

// S7F17: delete. ACKC7 4 if one does not exist (and nothing is deleted).
assert_eq!(host.delete_process_programs(&["NOPE"]).await?.code, 4);
assert!(host.delete_process_programs(&["PROFILE-B"]).await?.is_ok());
# host.close().await;
# Ok(())
# }
```

A recipe body is usually binary (`<B …>`), sometimes text; it is kept as the tool sent it.

## Step 5: anything else

Every request in this tutorial is a typed wrapper around one message. For a message without
a wrapper (a vendor-specific stream, or one this library does not model), send it raw:

```rust
use secs_gem::{GemConfig, GemHost};
use secs2::Message;
# use secs_testkit::Equipment;

# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
# let tool = Equipment::builder().listen("127.0.0.1:0".parse()?).await?;
# let (host, _events) = GemHost::start(hsms::Config::active(tool.addr(), 0), GemConfig::default()).await?;
# host.wait_communicating().await?;
let reply = host.send(Message::from_sml("S1F1 W")?).await?.unwrap();
println!("{reply}");

// Terminal text on the tool's screen (S10F3) has its own wrapper:
assert!(host.terminal_display(0, "Lot LOT-0042 on hold").await?.is_ok());
assert_eq!(tool.state().terminal[0].1, ["Lot LOT-0042 on hold"]);
# host.close().await;
# Ok(())
# }
```

The builders and parsers themselves are public in `secs_gem::messages::{s1, s2, s5, s6, s7, s9,
s10}`, for applications that drive `hsms` directly but want typed messages.

## Step 6: errors

```rust
use std::time::Duration;

use secs_gem::{Error, GemConfig, GemHost, Id};
use secs_testkit::{Equipment, Response};

# #[tokio::main(flavor = "current_thread")]
# async fn main() -> Result<(), Box<dyn std::error::Error>> {
let tool = Equipment::builder().listen("127.0.0.1:0".parse()?).await?;
let mut transport = hsms::Config::active(tool.addr(), 0);
transport.timeouts.t3 = Duration::from_millis(500);
let (host, _events) = GemHost::start(transport, GemConfig::default()).await?;
host.wait_communicating().await?;

// The tool aborts (SxF0): it will not handle this now.
tool.once(1, 3, Response::Abort);
let r = host.status_values(&[Id::from(1u32)]).await;
assert!(matches!(r, Err(Error::Aborted { stream: 1 })));

// The tool does not answer within T3.
tool.once(1, 3, Response::Ignore);
let r = host.status_values(&[Id::from(1u32)]).await;
assert!(matches!(r, Err(Error::Hsms(hsms::Error::ReplyTimeout { .. }))));

// The tool does not support the message: S9F5, at once.
tool.once(2, 17, Response::Refuse(hsms::S9Error::UnrecognizedFunction));
let r = host.date_time().await;
assert!(matches!(r, Err(Error::Hsms(hsms::Error::Refused(_)))));

// A reply with the wrong structure.
tool.once(1, 1, Response::sml("<U1 5>"));
let r = host.are_you_there().await;
assert!(matches!(r, Err(Error::Format { .. })));
# host.close().await;
# Ok(())
# }
```

| Error | Means |
| ----- | ----- |
| `Aborted { stream }` | the tool answered `SxF0`: often off-line, or the message is not allowed now |
| `Hsms(..)` / `Secs1(..)` | the transport: timeout, refusal with S9, lost link, closed |
| `Format { message, detail }` | the reply's body does not have E5's structure |
| `UnexpectedReply { expected, got }` | another message came back |
| `IdFormat { id, format }` | an ID does not fit `config.ids` (e.g. 70000 as `U2`) |
| `NotConfigured(what)` | e.g. `control_state(None)` without `control_state_svid` |
| `NotGranted(grant)` | a multi-block inquire was refused (see [Collect data](../how-to/collect-data.md)) |

## What you learned

- One method per request, returning parsed values.
- Refusals are acknowledge codes; errors are for missing or broken answers.
- Remote commands need on-line/remote; recipes are stream 7; anything else goes through
  `send`.

## Next

[Tutorial 6](06-testing-your-host.md): turning these exchanges into automated tests.
