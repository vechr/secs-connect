# HSMS-SS, byte by byte

A reference for reading HSMS traces and for checking the `hsms` crate against the standard
(SEMI E37 generic services, E37.1 single-session mode). Every byte sequence here is asserted
in the `hsms` tests.

See also: [Tutorial 3](../tutorial/03-talking-hsms.md) for using `hsms`,
[Internals: `hsms`](../internals/hsms.md) for how the connection is built,
[Troubleshooting](../how-to/troubleshooting.md#hsms) for symptoms.

## The frame

Every HSMS message, data or control, is one frame:

```text
┌───────────────┬──────────────────────────── header (10 bytes) ─────────────────────────────┬───────────┐
│ length (4, BE)│ session id (2) │ byte 2 │ byte 3 │ PType (1) │ SType (1) │ system bytes (4)  │ body (n)  │
└───────────────┴──────────────────────────────────────────────────────────────────────────┴───────────┘
  length = 10 + n
```

| Bytes | Data message (SType 0) | Control message |
| ----- | ---------------------- | --------------- |
| 0–1 | session id = device id (15 bits; high bit 0) | `FF FF` |
| 2 | W-bit (`0x80`) + stream (7 bits) | 0; Reject: the rejected SType (or PType) |
| 3 | function | 0; Select.rsp: SelectStatus; Reject: reason |
| 4 | PType: 0 = SECS-II, the only one HSMS-SS allows | 0 |
| 5 | SType: 0 | see below |
| 6–9 | system bytes: the primary's own; a reply echoes them | the request's; a response echoes them |

The body of a data message is one SECS-II item (`secs2`), or nothing. Control messages have
no body.

### STypes

| SType | Message | HSMS-SS use |
| ----- | ------- | ----------- |
| 0 | Data | while SELECTED, either side |
| 1 | Select.req | by the active side, while NOT SELECTED |
| 2 | Select.rsp | answer to Select.req |
| 3 | Deselect.req | not used (E37.1 §7.3): `hsms` rejects it, reason 1 |
| 4 | Deselect.rsp | not used |
| 5 | Linktest.req | while SELECTED, either side |
| 6 | Linktest.rsp | answer to Linktest.req |
| 7 | Reject.req | answer to a message that cannot be accepted |
| 9 | Separate.req | ends the session, either side; no answer |
| other | — | not permitted: rejected, reason 1 |

### Codes

| SelectStatus (Select.rsp byte 3) | |
| -- | -- |
| 0 | communication established |
| 1 | communication already active |
| 2 | connection not ready |
| 3 | connect exhaust |

| Reject reason (Reject.req byte 3) | byte 2 carries |
| -- | -- |
| 1 SType not supported | the SType |
| 2 PType not supported | the PType |
| 3 transaction not open | the SType |
| 4 entity not selected | the SType |

## Examples

```text
00 00 00 0A  FF FF 00 00 00 01  00 00 00 01                 Select.req, system 1
00 00 00 0A  FF FF 00 00 00 02  00 00 00 01                 Select.rsp, status 0
00 00 00 0A  FF FF 00 01 00 02  00 00 00 2A                 Select.rsp, status 1 (already active)
00 00 00 0A  FF FF 00 00 00 05  00 00 00 55                 Linktest.req
00 00 00 0A  FF FF 00 00 00 06  00 00 00 55                 Linktest.rsp (echoes 0x55)
00 00 00 0A  FF FF 00 00 00 09  00 00 00 09                 Separate.req
00 00 00 0A  00 00 81 01 00 00  00 00 00 10                 S1F1 W, device 0, no body
00 00 00 0C  00 00 01 02 00 00  00 00 00 10  01 00          S1F2 <L [0]>, echoes 0x10
00 00 00 0D  00 01 05 02 00 00  00 00 BE EF  21 01 00       S5F2 <B 0x00> to device 1
```

## Timers

| Timer | Default | E37 range | Runs | On expiry |
| ----- | ------- | --------- | ---- | --------- |
| T3 reply | 45 s | 1–120 s | from sending a primary with the W-bit | that transaction fails; the session stays |
| T5 connect separation | 10 s | 1–240 s | after a connection closes (active) | the next connect attempt |
| T6 control transaction | 5 s | 1–240 s | from Select.req / Linktest.req | close the connection |
| T7 not selected | 10 s | 1–240 s | from accepting a connection (passive) | close the connection |
| T8 network inter-character | 5 s | 1–120 s | between bytes of one message, once it has started | close the connection |

Linktest is sent every 60 s by default while selected (`Timeouts::linktest`, `None` to
disable).

## State machine (E37.1 §5)

```text
            ┌──────────────────┐  TCP connect / accept   ┌──────────────┐  Select ok   ┌──────────┐
 start ───▶ │ TCP/IP NOT       │ ──────────────────────▶ │ NOT SELECTED │ ───────────▶ │ SELECTED │ ◀─┐ T3 expiry
            │ CONNECTED        │ ◀────────────────────── │              │              │          │ ──┘ (stays)
            └──────────────────┘  Select fails (T6/T7,   └──────────────┘              └──────────┘
                     ▲            status ≠ 0, other msg,                                    │
                     │            bad length/header, T8)                                    │
                     └───────────────────────────────────────────────────────────────────────┘
                        Separate (sent or received), T6 on Linktest, length < 10 or > max,
                        bad header, T8, TCP error
```

`hsms` adds a fourth state, `Closed`, once `close()` runs or the last handle is dropped.

### Active mode (E37.1 Table 2)

| # | From | To | Trigger | `hsms` |
| - | ---- | -- | ------- | ------ |
| 2 | NOT CONNECTED | NOT SELECTED | connect succeeds | sends Select.req, starts T6 |
| 3 | NOT SELECTED | SELECTED | Select.rsp, status 0 | `Event::Selected` |
| 4 | NOT SELECTED | NOT CONNECTED | T6; status ≠ 0; any other message; length ≠ 10; bad header; T8; TCP error | closes, **then** starts T5 |
| 5 | SELECTED | NOT CONNECTED | Separate sent/received; T6 on Linktest; length < 10 or > max; bad header; T8; TCP error | closes; reconnects after T5 |
| 6 | SELECTED | SELECTED | T3 | fails the transaction (`Error::ReplyTimeout`) |

### Passive mode (E37.1 Table 1)

| # | From | To | Trigger | `hsms` |
| - | ---- | -- | ------- | ------ |
| 2 | NOT CONNECTED | NOT SELECTED | accept | starts T7 |
| 3 | NOT SELECTED | SELECTED | Select.req accepted | Select.rsp status 0, echoing its system bytes |
| 4 | NOT SELECTED | NOT CONNECTED | T7; any other message; length ≠ 10; bad header; T8; TCP error | closes, accepts again |
| 5–6 | | | as active mode | as active mode, but waits for the equipment to reconnect |

A second connection while one is in use is closed immediately (E37.1 R1-2).

## Transactions

- System bytes identify a transaction **per sender**. `hsms` numbers its primaries with an
  increasing counter; the equipment numbers its own, and the two may collide. A data
  message is matched as a reply only when its system bytes match an open transaction **and**
  it is that transaction's `SxF(y+1)` (or `SxF0`). An equipment primary is never a reply.
- A reply that matches nothing is reported (`Event::UnexpectedReply`), never dropped
  silently.
- Equipment that does not implement a message usually sends an S9 error message (S9F3
  unrecognized stream, S9F5 unrecognized function, S9F7 illegal data, …) carrying the
  offending message's 10-byte header (MHEAD), instead of replying. When an MHEAD names an
  open transaction — same system bytes, stream and function — `hsms` fails that `send` at
  once with `Error::Refused(S9Error)` instead of letting it wait for T3. S9F9 and S9F13 name
  no transaction of the host's and only arrive as events. The S9 is always delivered as a
  `Primary` too.
- E37.1 §9.1: a message defined as single-block in SECS-II should stay within 254 bytes
  (10-byte header + 244), for equipment that bridges to SECS-I. `hsms` does not split or
  limit messages; keep it in mind when talking through a converter.
