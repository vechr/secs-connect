# Connect a real tool

From the tool's GEM manual to a host that runs against the tool, in five steps. Assumes
[Tutorial 4](../tutorial/04-gem-host.md).

1. [Gather what you need](#1-gather-what-you-need)
2. [Prepare the network and the tool](#2-prepare-the-network-and-the-tool)
3. [Probe the tool](#3-probe-the-tool)
4. [Run the example host against it](#4-run-the-example-host-against-it)
5. [Turn the manual into a `GemConfig`](#5-turn-the-manual-into-a-gemconfig)

## 1. Gather what you need

From the tool's **GEM manual** (the vendor's "SECS/GEM interface specification"), or from
the people who run the tool:

| What | Example | Where it goes |
| ---- | ------- | ------------- |
| Transport | HSMS, or SECS-I | `hsms::Config` or `secs1::Config` |
| HSMS: IP address and port | `192.168.0.10:5000` | `hsms::Config::active(address, …)` |
| HSMS: who connects | the host (tool passive) | `Config::active`; the reverse is `Config::passive` |
| SECS-I: how the line is reached | terminal server `192.168.0.20:4001`, or `COM1` | `secs1::Link` |
| SECS-I: baud rate | 9600 | terminal server settings, or `Link::Serial { baud }` |
| Device ID (session ID) | `0` | second argument of `Config::active` / `Config::host` |
| Events you need (CEID) | 5001 LotStarted | `config.links` |
| Values to report with each (VID) | 3001 LotId, 1001 Temp | `config.reports` |
| ID formats | CEID `U2`, VID `U4`, RPTID `U4` | `config.ids` |
| ControlState variable (SVID) | 1099 | `config.control_state_svid` |
| Alarms (ALID) | 7001 Overheat | `config.init.enable_alarms` |
| Remote commands and parameters | `START`, `PP-SELECT PPID=…` | `host.host_command(…)` |
| Built-in reports, if any | "report 1 = …, sent with every event" | `config.predefined_reports` |
| Time format | 12 or 16 digits | `config.clock` |

No manual? The probe of step 3 asks the tool for its variables (S1F11, S1F21), its events and
the variables each one offers (S1F23), and its constants (S2F29).

## 2. Prepare the network and the tool

- **Network.** HSMS has neither passwords nor encryption: put the tool and the host on an
  isolated equipment network or VLAN. In passive mode, bind to that network's interface, not
  `0.0.0.0`.
- **The tool's GEM settings**, usually on its own screen:
  - communication enabled, HSMS (or SECS-I) selected;
  - passive mode when the host connects, with the port you use;
  - the device ID you use;
  - on-line, and remote if the host will send commands.
- **Firewall**: the host must reach the tool's port (active) or accept on its own (passive).
- **SECS-I through a terminal server**: raw TCP mode (not Telnet, not RFC 2217), the tool's
  baud rate, 8 data bits, no parity, 1 stop bit, no flow control.

## 3. Probe the tool

Before writing any code, check the link and collect the IDs:

```bash
cargo run -p hsms --example probe -- 192.168.0.10:5000 0          # host connects
cargo run -p hsms --example probe -- 0.0.0.0:5000 0 --passive     # the tool connects
cargo run -p secs1 --example secs1_probe -- 192.168.0.20:4001 0   # SECS-I via terminal server
```

The probe sends S1F13, S1F1, S1F11, S1F21, S1F23 and S1F3 and prints every reply as SML,
then prints what the tool sends until Ctrl-C. **Save the output**: S1F12, S1F22 and S1F24
are the tool's own list of every ID you can use, with the formats it sends them in.

| You see | It means |
| ------- | -------- |
| `-- selected`, then replies | the link works |
| `connection refused` | wrong port, or HSMS disabled on the tool |
| `-- connected` but never `selected`, then a disconnect every few seconds | both sides active or both passive: swap `--passive`; or a device ID the tool rejects |
| S1F14 with COMMACK 1 | the tool refuses communication now, usually off-line on its screen |
| `S9F5` replies to S1F21/S1F23 | the tool does not implement those namelists; normal for some tools |
| SECS-I: `send failed` | nothing answers: baud rate, wiring, terminal server mode |

`RUST_LOG=hsms=trace` (or `secs1=trace`) prints every frame or block.

## 4. Run the example host against it

With the IDs from the probe:

```bash
cargo run -p secs-gem --example gem_host -- 192.168.0.10:5000 --device 0 \
    --report 100:3001,1001 --link 5001:100 --alarms --control 1099
```

Every initialization step should print `… 0 (accepted)`. Then make the event happen on the
tool (start a lot) and check the event line appears. Other codes, and what to do, are in
[Troubleshooting](troubleshooting.md#gem-acknowledge-codes).

## 5. Turn the manual into a `GemConfig`

Once the example host works, the same settings become your program's configuration. A
typical result:

```rust
use std::time::Duration;

use secs_gem::{EventLink, GemConfig, Id, IdFormat, IdFormats, InitSteps, ReportDefinition};

let config = GemConfig {
    // The formats the tool's manual gives for each ID kind.
    ids: IdFormats { ceid: IdFormat::U2, ..IdFormats::default() },
    // One report per event is easiest to maintain; RPTIDs are yours to choose.
    reports: vec![
        ReportDefinition::new(100u32, [3001u32, 3002, 1001]), // LotId, Recipe, Temp
        ReportDefinition::new(101u32, [3001u32]),             // LotId
    ],
    links: vec![
        EventLink::new(5001u32, [100u32]), // LotStarted
        EventLink::new(5004u32, [101u32]), // LotCompleted
    ],
    init: InitSteps {
        request_online: true,  // S1F17 if the tool is host-off-line
        set_time: true,        // S2F31 with the host's clock
        define_reports: true,
        enable_alarms: true,   // S5F3 for every alarm
    },
    control_state_svid: Some(Id::from(1099u32)),
    establish_retry: Duration::from_secs(10),
    ..GemConfig::default()
};
assert_eq!(config.links.len(), 2);
```

And the transport, with the timers left at the standard values unless the manual says
otherwise:

```rust
use std::time::Duration;

let mut transport = hsms::Config::active("192.168.0.10:5000".parse().unwrap(), 0);
transport.timeouts.t3 = Duration::from_secs(45);                 // reply timeout (E37 default)
transport.timeouts.linktest = Some(Duration::from_secs(60));     // notice a dead link
assert!(transport.validate().is_ok());
```

Test this configuration against a `secs-testkit` description of the same tool
([Tutorial 6](../tutorial/06-testing-your-host.md)) before running it against production
equipment, then follow [Go to production](production.md).
