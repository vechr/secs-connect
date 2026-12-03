# Tutorial 1: first run

**Goal**: see a GEM host and a tool talk, before writing any code.
**You need**: Rust 1.85 or newer. No equipment.
**Time**: 10 minutes.

[Next: Messages with `secs2` →](02-messages.md)

## Step 1: install and build

```bash
rustup update                       # Rust 1.85 or newer
git clone https://github.com/vechr/secs-connect
cd secs-connect
cargo test                          # builds everything and runs the tests, about 30 s
```

`cargo test` ending with no failures means the toolchain and the workspace are fine.

## Step 2: start a simulated tool

Open a first terminal in the repository and start a simulated reflow oven:

```bash
cargo run -p secs-testkit --example equipment
```

```text
simulated tool listening on 127.0.0.1:5000; Ctrl-C to stop
```

This is `secs-testkit`'s simulated equipment: an HSMS-SS server with a GEM model behind it. It
has the variables, events and alarm of a small oven:

| Kind | ID | Name | Value |
| ---- | -- | ---- | ----- |
| Status variable (SVID) | 1001 | `Temp` | `F4`, °C |
| Status variable | 1002 | `ConveyorSpeed` | `U2`, mm/s |
| Status variable | 1099 | ControlState | `U1`, 5 = on-line/remote |
| Data variable (DVID) | 3001 | `LotId` | `A` |
| Data variable | 3002 | `Recipe` | `A` |
| Equipment constant (ECID) | 4001 | `MaxTemp` | `U2`, 0–300 |
| Collection event (CEID) | 5001 | `LotStarted` | offers 3001, 3002, 1001 |
| Collection events | 5002, 5003 | `OverheatSet`, `OverheatCleared` | |
| Alarm (ALID) | 7001 | `Overheat` | category 4 |
| Remote commands | | `START`, `STOP` | accepted |

Every 5 seconds, while a host is connected, it starts a lot (event 5001), and every third
lot it sets or clears the alarm. Leave it running.

## Step 3: probe it

In a second terminal:

```bash
cargo run -p hsms --example probe -- 127.0.0.1:5000
```

The probe is a minimal HSMS host. It connects, performs the HSMS **Select** procedure, then
asks the tool who it is and what it has, printing every message in **SML** (the text form of
SECS-II messages):

```text
Active { remote: 127.0.0.1:5000 } mode, device id 0
-- connected to 127.0.0.1:5000
-- selected
>> S1F13 W <L [0]>
<< S1F14
<L [2]
  <B 0x00>
  <L [2]
    <A "REFLOW-SIM">
    <A "1.0">
  >
>
.
>> S1F1 W
<< S1F2 …
>> S1F11 W <L [0]>
<< S1F12 …          the status variables: ID, name, units
>> S1F21 W <L [0]>
<< S1F22 …          the data variables
>> S1F23 W <L [0]>
<< S1F24 …          the events, and the variables each one offers
>> S1F3 W <L [0]>
<< S1F4 …           the current value of every status variable
-- linktest round trip …
-- listening; Ctrl-C to stop
```

How to read it:

- `S1F13 W` is **stream 1, function 13**, with the **W**ait bit: a request that expects a
  reply. Odd functions are requests (primaries), the next even function is the reply.
- `S1F13` is *Establish Communications*. The tool answered `S1F14` with COMMACK `<B 0x00>`:
  0 means accepted.
- `S1F11`/`S1F12` and `S1F23`/`S1F24` list what the tool has. On a real tool this output is
  the most useful thing you will collect on site: it gives every ID you can use.

The first terminal shows the same messages from the tool's side (`<< S1F13 W …`). Stop the
probe with Ctrl-C.

## Step 4: run a GEM host

```bash
cargo run -p secs-gem --example gem_host -- 127.0.0.1:5000 \
    --report 100:3001,1001 --link 5001:100 --alarms --control 1099
```

The options are GEM configuration:

| Option | GEM meaning | Message |
| ------ | ----------- | ------- |
| `--report 100:3001,1001` | define report 100, holding variables 3001 (`LotId`) and 1001 (`Temp`) | S2F33 |
| `--link 5001:100` | send report 100 whenever event 5001 (`LotStarted`) happens | S2F35, then S2F37 to enable the event |
| `--alarms` | enable every alarm | S5F3 |
| `--control 1099` | read the control state from variable 1099 | S1F3 |

You see the initialization, one line per step with the tool's acknowledge code:

```text
== initialized: REFLOW-SIM 1.0 (after 1 S1F13)
   S2F37 disable all events     ERACK 0 (accepted)
   S2F33 delete all reports     DRACK 0 (accepted)
   S2F33 define reports         DRACK 0 (accepted)
   S2F35 link events            LRACK 0 (accepted)
   S2F37 enable linked events   ERACK 0 (accepted)
   S5F3 enable all alarms       ACKC5 0 (accepted)
   control state: on-line/remote
```

then, every 5 seconds, an event report, and every 15 seconds an alarm:

```text
== event CEID 5001 (DATAID 1)
   RPTID 100 VID 3001 = <A "LOT-0001">
   RPTID 100 VID 1001 = <F4 239>
== alarm 7001 SET (category 4): Overheat
```

## What happened

This is the whole idea of GEM:

1. **Once**, at connection, the host tells the tool which values it wants and with which
   event: *define report 100 = {3001, 1001}*, *link report 100 to event 5001*, *enable event
   5001*.
2. **From then on**, the tool pushes those values to the host whenever the event happens:
   S6F11 *event report*, which the host acknowledges with S6F12. The host never polls.
3. Alarms work the same way: enabled once (S5F3), then pushed (S5F1, acknowledged with S5F2).

The `secs-gem` crate did all of that: the connection, the Select, S1F13, the five configuration
steps, the acknowledgements, and decoding S6F11 so each value is named by its VID. If you
stop the simulated tool and start it again, the host reconnects and redoes the
initialization by itself.

## Next

[Tutorial 2](02-messages.md) starts writing code, from the bottom: what a SECS-II message
is, and how `secs2` builds, encodes and prints one.
