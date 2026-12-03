# GEM host behaviour

How the `gem` crate behaves as a SEMI E30 host, the E5 messages it uses, and what real
equipment does differently. The API is in [`crates/gem/README.md`](../crates/gem/README.md).

## Communication state (E30)

```text
            S1F13/S1F14 with COMMACK 0, either direction
 NOT COMMUNICATING ─────────────────────────────────────▶ COMMUNICATING
        ▲                                                       │
        └──────────────── connection lost / closed ─────────────┘
```

The host sends S1F13 right after HSMS is selected (over SECS-I: as soon as the line opens)
and repeats it every `establish_retry` (with `GemConfig::establish = Establish::S1f1`, for
equipment that does not implement S1F13, it sends S1F1 instead and is communicating at the
first S1F2)
until it gets COMMACK 0 (E30's EstablishCommunicationsTimeout). When the equipment sends its
own S1F13, the host answers COMMACK 0 and is communicating at once. GEM equipment answers
little else before this: an S1F1 before S1F13 often goes unanswered.

## Control state

E30 equipment reports its control state in a status variable, ControlState:

| Value | State | Host may |
| ----- | ----- | -------- |
| 1 | off-line / equipment off-line | nothing; S1F17 to ask for on-line |
| 2 | off-line / attempt on-line | |
| 3 | off-line / host off-line | |
| 4 | on-line / local | read; remote commands are usually refused (HCACK 2) |
| 5 | on-line / remote | everything, including S2F41 |

Off-line equipment answers most primaries with an abort (`SxF0`) — `Error::Aborted`.
The SVID differs per tool; set `control_state_svid` from its GEM manual.

## Messages

| Message | Direction | Body | Reply |
| ------- | --------- | ---- | ----- |
| S1F1 W | H→E | — | S1F2 `<L [2] MDLN SOFTREV>` |
| S1F3 W | H→E | `<L SVID…>` (empty: all) | S1F4 `<L SV…>` |
| S1F11 W | H→E | `<L SVID…>` | S1F12 `<L <L [3] SVID SVNAME UNITS>…>` |
| S1F13 W | both | host: `<L [0]>`; equipment: `<L [2] MDLN SOFTREV>` | S1F14 `<L [2] COMMACK <L …>>` |
| S1F15 / S1F17 W | H→E | — | S1F16 OFLACK / S1F18 ONLACK |
| S1F21 W | H→E | `<L VID…>` | S1F22 `<L <L [3] VID DVVALNAME UNITS>…>` |
| S1F23 W | H→E | `<L CEID…>` | S1F24 `<L <L [3] CEID CENAME <L VID…>>…>` |
| S2F13 W | H→E | `<L ECID…>` | S2F14 `<L ECV…>` |
| S2F15 W | H→E | `<L <L [2] ECID ECV>…>` | S2F16 EAC |
| S2F17 W | both | — | S2F18 TIME; the host answers with `GemConfig::clock` |
| S2F21 W | H→E | RCMD | S2F22 CMDA |
| S2F23 W | H→E | `<L [5] TRID DSPER TOTSMP REPGSZ <L SVID…>>`; DSPER `hhmmss` or `hhmmsscc`; TOTSMP 0 stops | S2F24 TIAACK |
| S2F25 W | H→E | ABS (bytes) | S2F26 ABS (the same bytes) |
| S2F29 W | H→E | `<L ECID…>` | S2F30 `<L <L [6] ECID ECNAME ECMIN ECMAX ECDEF UNITS>…>` |
| S2F31 W | H→E | TIME | S2F32 TIACK |
| S2F33 W | H→E | `<L [2] DATAID <L <L [2] RPTID <L VID…>>…>>`; empty list: delete all | S2F34 DRACK |
| S2F35 W | H→E | `<L [2] DATAID <L <L [2] CEID <L RPTID…>>…>>`; empty RPTIDs: unlink | S2F36 LRACK |
| S2F37 W | H→E | `<L [2] CEED <L CEID…>>`; empty: all events | S2F38 ERACK |
| S2F39 W | H→E | `<L [2] DATAID DATALENGTH>` | S2F40 GRANT |
| S2F41 W | H→E | `<L [2] RCMD <L <L [2] CPNAME CPVAL>…>>` | S2F42 `<L [2] HCACK <L <L [2] CPNAME CPACK>…>>` |
| S2F43 W | H→E | `<L <L [2] STRID <L FCNID…>>…>`; empty: spool nothing | S2F44 `<L [2] RSPACK <L <L [3] STRID STRACK <L FCNID…>>…>>` |
| S2F45 W | H→E | `<L [2] DATAID <L <L [2] VID <L <L [2] LIMITID <L [0 or 2] UPPERDB LOWERDB>>…>>…>>` | S2F46 `<L [2] VLAACK <L <L [3] VID LVACK <L [0 or 2] LIMITID LIMITACK>>…>>` |
| S2F47 W | H→E | `<L VID…>` | S2F48 `<L <L [2] VID <L [0 or 4] UNITS LIMITMIN LIMITMAX <L <L [3] LIMITID UPPERDB LOWERDB>…>>>…>` |
| S2F49 W | H→E | `<L [4] DATAID OBJSPEC RCMD <L <L [2] CPNAME CPVAL>…>>` | S2F50 (as S2F42) |
| S5F1 [W] | E→H | `<L [3] ALCD ALID ALTX>` | S5F2 ACKC5 |
| S5F3 W | H→E | `<L [2] ALED ALID>`; zero-length ALID: all alarms | S5F4 ACKC5 |
| S5F5 W | H→E | ALID vector; zero-length: all | S5F6 `<L <L [3] ALCD ALID ALTX>…>` |
| S5F7 W | H→E | — | S5F8 (as S5F6): the enabled alarms |
| S6F1 [W] | E→H | `<L [4] TRID SMPLN STIME <L SV…>>` | S6F2 ACKC6 |
| S6F5 W | E→H | `<L [2] DATAID DATALENGTH>` | S6F6 GRANT6; the host always grants |
| S6F11 [W] | E→H | `<L [3] DATAID CEID <L <L [2] RPTID <L V…>>…>>` | S6F12 ACKC6 |
| S6F13 [W] | E→H | `<L [3] DATAID CEID <L <L [2] RPTID <L <L [2] VID V>…>>…>>` | S6F14 ACKC6 |
| S6F15 W | H→E | CEID | S6F16 (as S6F11) |
| S6F17 W | H→E | CEID | S6F18 (as S6F13) |
| S6F19 W | H→E | RPTID | S6F20 `<L V…>` |
| S6F21 W | H→E | RPTID | S6F22 `<L <L [2] VID V>…>` |
| S6F23 W | H→E | RSDC: 0 send the spooled data, 1 purge it | S6F24 RSDA |
| S7F1 W | H→E | `<L [2] PPID LENGTH>` | S7F2 PPGNT |
| S7F3 W | H→E | `<L [2] PPID PPBODY>` | S7F4 ACKC7 |
| S7F5 W | H→E | PPID | S7F6 `<L [2] PPID PPBODY>`, or `<L [0]>` if denied |
| S7F17 W | H→E | `<L PPID…>` | S7F18 ACKC7 |
| S7F19 W | H→E | — | S7F20 `<L PPID…>` |
| S9Fx | E→H | MHEAD (10 bytes) / SHEAD; S9F13 `<L [2] MEXP EDID>` | — |
| S10F1 [W] | E→H | `<L [2] TID TEXT>` | S10F2 ACKC10 |
| S10F3 W | H→E | `<L [2] TID TEXT>` | S10F4 ACKC10 |
| S10F5 W | H→E | `<L [2] TID <L TEXT…>>` | S10F6 ACKC10 |

TOTSMP, REPGSZ and DATALENGTH are sent as `U4`; STRID, FCNID and RSDC as `U1`; LIMITID as
`B`. TRID follows `IdFormats::trid`. With `GemConfig::multi_block_inquire`, S2F15, S2F33,
S2F35, S2F45 and S2F49 longer than one SECS-I block (244 bytes) are preceded by S2F39 and
sent only on GRANT 0; otherwise the call fails with `Error::NotGranted`.

ALCD: bit 8 set = alarm set; bits 1–7 the category (1 personal safety, 2 equipment safety,
3 parameter control warning, 4 parameter control error, 5 irrecoverable error, 6 equipment
status warning, 7 attention flags, 8 data integrity). ALED: `0x80` enable, `0` disable.

## Stream 9

Equipment that cannot handle a message sends a stream 9 error **instead of** the reply:

| | Meaning | Carries |
| - | ------- | ------- |
| S9F1 | unrecognized device id | MHEAD: the refused message's 10-byte HSMS header |
| S9F3 | unrecognized stream | MHEAD |
| S9F5 | unrecognized function | MHEAD |
| S9F7 | illegal data | MHEAD |
| S9F9 | transaction timer timeout: the host did not answer the equipment in time | SHEAD: the equipment's own primary |
| S9F11 | data too long | MHEAD |
| S9F13 | conversation timeout | `<L [2] MEXP EDID>` |

`hsms` matches an MHEAD to the open transaction it names (same system bytes, stream and
function) and fails that request at once with `Refused(S9Error)`, instead of letting it wait
for T3. S9F9 and S9F13 name no transaction of the host's. Every S9 also arrives as
`GemEvent::EquipmentError`.

## Interoperability notes

Observed against an independent open-source GEM equipment implementation during testing. The
host follows E5; where an implementation departs from it, this is what to expect:

| Situation | E5 | Observed | Host behaviour |
| --------- | -- | -------- | -------------- |
| S5F3 with a zero-length ALID | "all alarms" | aborted | `enable_all_alarms` falls back to S5F5 + one S5F3 per alarm |
| S5F5 body | one ALID vector | expects a list; the message is dropped | T3, or S9F7 from stricter equipment |
| S2F31 | defined | not implemented, dropped | the step records T3 |
| S1F21 / S1F23 | defined | S9F5 | fails at once with `Refused(UnrecognizedFunction)` |
| S5F1 W-bit | optional | sent without it, yet an S5F2 is awaited | the host sends no S5F2 without the W-bit |
| S2F17 | defined | not answered | T3 |

The same library acting as a **host**, against `testkit`'s simulated equipment, decodes every
reply of streams 1, 2, 5, 6, 7 and 10 against its own message definitions. It sends S5F3 and
S10F3 without the W-bit (E5 makes their reply optional) while still waiting for one; an
equipment that follows E5 does not reply to them, so that host waits out its T3. It has no
S2F31.

Other variation seen in real equipment, which the configuration covers:

- **ID widths**: CEIDs as `U2`, VIDs as `U4`, text CEIDs — `IdFormats`. Parsing accepts any
  width.
- **System bytes not echoed** in replies — `hsms::Quirks::match_replies_by_order`.
- **R-bit** set in session ids by SECS-I converters — accepted, echoed in replies.
- **Remote commands** while on-line/local — HCACK 2 ("cannot perform now"); check the control
  state first.

## Testing a host without equipment

[`testkit`](../crates/testkit) is the other end of the wire: a simulated equipment with the
GEM model of its own (variables, reports, links, enables, alarms, constants, remote commands,
process programs, control state), scripts per message, and the faults real tools produce
(no reply, late reply, `SxF0`, every S9, Reject.req, malformed bodies, dropped connections,
refused select, unanswered linktest). `crates/testkit/tests/gem_host.rs` runs this crate's
host against it end to end.
