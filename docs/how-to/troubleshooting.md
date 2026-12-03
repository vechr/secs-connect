# Troubleshooting

Find the symptom, check the likely cause, apply the fix. Organized from the bottom up: a
problem in a lower layer shows up in every layer above it, so start at the first table where
something matches.

1. [Getting a trace](#getting-a-trace)
2. [HSMS](#hsms)
3. [SECS-I](#secs-i)
4. [Communication (S1F13)](#communication-s1f13)
5. [GEM acknowledge codes](#gem-acknowledge-codes)
6. [Requests](#requests)
7. [Events and alarms](#events-and-alarms)

## Getting a trace

Most problems are obvious in a trace of every message:

```bash
RUST_LOG=hsms=trace,secs_gem=debug cargo run …      # HSMS: every frame, with its header
RUST_LOG=secs1=trace,secs_gem=debug cargo run …     # SECS-I: every block and handshake
```

The probes (`cargo run -p hsms --example probe`, `cargo run -p secs1 --example secs1_probe`)
isolate the link from your application: if the probe works and your host does not, the
problem is in the host's configuration.

## HSMS

| Symptom | Likely cause | Fix |
| ------- | ------------ | --- |
| `Disconnected { ConnectFailed("connection refused") }` every T5 | wrong port, HSMS disabled on the tool, or the tool is active too | check the tool's GEM settings; if the tool connects to the host, use `Config::passive` |
| `ConnectFailed("… within T5")` | no route, firewall, wrong IP | ping the tool; check the firewall on both sides |
| `Connected`, then `SelectFailed("T6 timeout waiting for Select.rsp")` | the tool is also waiting (passive vs passive is impossible, active vs active is this) | the tool must be passive when the host is active |
| `SelectFailed("Select.rsp status 1/2/3")` | the tool already has a session, or is not ready | another host is connected; close it. Status 2: the tool's communication is disabled |
| passive: connected, then dropped after T7 | the tool did not send Select.req | the tool must be active when the host is passive |
| `Rejected(EntityNotSelected)` or `Reject … entity not selected` | messages before Select, or a wrong session/device ID | check the device ID in the tool's settings |
| `Disconnected { LinktestTimeout }` | the link or the tool hangs | network path; the tool's load; T6 too short for a busy tool |
| `Disconnected { Protocol("… T8 …") }` | a message stopped mid-way | network drops; a converter in between |
| `Disconnected { Separated }` | the tool closed the session | the tool's log says why (often: another host connected) |
| `Event::UnexpectedReply` | a reply after T3 | raise `timeouts.t3` for this tool |
| replies never match, though the tool answers | the tool does not echo system bytes | `config.quirks.match_replies_by_order = true` |

## SECS-I

| Symptom | Likely cause | Fix |
| ------- | ------------ | --- |
| `SendFailed` on every message; the trace shows ENQ with no EOT | nothing hears the host | baud rate; TX/RX crossed (null modem); terminal server in raw TCP mode; the tool in SECS-I mode |
| EOT received, then NAK after every block | corrupted bytes | baud rate mismatch (often off by one step), parity not "none", noise on a long cable |
| `Event::Discarded { reason: Routing }` for every tool block | wrong device ID, or an R-bit problem in a converter | the device ID from the tool's settings |
| `Event::Discarded { reason: Unexpected }` now and then | a block lost in a multi-block message | usually harmless; frequent: line quality |
| `Discarded { reason: InterBlockTimeout }`, `ReplyDiscarded` | the tool pauses too long between blocks | raise `timeouts.t4` |
| duplicate events | the tool repeats headers (1980 SECS-I) and detection is off, or vice versa | `duplicate_detection` per the tool's documentation |
| works through a cable, not through the terminal server | Telnet or RFC 2217 mode adds bytes | set the port to raw TCP |
| long messages refused, short ones fine | the tool wants S2F39 first | `GemConfig::multi_block_inquire = true` |

## Communication (S1F13)

| Symptom | Likely cause | Fix |
| ------- | ------------ | --- |
| never `Communicating`; S1F14 COMMACK 1 again and again | the tool is off-line, or its communication is disabled | put it on-line on its screen; the host keeps retrying every `establish_retry` |
| never `Communicating`; S1F13 aborted (`S1F0`) or `S9F5` | a non-GEM tool without S1F13 | `GemConfig::establish = Establish::S1f1` |
| `Communicating`, then everything else is aborted | the tool is off-line after communication | S1F17 (`init.request_online = true`), or the operator puts it on-line |
| `Communicating` and `NotCommunicating` alternate | the link drops repeatedly | see the HSMS/SECS-I tables |

## GEM acknowledge codes

Initialization steps and requests return an `Ack`; its `Display` gives the code and E5's
meaning. The usual ones during setup:

| Code | Means | Fix |
| ---- | ----- | --- |
| `DRACK 2`, `LRACK 2`, `ERACK` with format errors | an ID sent in another format than the tool's | `config.ids` from the manual (e.g. CEID `U2`) |
| `DRACK 3` | the RPTID is already defined | another host defined it, or `init.define_reports` is off; the host deletes reports at initialization only when it defines its own |
| `DRACK 4` | a VID does not exist | compare with the probe's S1F12/S1F22 |
| `LRACK 3` | the event already has reports linked | as DRACK 3 |
| `LRACK 4` / `ERACK 1` | a CEID does not exist | compare with the probe's S1F24 |
| `LRACK 5` | an RPTID does not exist | the report was not defined (an earlier step failed) |
| `ACKC5 1` | an ALID does not exist, or "all alarms" is not supported | the host falls back to enabling alarms one by one |
| `HCACK 1` | the command does not exist | spelling and case from the manual |
| `HCACK 2` | the tool cannot do it now | on-line/**remote**? idle? (`host.control_state(None)`) |
| `HCACK 3` | a parameter is wrong | `reply.parameters` lists each with its CPACK |
| `HCACK 4` | accepted, done later | a success: `is_accepted()` is true |
| `EAC 1` / `EAC 3` | an ECID does not exist / a value out of range | S2F29 gives the ranges |
| `TIACK 1` | the time was not set | the tool wants the other time format: set `config.clock` |
| `TIAACK 3` / `4` / `5` | bad period / unknown SVID / bad group size | see [Collect data](collect-data.md#4-traces) |
| `ACKC7 1`, `PPGNT 5` | recipe download not allowed now | the tool's state; its recipe settings |

Every code is listed in the [GEM messages reference](../reference/gem-messages.md#acknowledge-codes).

## Requests

| Error | Likely cause | Fix |
| ----- | ------------ | --- |
| `Aborted { stream }` | the tool will not handle it now (off-line, or not allowed in its state) | check the control state |
| `Hsms(ReplyTimeout)` / `Secs1(ReplyTimeout)` | no answer within T3 | the tool is slow or busy: raise T3; or the tool silently drops the message (some do instead of S9) |
| `Hsms(Refused(S9Error::UnrecognizedFunction))` | the tool does not support the message | normal for optional GEM features: do without |
| `Hsms(Refused(IllegalData))` | the body does not match what the tool expects | the tool's manual may differ from E5; send it raw with `host.send` and the manual's format |
| `Format { .. }` | the reply's structure is not E5's | the tool's dialect: use `host.send` and parse it yourself |
| `IdFormat { .. }` | an ID does not fit `config.ids` | a wider format, or the ID is wrong |
| `NotSelected` / `NotConnected` | the link is down right now | retry after `wait_communicating()` |

## Events and alarms

| Symptom | Likely cause | Fix |
| ------- | ------------ | --- |
| no events at all | initialization failed, or events not enabled | log `Initialized` reports that do not `succeeded()` |
| `Collection` events with `vids: None` | a report the host did not define: built-in reports, or another host's | declare them in `predefined_reports`; make sure only one host talks to the tool |
| values in the wrong VIDs | the report's VID order differs from the definition | another host redefined the report; restart the host to redefine it |
| an event's value looks stale | the variable is not valid at that event | use only the VIDs the event offers (S1F24) |
| `Malformed` events | the tool's S6F11/S5F1 differs from E5 | `RUST_LOG=hsms=trace` and report it to the vendor; the host answered with a non-zero code |
| `Unhandled` events for S6F3, S6F9, S5F9… | messages the host does not model | `unhandled = Forward` and answer them yourself |
| alarms never arrive | not enabled | `init.enable_alarms = true` |
| events lost while the link was down | no spooling | [Collect data: spooling](collect-data.md#5-spooling) |
