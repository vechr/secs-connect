# GEM messages

Every SECS-II message the `secs-gem` host sends or handles, the format of each data item it
writes, and every acknowledge code with its meaning. Behaviour around these messages is in
[GEM behaviour](../concepts/gem-behaviour.md); the simulated equipment's side is in
[testkit messages](testkit-messages.md).

- [Messages](#messages): [stream 1](#stream-1-equipment-status), [2](#stream-2-equipment-control),
  [5](#stream-5-alarms), [6](#stream-6-data-collection), [7](#stream-7-process-programs),
  [9](#stream-9-errors), [10](#stream-10-terminal-services)
- [Data item formats](#data-item-formats)
- [Acknowledge codes](#acknowledge-codes)

Notation: SML; `…` repeats the element before it; H→E host to equipment, E→H equipment to
host. The builders and parsers are in `secs_gem::messages::{s1, s2, s5, s6, s7, s9, s10}`.

## Messages

### Stream 1: equipment status

| Message | Dir | Body | Reply | `GemHost` |
| ------- | --- | ---- | ----- | --------- |
| S1F1 W | both | — | S1F2 `<L [2] MDLN SOFTREV>` (host's answer: `<L [0]>`) | `are_you_there` |
| S1F3 W | H→E | `<L SVID…>`; empty: all | S1F4 `<L SV…>` | `status_values`, `control_state` |
| S1F11 W | H→E | `<L SVID…>` | S1F12 `<L <L [3] SVID SVNAME UNITS>…>` | `status_variable_names` |
| S1F13 W | both | host: `<L [0]>`; equipment: `<L [2] MDLN SOFTREV>` | S1F14 `<L [2] COMMACK <L [0 or 2] MDLN SOFTREV>>` | `establish_communications`; answered |
| S1F15 W | H→E | — | S1F16 OFLACK | `request_offline` |
| S1F17 W | H→E | — | S1F18 ONLACK | `request_online` |
| S1F21 W | H→E | `<L VID…>` | S1F22 `<L <L [3] VID DVVALNAME UNITS>…>` | `data_variable_names` |
| S1F23 W | H→E | `<L CEID…>` | S1F24 `<L <L [3] CEID CENAME <L VID…>>…>` | `event_names` |

### Stream 2: equipment control

| Message | Dir | Body | Reply | `GemHost` |
| ------- | --- | ---- | ----- | --------- |
| S2F13 W | H→E | `<L ECID…>` | S2F14 `<L ECV…>` | `equipment_constants` |
| S2F15 W | H→E | `<L <L [2] ECID ECV>…>` | S2F16 EAC | `set_equipment_constants` |
| S2F17 W | both | — | S2F18 TIME | `date_time`; answered with `config.clock` |
| S2F21 W | H→E | RCMD | S2F22 CMDA | `remote_command` |
| S2F23 W | H→E | `<L [5] TRID DSPER TOTSMP REPGSZ <L SVID…>>`; TOTSMP 0 stops | S2F24 TIAACK | `start_trace`, `stop_trace` |
| S2F25 W | H→E | ABS | S2F26 ABS (the same bytes) | `loopback` |
| S2F29 W | H→E | `<L ECID…>` | S2F30 `<L <L [6] ECID ECNAME ECMIN ECMAX ECDEF UNITS>…>` | `equipment_constant_names` |
| S2F31 W | H→E | TIME | S2F32 TIACK | `set_date_time` |
| S2F33 W | H→E | `<L [2] DATAID <L <L [2] RPTID <L VID…>>…>>`; empty list: delete all; no VIDs: delete that report | S2F34 DRACK | `define_reports`, `delete_all_reports` |
| S2F35 W | H→E | `<L [2] DATAID <L <L [2] CEID <L RPTID…>>…>>`; no RPTIDs: unlink | S2F36 LRACK | `link_events` |
| S2F37 W | H→E | `<L [2] CEED <L CEID…>>`; empty: all events | S2F38 ERACK | `enable_events` |
| S2F39 W | H→E | `<L [2] DATAID DATALENGTH>` | S2F40 GRANT | `multi_block_inquire` |
| S2F41 W | H→E | `<L [2] RCMD <L <L [2] CPNAME CPVAL>…>>` | S2F42 `<L [2] HCACK <L <L [2] CPNAME CPACK>…>>` | `host_command` |
| S2F43 W | H→E | `<L <L [2] STRID <L FCNID…>>…>`; empty: spool nothing | S2F44 `<L [2] RSPACK <L <L [3] STRID STRACK <L FCNID…>>…>>` | `reset_spooling` |
| S2F45 W | H→E | `<L [2] DATAID <L <L [2] VID <L <L [2] LIMITID <L [0 or 2] UPPERDB LOWERDB>>…>>…>>` | S2F46 `<L [2] VLAACK <L <L [3] VID LVACK <L [0 or 2] LIMITID LIMITACK>>…>>` | `define_variable_limits` |
| S2F47 W | H→E | `<L VID…>`; empty: all with limits | S2F48 `<L <L [2] VID <L [0 or 4] UNITS LIMITMIN LIMITMAX <L <L [3] LIMITID UPPERDB LOWERDB>…>>>…>` | `variable_limits` |
| S2F49 W | H→E | `<L [4] DATAID OBJSPEC RCMD <L <L [2] CPNAME CPVAL>…>>` | S2F50 (as S2F42) | `enhanced_host_command` |

### Stream 5: alarms

| Message | Dir | Body | Reply | `GemHost` |
| ------- | --- | ---- | ----- | --------- |
| S5F1 [W] | E→H | `<L [3] ALCD ALID ALTX>` | S5F2 ACKC5 | answered; `GemEvent::Alarm` |
| S5F3 W | H→E | `<L [2] ALED ALID>`; zero-length ALID: all | S5F4 ACKC5 | `enable_alarms`, `enable_all_alarms` |
| S5F5 W | H→E | ALID vector; zero-length: all | S5F6 `<L <L [3] ALCD ALID ALTX>…>` | `list_alarms` |
| S5F7 W | H→E | — | S5F8 (as S5F6): the enabled alarms | `enabled_alarms` |

ALCD: bit 8 set = alarm set; bits 1–7 the category (1 personal safety, 2 equipment safety,
3 parameter control warning, 4 parameter control error, 5 irrecoverable error, 6 equipment
status warning, 7 attention flags, 8 data integrity). ALED: `0x80` enable, `0` disable.

### Stream 6: data collection

| Message | Dir | Body | Reply | `GemHost` |
| ------- | --- | ---- | ----- | --------- |
| S6F1 [W] | E→H | `<L [4] TRID SMPLN STIME <L SV…>>` | S6F2 ACKC6 | answered; `GemEvent::Trace` |
| S6F5 W | E→H | `<L [2] DATAID DATALENGTH>` | S6F6 GRANT6 | answered with 0 |
| S6F11 [W] | E→H | `<L [3] DATAID CEID <L <L [2] RPTID <L V…>>…>>` | S6F12 ACKC6 | answered; `GemEvent::Collection` |
| S6F13 [W] | E→H | `<L [3] DATAID CEID <L <L [2] RPTID <L <L [2] VID V>…>>…>>` | S6F14 ACKC6 | answered; `GemEvent::Collection` |
| S6F15 W | H→E | CEID | S6F16 (as S6F11) | `request_event_report` |
| S6F17 W | H→E | CEID | S6F18 (as S6F13) | `request_annotated_event_report` |
| S6F19 W | H→E | RPTID | S6F20 `<L V…>` | `request_report` |
| S6F21 W | H→E | RPTID | S6F22 `<L <L [2] VID V>…>` | `request_annotated_report` |
| S6F23 W | H→E | RSDC: 0 transmit, 1 purge | S6F24 RSDA | `request_spooled_data` |

### Stream 7: process programs

| Message | Dir | Body | Reply | `GemHost` |
| ------- | --- | ---- | ----- | --------- |
| S7F1 W | H→E | `<L [2] PPID LENGTH>` | S7F2 PPGNT | `process_program_inquire` |
| S7F3 W | H→E | `<L [2] PPID PPBODY>` | S7F4 ACKC7 | `send_process_program` |
| S7F5 W | H→E | PPID | S7F6 `<L [2] PPID PPBODY>`, or `<L [0]>` if denied | `request_process_program` |
| S7F17 W | H→E | `<L PPID…>`; empty: all | S7F18 ACKC7 | `delete_process_programs` |
| S7F19 W | H→E | — | S7F20 `<L PPID…>` | `process_program_list` |

### Stream 9: errors

| Message | Body | Meaning |
| ------- | ---- | ------- |
| S9F1 | MHEAD (10 bytes) | unrecognized device ID |
| S9F3 | MHEAD | unrecognized stream |
| S9F5 | MHEAD | unrecognized function |
| S9F7 | MHEAD | illegal data |
| S9F9 | SHEAD | transaction timer timeout |
| S9F11 | MHEAD | data too long |
| S9F13 | `<L [2] MEXP EDID>` | conversation timeout |

All arrive as `GemEvent::EquipmentError`; a request named by an MHEAD fails with `Refused`.

### Stream 10: terminal services

| Message | Dir | Body | Reply | `GemHost` |
| ------- | --- | ---- | ----- | --------- |
| S10F1 [W] | E→H | `<L [2] TID TEXT>` | S10F2 ACKC10 | answered; `GemEvent::Terminal` |
| S10F3 W | H→E | `<L [2] TID TEXT>` | S10F4 ACKC10 | `terminal_display` |
| S10F5 W | H→E | `<L [2] TID <L TEXT…>>` | S10F6 ACKC10 | `terminal_display_lines` |

## Data item formats

What the host **sends**. What it **receives** is read leniently: any integer width for IDs
and codes, `B` or `U1` for codes, `A` or `J` for text.

| Data item | Sent as |
| --------- | ------- |
| DATAID, CEID, RPTID, VID/SVID/DVID, ECID, ALID, TRID | `config.ids` per kind (`U4` by default; `A` for text IDs) |
| ECV, CPVAL, UPPERDB, LOWERDB, PPBODY | as given (any `Item`) |
| RCMD, CPNAME | as given; `&str` becomes `A` |
| TIME, DSPER, PPID, OBJSPEC, TEXT | `A` |
| ALED, TID, LIMITID, acknowledge codes in replies | `B`, one byte |
| CEED | `BOOLEAN` |
| TOTSMP, REPGSZ, DATALENGTH, LENGTH | `U4` |
| STRID, FCNID, RSDC | `U1` |
| ABS | `B` |

TIME and DSPER formats:

| Item | Format |
| ---- | ------ |
| TIME, 12 characters | `YYMMDDhhmmss` (E5 TimeFormat 0) |
| TIME, 16 characters | `YYYYMMDDhhmmsscc`, hundredths of a second (TimeFormat 1); the default of `config.clock` |
| DSPER | `hhmmss`, or `hhmmsscc` when the period has hundredths |

## Acknowledge codes

Every refusal is an `Ack { kind, code }`. `is_ok()` is code 0; `is_accepted()` adds the codes
that mean "will do" (marked ✓ below); `Display` writes `KIND code (meaning)`. Code 0 is
"accepted" for every kind except the per-item error codes CPACK, STRACK, LVACK and LIMITACK,
which come only with an objection.

| Kind | Message | Codes |
| ---- | ------- | ----- |
| COMMACK | S1F14 | 1 denied, try again |
| OFLACK | S1F16 | — |
| ONLACK | S1F18 | 1 online not allowed; 2 equipment already online ✓ |
| EAC | S2F16 | 1 at least one constant does not exist; 2 busy; 3 at least one constant out of range |
| CMDA | S2F22 | 1 command does not exist; 2 cannot perform now |
| TIAACK | S2F24 | 1 too many SVIDs; 2 no more traces allowed; 3 invalid period; 4 unknown SVID; 5 bad REPGSZ |
| TIACK | S2F32 | 1 not done |
| DRACK | S2F34 | 1 insufficient space; 2 invalid format; 3 at least one RPTID already defined; 4 at least one VID does not exist |
| LRACK | S2F36 | 1 insufficient space; 2 invalid format; 3 at least one CEID link already defined; 4 at least one CEID does not exist; 5 at least one RPTID does not exist |
| ERACK | S2F38 | 1 at least one CEID does not exist |
| GRANT | S2F40 | 1 busy, try again; 2 no space available; 3 duplicate DATAID |
| HCACK | S2F42, S2F50 | 1 invalid command; 2 cannot perform now; 3 at least one parameter is invalid; 4 acknowledged, will be performed later ✓; 5 rejected, already in the desired condition; 6 no such object exists |
| CPACK | S2F42, S2F50 | 1 parameter name does not exist; 2 illegal value; 3 illegal format |
| RSPACK | S2F44 | 1 spooling setup rejected |
| STRACK | S2F44 | 1 spooling not allowed for the stream; 2 stream unknown; 3 unknown function for the stream; 4 secondary function given |
| VLAACK | S2F46 | 1 limit attribute definition error; 2 cannot perform now |
| LVACK | S2F46 | 1 variable does not exist; 2 variable has no limits capability; 3 variable repeated; 4 limit value error, see LIMITACK |
| LIMITACK | S2F46 | 1 LIMITID does not exist; 2 LIMITID repeated; 3 UPPERDB above LIMITMAX; 4 LOWERDB below LIMITMIN; 5 UPPERDB below LOWERDB; 6 illegal format; 7 ASCII value not numeric; 8 duplicate limit definition |
| ACKC5 | S5F2, S5F4 | any non-zero: error |
| ACKC6 | S6F2, S6F12, S6F14 | any non-zero: error |
| GRANT6 | S6F6 | 1 busy, try again; 2 not interested |
| RSDA | S6F24 | 1 busy, try later; 2 spooled data does not exist |
| PPGNT | S7F2 | 1 already have; 2 no space; 3 invalid PPID; 4 busy, try later; 5 will not accept |
| ACKC7 | S7F4, S7F18 | 1 permission not granted; 2 length error; 3 matrix overflow; 4 PPID not found; 5 mode unsupported; 6 will be performed later ✓ |
| ACKC10 | S10F2, S10F4, S10F6 | 1 message will not be displayed; 2 terminal not available |

These meanings are what `Ack`'s `Display` prints:

```rust
use secs_gem::{Ack, AckKind};

let ack = |kind, code| Ack { kind, code };
assert_eq!(ack(AckKind::Drack, 4).to_string(), "DRACK 4 (denied: at least one VID does not exist)");
assert_eq!(ack(AckKind::Lrack, 5).meaning(), "denied: at least one RPTID does not exist");
assert_eq!(ack(AckKind::Tiaack, 5).meaning(), "bad REPGSZ");
assert_eq!(ack(AckKind::Limitack, 5).meaning(), "UPPERDB below LOWERDB");
assert!(ack(AckKind::Hcack, 4).is_accepted() && !ack(AckKind::Hcack, 4).is_ok());
assert!(ack(AckKind::Onlack, 2).is_accepted());
assert!(!ack(AckKind::Cpack, 0).is_ok());
```
