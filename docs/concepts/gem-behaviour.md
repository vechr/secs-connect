# GEM behaviour

How the `secs-gem` crate behaves as a SEMI E30 host: the state models, what it does at every
connection, what it answers on its own, how it handles refusals, and how real equipment
differs from the standard. The API is in [`crates/secs-gem/README.md`](../../crates/secs-gem/README.md);
every message is in the [GEM messages reference](../reference/gem-messages.md).

## The host and the equipment

GEM (Generic Equipment Model) defines what a tool does and how a host controls it, on top
of SECS-II messages. The equipment owns the data: **variables** (status variables SVID, data
variables DVID, constants ECID), **collection events** (CEID: things that happen), and
**alarms** (ALID). The host decides **what it wants to hear**: it groups variables into
**reports** (RPTID), **links** reports to events, and **enables** events and alarms. From
then on the equipment pushes data when events happen.

## Communication state

```text
            S1F13/S1F14 with COMMACK 0, either direction
 NOT COMMUNICATING ─────────────────────────────────────▶ COMMUNICATING
        ▲                                                       │
        └──────────────── connection lost / closed ─────────────┘
```

- The host sends S1F13 as soon as the transport is ready: HSMS selected, or the SECS-I line
  open. It repeats it every `establish_retry` (10 s, E30's EstablishCommunicationsTimeout)
  until it gets COMMACK 0.
- When the equipment sends its own S1F13, the host answers COMMACK 0 and is communicating at
  once.
- For equipment without S1F13, `GemConfig::establish = Establish::S1f1` sends S1F1 instead and
  is communicating at the first S1F2.
- GEM equipment answers little else before communications are established: an S1F1 before
  S1F13 often goes unanswered.

`host.comm_state()`, `comm_state_changes()`, `wait_communicating()` and the
`Communicating`/`NotCommunicating` events follow this state.

## Control state

E30 equipment reports its control state in a status variable, ControlState:

| Value | State | The host may |
| ----- | ----- | ------------ |
| 1 | off-line / equipment off-line | nothing; the operator must put it on-line |
| 2 | off-line / attempt on-line | |
| 3 | off-line / host off-line | S1F17 to request on-line |
| 4 | on-line / local | read; remote commands are usually refused (HCACK 2) |
| 5 | on-line / remote | everything, including remote commands |

Off-line equipment answers most primaries with an abort (`SxF0`), which the host reports as
`Error::Aborted`. The SVID differs per tool: set `control_state_svid` from the GEM manual and
the host reads it at initialization and with `host.control_state(None)`.

## Initialization

At every connection, after communications are established:

| # | Step | Message | When |
| - | ---- | ------- | ---- |
| 1 | request on-line | S1F17 | `init.request_online` |
| 2 | set the clock | S2F31 with `config.clock` | `init.set_time` |
| 3 | disable all events | S2F37 `<BOOLEAN FALSE> <L [0]>` | reports or links configured, `init.define_reports` |
| 4 | delete all reports | S2F33 `<L [2] DATAID <L [0]>>` | same |
| 5 | define reports | S2F33 | `config.reports` not empty |
| 6 | link events | S2F35 | `config.links` not empty |
| 7 | enable linked events | S2F37 with the linked CEIDs | step 6 accepted |
| 8 | enable alarms | S5F3 with a zero-length ALID, or one by one | `init.enable_alarms` |
| 9 | read the control state | S1F3 | `control_state_svid` set |

Each step's outcome (its acknowledge code, or why it failed) is recorded in the
`InitReport` of `GemEvent::Initialized`. A refused step does not stop the sequence; a lost
connection does (and the sequence restarts at the next connection).

Steps 3 and 4 make the sequence **idempotent**: whatever the tool held before (an earlier
run, another program), it ends configured exactly as `GemConfig` says.

## What the host answers by itself

| The equipment sends | The host answers | Then reports |
| ------------------- | ---------------- | ------------ |
| S1F1 | S1F2 `<L [0]>` | — |
| S1F13 | S1F14 COMMACK 0 | `Communicating` |
| S2F17 date and time request | S2F18 with `config.clock` | — |
| S5F1 alarm | S5F2 ACKC5 0 (1 if malformed) | `Alarm` |
| S6F1 trace data | S6F2 ACKC6 0 (1 if malformed) | `Trace` |
| S6F5 multi-block inquire | S6F6 GRANT6 0 | — |
| S6F11 event report | S6F12 ACKC6 0 (1 if malformed) | `Collection`, values named by the report registry |
| S6F13 annotated event report | S6F14 ACKC6 0 (1 if malformed) | `Collection`, values named by their own VIDs |
| S10F1 terminal text | S10F2 ACKC10 0 | `Terminal` |
| S9Fx | — (stream 9 needs no answer) | `EquipmentError`; a request it names fails at once |
| anything else | `SxF0` (with `Unhandled::Forward`: nothing) | `Unhandled`, for the application to answer |

Replies are sent only when the equipment set the W-bit.

## Event report decoding

S6F11 carries values only. The host names them with the **report registry**, which holds:

1. reports built into the equipment per event (`predefined_event_reports`), looked up by
   (CEID, RPTID);
2. the reports the host defined (`config.reports`, `define_reports`), by RPTID;
3. reports built into the equipment with unique RPTIDs (`predefined_reports`).

The first that matches wins. A report found nowhere, or whose value count differs from its
definition, keeps its values with `vids: None`. S6F13 needs no registry: each value comes
with its VID.

## Stream 9

Equipment that cannot handle a message sends a stream 9 error **instead of** the reply:

| | Meaning | Carries |
| - | ------- | ------- |
| S9F1 | unrecognized device ID | MHEAD: the refused message's 10-byte header |
| S9F3 | unrecognized stream | MHEAD |
| S9F5 | unrecognized function | MHEAD |
| S9F7 | illegal data | MHEAD |
| S9F9 | transaction timer timeout: the host did not answer in time | SHEAD: the equipment's own primary |
| S9F11 | data too long | MHEAD |
| S9F13 | conversation timeout | `<L [2] MEXP EDID>` |

The transport (`hsms` or `secs1`) matches an MHEAD to the open transaction it names (same
system bytes, stream and function) and fails that request at once with `Refused(S9Error)`,
instead of letting it wait for T3. S9F9 and S9F13 name no transaction of the host. Every S9
also arrives as `GemEvent::EquipmentError`.

## Multi-block inquire

E5 lets equipment require permission before a long message: S2F39/S2F40 before stream 2
setups, S6F5/S6F6 before long data. The host always grants S6F5. With
`config.multi_block_inquire`, it asks with S2F39 before S2F15, S2F33, S2F35, S2F45 and S2F49
longer than one SECS-I block (244 bytes), and sends only on GRANT 0.

## How real equipment differs

Observed against an independent open-source GEM equipment implementation, and common in
the field. The host follows E5; where equipment departs from it:

| Situation | E5 | Observed | Host behaviour |
| --------- | -- | -------- | -------------- |
| S5F3 with a zero-length ALID | "all alarms" | aborted | `enable_all_alarms` falls back to S5F5, then one S5F3 per alarm |
| S5F5 body | one ALID vector | expects a list; the message is dropped | T3, or S9F7 from stricter equipment |
| S2F31 | defined | not implemented, dropped | the step records the timeout |
| S1F21 / S1F23 | defined | S9F5 | fails at once with `Refused(UnrecognizedFunction)` |
| S5F1 W-bit | optional | sent without it, yet S5F2 awaited | no S5F2 is sent without the W-bit |
| S2F17 | defined | not answered | T3 |
| SECS-I contention | the master waits for EOT | any character taken as EOT | the host follows E4; avoid simultaneous sends with such a tool |

Other variation the configuration covers:

- **ID widths**: CEIDs as `U2`, VIDs as `U4`, text CEIDs: `IdFormats`. Parsing accepts any
  width.
- **Built-in reports**, unique or per event: `predefined_reports`,
  `predefined_event_reports`.
- **No S1F13**: `Establish::S1f1`.
- **System bytes not echoed** in replies: `hsms::Quirks::match_replies_by_order`.
- **R-bit** set in HSMS session IDs by SECS-I converters: accepted, echoed in replies.
- **Remote commands while on-line/local**: HCACK 2; check the control state first.
