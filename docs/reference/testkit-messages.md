# testkit: supported messages

Every SECS-II message the simulated equipment of [`secs-testkit`](../../crates/secs-testkit) understands,
with the request, the reply, and what the GEM model does. This is the built-in behaviour
(`Response::Default`); any message can be answered differently with `Equipment::once` or
`EquipmentBuilder::on`.

Notation: SML as in [`secs2`](../../crates/secs2). `ID` is an ID in the equipment's format
(`EquipmentBuilder::id_format`, `U4` by default); IDs from the host are accepted in any
integer width or as text, and a list of IDs either as `<L <U4 1> <U4 2>>` or as one vector
`<U4 1 2>`. "All" means the list may be empty to ask for everything.

- [Host → equipment](#host--equipment): stream [1](#stream-1-equipment-status),
  [2](#stream-2-equipment-control), [5](#stream-5-alarms), [6](#stream-6-data-collection),
  [7](#stream-7-process-programs), [10](#stream-10-terminal-services)
- [Equipment → host](#equipment--host)
- [Messages not handled](#messages-not-handled)
- [Conditions that apply to every message](#conditions-that-apply-to-every-message)
- [Conformance to the E5 definitions](#conformance-to-the-e5-definitions)

## Host → equipment

### Stream 1: equipment status

| Request | Reply | Behaviour |
| ------- | ----- | --------- |
| `S1F1 W` | `S1F2 <L [2] <A MDLN> <A SOFTREV>>` | identity from `EquipmentBuilder::identity` (default `SIM-EQ`, `1.0`) |
| `S1F3 W <L SVID…>` | `S1F4 <L SV…>` | current values in request order; empty list: every status variable, then the ControlState SV; an unknown SVID gets `<L [0]>` |
| `S1F11 W <L SVID…>` | `S1F12 <L <L [3] SVID <A SVNAME> <A UNITS>>…>` | names and units; empty list: all; unknown SVID: empty name and units |
| `S1F13 W <L [0]>` | `S1F14 <L [2] <B COMMACK> <L [2] MDLN SOFTREV>>` | COMMACK 0; the equipment is now communicating (`state().communicating`) |
| `S1F15 W` | `S1F16 <B OFLACK>` | OFLACK 0; control state becomes off-line/host off-line |
| `S1F17 W` | `S1F18 <B ONLACK>` | 0 and back on-line (local or remote, as before); 1 when off-line/equipment off-line; 2 when already on-line |
| `S1F21 W <L VID…>` | `S1F22 <L <L [3] VID <A DVVALNAME> <A UNITS>>…>` | data variables; empty list: all |
| `S1F23 W <L CEID…>` | `S1F24 <L <L [3] CEID <A CENAME> <L VID…>>…>` | events and the variables they offer; empty list: all |

### Stream 2: equipment control

| Request | Reply | Behaviour |
| ------- | ----- | --------- |
| `S2F13 W <L ECID…>` | `S2F14 <L ECV…>` | constant values; empty list: all |
| `S2F15 W <L <L [2] ECID ECV>…>` | `S2F16 <B EAC>` | 0 sets them all; 1 an unknown ECID, 3 a value outside ECMIN–ECMAX; nothing is set on an error |
| `S2F17 W` | `S2F18 <A TIME>` | the time S2F31 set, else UTC now (`YYYYMMDDhhmmsscc`) |
| `S2F21 W <A RCMD>` | `S2F22 <B CMDA>` | CMDA from `EquipmentBuilder::remote_command`, 1 for an unknown command, 2 unless on-line/remote; recorded in `state().commands` |
| `S2F23 W <L [5] TRID <A DSPER> TOTSMP REPGSZ <L SVID…>>` | `S2F24 <B TIAACK>` | starts a trace: a sample every DSPER (`hhmmss` or `hhmmsscc`), TOTSMP samples, an S6F1 every REPGSZ samples (see [below](#equipment--host)); TOTSMP 0 stops trace TRID. TIAACK 1 no SVIDs, 3 bad or zero DSPER, 4 unknown SVID, 5 REPGSZ 0 or above TOTSMP. In `state().traces` |
| `S2F25 W <B ABS…>` | `S2F26 <B ABS…>` | the same bytes back; any other format is illegal data |
| `S2F29 W <L ECID…>` | `S2F30 <L <L [6] ECID <A ECNAME> ECMIN ECMAX ECDEF <A UNITS>>…>` | constant names, ranges, defaults; empty list: all |
| `S2F31 W <A TIME>` | `S2F32 <B TIACK>` | 0 for 12 or 16 digits, kept as the clock; 1 otherwise |
| `S2F33 W <L [2] DATAID <L <L [2] RPTID <L VID…>>…>>` | `S2F34 <B DRACK>` | defines reports; a report with no VIDs is deleted with its links; an empty list deletes every report and link. DRACK 3 an RPTID already defined (or twice), 4 an unknown VID; all or nothing. In `state().reports` |
| `S2F35 W <L [2] DATAID <L <L [2] CEID <L RPTID…>>…>>` | `S2F36 <B LRACK>` | links reports to events; no RPTIDs unlinks. LRACK 3 the event already linked, 4 unknown CEID, 5 unknown RPTID; all or nothing. In `state().links` |
| `S2F37 W <L [2] <BOOLEAN CEED> <L CEID…>>` | `S2F38 <B ERACK>` | enables or disables events; empty list: all. ERACK 1 an unknown CEID. In `state().enabled_events` |
| `S2F39 W <L [2] DATAID DATALENGTH>` | `S2F40 <B GRANT>` | GRANT 0 |
| `S2F41 W <L [2] <A RCMD> <L <L [2] <A CPNAME> CPVAL>…>>` | `S2F42 <L [2] <B HCACK> <L [0]>>` | HCACK as for S2F21; recorded with its parameters |
| `S2F43 W <L <L [2] <U1 STRID> <L <U1 FCNID>…>>…>` | `S2F44 <L [2] <B RSPACK> <L <L [3] STRID <B STRACK> <L FCNID…>>…>>` | the streams (and functions; none: all) to spool. RSPACK 1 with STRACK 1 for stream 1 (never spooled), 4 for a secondary function; nothing changes then. An empty list turns spooling off. In `state().spooling` |
| `S2F45 W <L [2] DATAID <L <L [2] VID <L <L [2] <B LIMITID> <L [0 or 2] UPPERDB LOWERDB>>…>>…>>` | `S2F46 <L [2] <B VLAACK> <L <L [3] VID <B LVACK> <L [0 or 2] <B LIMITID> <B LIMITACK>>>…>>` | defines limits of variables declared with `EquipmentBuilder::variable_limits`; a limit without deadband is deleted, a variable without limits loses all. VLAACK 1 with LVACK 1 unknown VID, 2 no limit capability, 4 with LIMITACK 3 UPPERDB above LIMITMAX, 4 LOWERDB below LIMITMIN, 5 UPPERDB below LOWERDB; all or nothing. In `state().limits` |
| `S2F47 W <L VID…>` | `S2F48 <L <L [2] VID <L [0 or 4] <A UNITS> LIMITMIN LIMITMAX <L <L [3] <B LIMITID> UPPERDB LOWERDB>…>>>…>` | limit attributes; empty list: every variable with limits; a variable without limit capability gets `<L [0]>` |
| `S2F49 W <L [4] DATAID <A OBJSPEC> <A RCMD> <L <L [2] <A CPNAME> CPVAL>…>>` | `S2F50 <L [2] <B HCACK> <L [0]>>` | as S2F41; OBJSPEC is not used |

### Stream 5: alarms

| Request | Reply | Behaviour |
| ------- | ----- | --------- |
| `S5F3 W <L [2] <B ALED> ALID>` | `S5F4 <B ACKC5>` | ALED bit 8 enables, 0 disables; a zero-length ALID means every alarm; ACKC5 1 an unknown ALID. In `state().enabled_alarms` |
| `S5F5 W ALID` | `S5F6 <L <L [3] <B ALCD> ALID <A ALTX>>…>` | the alarms named (one ID or a vector); zero-length: all. ALCD carries the category and bit 8 when the alarm is set |
| `S5F7 W` | `S5F8 <L <L [3] <B ALCD> ALID <A ALTX>>…>` | the enabled alarms |

### Stream 6: data collection

| Request | Reply | Behaviour |
| ------- | ----- | --------- |
| `S6F15 W CEID` | `S6F16 <L [3] DATAID CEID <L <L [2] RPTID <L V…>>…>>` | the event's linked reports with current values, enabled or not; DATAID counts up |
| `S6F17 W CEID` | `S6F18 <L [3] DATAID CEID <L <L [2] RPTID <L <L [2] VID V>…>>…>>` | the same, annotated |
| `S6F19 W RPTID` | `S6F20 <L V…>` | a report's current values; unknown RPTID: `<L [0]>` |
| `S6F21 W RPTID` | `S6F22 <L <L [2] VID V>…>` | the same, annotated |
| `S6F23 W <U1 RSDC>` | `S6F24 <B RSDA>` | RSDC 0: RSDA 0, then the spooled messages in order; RSDC 1: RSDA 0, the spool is thrown away; RSDA 2 when nothing is spooled |

### Stream 7: process programs

| Request | Reply | Behaviour |
| ------- | ----- | --------- |
| `S7F1 W <L [2] <A PPID> LENGTH>` | `S7F2 <B PPGNT>` | PPGNT 0 |
| `S7F3 W <L [2] <A PPID> PPBODY>` | `S7F4 <B ACKC7>` | stored (replacing one with the same PPID); ACKC7 0. In `state().process_programs` |
| `S7F5 W <A PPID>` | `S7F6 <L [2] <A PPID> PPBODY>` | the program; `<L [0]>` if unknown |
| `S7F17 W <L <A PPID>…>` | `S7F18 <B ACKC7>` | deletes them; empty list: all; ACKC7 4 if one is unknown (nothing deleted) |
| `S7F19 W` | `S7F20 <L <A PPID>…>` | the programs held |

### Stream 10: terminal services

| Request | Reply | Behaviour |
| ------- | ----- | --------- |
| `S10F3 W <L [2] <B TID> <A TEXT>>` | `S10F4 <B ACKC10>` | ACKC10 0; kept in `state().terminal` |
| `S10F5 W <L [2] <B TID> <L <A TEXT>…>>` | `S10F6 <B ACKC10>` | ACKC10 0; the lines kept in `state().terminal` |

## Equipment → host

What the simulated equipment sends of its own, and what it expects back.

| Message | Sent by | Expected reply | Notes |
| ------- | ------- | -------------- | ----- |
| `S1F13 W <L [2] MDLN SOFTREV>` | `EquipmentBuilder::initiate_communication(retry)`: on every connection, again every `retry` until accepted | `S1F14 <L [2] <B COMMACK> <L [0]>>` | communicating on COMMACK 0 |
| `S5F1 W <L [3] <B ALCD> ALID <A ALTX>>` | `set_alarm(alid)`, `clear_alarm(alid)`, when the alarm is enabled; then the alarm's set or clear event | `S5F2 <B ACKC5>` | ALCD bit 8 on set |
| `S6F1 W <L [4] TRID <U4 SMPLN> <A STIME> <L SV…>>` | a running trace (S2F23), for every REPGSZ samples | `S6F2 <B ACKC6>` | SMPLN is the group's last sample; the values of every sample of the group follow one another; STIME `YYYYMMDDhhmmsscc` |
| `S6F11 W <L [3] DATAID CEID <L <L [2] RPTID <L V…>>…>>` | `trigger(ceid)`, when the event is enabled | `S6F12 <B ACKC6>` | reports linked to the event, with current values; DATAID counts up |
| `S6F13 W <L [3] DATAID CEID <L <L [2] RPTID <L <L [2] VID V>…>>…>>` | `trigger_annotated(ceid)`, when the event is enabled | `S6F14 <B ACKC6>` | the same, annotated |
| `S2F17 W` | `request_time()` | `S2F18 <A TIME>` | returns the host's TIME |
| `S10F1 W <L [2] <B TID> <A TEXT>>` | `send_terminal(tid, text)` | `S10F2 <B ACKC10>` | |
| anything | `send(message)` | as sent | waits T3 for the reply when the W-bit is set |

`trigger`, `trigger_annotated`, `set_alarm`, `clear_alarm` and `send_terminal` return a
`Delivery`: `Acknowledged(code)` with the host's acknowledge code, or, without sending,
`NotEnabled` (event or alarm not enabled), `Offline`, `NotCommunicating` (strict
communication before S1F13), or `Spooled`.

**Spooling.** When the host has asked for a stream (and function) to be spooled with S2F43,
the messages above of that stream are kept instead of sent while the host cannot be reached:
not connected, or connected but not communicating (before S1F13/S1F14). They stay in
`state().spool` until S6F23 sends (RSDC 0) or purges (RSDC 1) them. Stream 1 is never
spooled.

## Messages not handled

| Host sends | Equipment answers |
| ---------- | ----------------- |
| any other function of streams 1, 2, 5, 6, 7 or 10 | `S9F5` (unrecognized function) with the message's header |
| any other stream | `S9F3` (unrecognized stream) |
| a message above whose body is not the structure shown | `S9F7` (illegal data) |
| a reply nobody waits for | ignored |

Among others, these are not implemented: S1F5/S1F7 (formatted status), S2F1–S2F11 (service
programs), S2F19, S2F27, S2F51–S2F61, stream 3 (material), stream 4, S5F9–S5F17
(exceptions), S6F3, S6F5, S6F7, S6F9, S6F25–S6F29, S7F7–S7F15, S7F21–S7F43 (formatted and
large process programs), streams 12–18. Script them with `EquipmentBuilder::on` when a test
needs them:

```rust
use secs2::Item;
use secs_testkit::{Equipment, Response};

let builder = Equipment::builder()
    // S1F5 formatted status: SFCD 1 answered with a fixed list.
    .on(1, 5, |_| Response::reply(Item::list([Item::ascii("IDLE"), Item::u1(0)])));
```

## Conditions that apply to every message

| Condition | Effect |
| --------- | ------ |
| Off-line (control state 1, 2 or 3) | every primary but S1F13 and S1F17 gets `SxF0`; the equipment sends nothing of its own |
| `strict_communication(true)` and no S1F13/S1F14 yet | every primary but S1F13 gets `SxF0`; nothing is sent (or, with spooling on, it is spooled) |
| On-line/local | S2F21, S2F41, S2F49 get CMDA/HCACK 2 |
| A scripted response (`once`, `on`) | used instead of the model; `Response::Default` falls back to it |

The HSMS behaviour (select, linktest, separate, reject reasons, timers) is in the
[`secs-testkit` README](../../crates/secs-testkit/README.md#hsms).

## Conformance to the E5 definitions

`crates/secs-testkit/tests/conformance.rs` checks this list against a SEMI E5 message definition
file, `references/default_E005-00-1000.xsc` (third-party, not in the repository; the test
passes with a note without it). It reads each definition as a template (list nesting, element
counts, and the formats `A`, `B`, `Boolean`, `U1`; `V` stands for any format) and requires:

- every reply above to fit the definition of its SxFy, for requests that make the reply as
  full as it gets (names that exist, objections with their details);
- every message the equipment sends of its own (S6F1, S6F11, S6F13, S5F1, S10F1, S2F17) to
  fit its definition;
- every request the `secs-gem` host builds (streams 1, 2, 5, 6, 7, 10) to fit its definition.

All do, except where the file contradicts E5 itself; there the simulator and the host follow
E5 (and the EQS manual):

| Message | The file | E5 |
| ------- | -------- | -- |
| S1F13 from the host | only the equipment's form, `<L [2] MDLN SOFTREV>` | the host sends `<L [0]>` |
| S2F42 | `<L [2] HCACK <L CPNAME CPACK>>`, the `<L [2] CPNAME CPACK>` level missing | `<L [2] HCACK <L <L [2] CPNAME CPACK>…>>`; an empty list when no parameter is objected to |
| S6F16 | a CEID alone | the body of S6F11: `<L [3] DATAID CEID <L <L [2] RPTID <L V…>>…>>` |

Two choices within what E5 allows: acknowledge codes (CMDA, LIMITID in S2F48), which the file
leaves open (`V`), are sent as `B`; STIME in S6F1 is written like the clock,
`YYYYMMDDhhmmsscc` (16 characters, E5 TimeFormat 1), where the file's comment shows the
12-character `yymmddhhmmss`.

