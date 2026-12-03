# SECS-I, byte by byte

A reference for reading SECS-I traces and for checking the `secs1` crate against the
standard (SEMI E4-0699). Every byte sequence here is asserted in the `secs1` tests.

See also: [Tutorial 7](../tutorial/07-secs1-tools.md) for using `secs1`,
[Internals: `secs1`](../internals/secs1.md) for how the line is built,
[Troubleshooting](../how-to/troubleshooting.md#secs-i) for symptoms.

## The line

RS-232, 8 data bits, no parity, 1 stop bit (E4 §4.1); 9600, 4800, 2400, 1200 or 300 baud
(19200 and 150 optional, E4 §3.3). Half duplex: the direction is negotiated before every
block. A TCP/IP terminal server carries the same bytes over a socket; nothing in the
protocol changes.

| Code | Byte | Meaning |
| ---- | ---- | ------- |
| ENQ | `05` | request to send |
| EOT | `04` | ready to receive |
| ACK | `06` | block received correctly |
| NAK | `15` | block not received correctly |

## The block

```text
┌────────────┬─────────────── header (10 bytes) ────────────────┬────────────────┬───────────────┐
│ length (1) │ R+device (2) │ W+stream │ function │ E+block (2) │ system bytes (4) │ data (0–244) │ checksum (2, BE) │
└────────────┴──────────────────────────────────────────────────┴────────────────┴───────────────┘
  length = 10 + data length, 10–254; the checksum is the sum of header and data bytes, mod 2^16
```

| Header bytes | Content |
| ------------ | ------- |
| 0–1 | R-bit (`0x80` of byte 0): 0 to the equipment, 1 to the host; device id, 15 bits |
| 2 | W-bit (`0x80`): a reply is expected; stream, 7 bits |
| 3 | function: odd for a primary, even for a reply, 0 for an abort |
| 4–5 | E-bit (`0x80` of byte 4): last block of the message; block number, 15 bits |
| 6–9 | system bytes: the same in every block of a message and in its reply |

The device id is always the equipment's: the destination when R is 0, the source when R is
1. A host has none of its own.

S1F1 W from the host to device 7, system bytes 1, as it goes on the line:

```text
0A  00 07  81  01  80 01  00 00 00 01  01 0B
│   │      │   │   │      │            └ checksum 0x010B = 0x07 + 0x81 + 0x01 + 0x80 + 0x01 + 0x01
│   │      │   │   │      └ system bytes 1
│   │      │   │   └ E-bit, block 1
│   │      │   └ function 1
│   │      └ W-bit, stream 1
│   └ R = 0, device 7
└ length 10: a header, no data
```

## Sending a block (E4 §5.8, Figure 2)

```text
 sender                         receiver
   ENQ  ───────────────────▶
        ◀───────────────────  EOT          within T2, or the sender retries
   0A 00 07 81 … 01 0B ────▶               length within T2 of EOT; each next byte within T1
        ◀───────────────────  ACK          within T2, or the sender retries
```

- **Retries.** No EOT within T2, no ACK within T2, or any character other than ACK: the
  sender starts again with ENQ. After RTY retries (default 3, so four tries) the send has
  failed and the message is dropped: `Error::SendFailed`.
- **Receive checks.** No length byte within T2 of EOT, or a gap above T1 inside the block:
  NAK at once. A length outside 10–254 or a wrong checksum: NAK too, but only after the
  sender has stopped, shown by T1 without a character. The receiver clears what it had
  received before answering an ENQ with EOT.
- **Contention.** Both ends send ENQ at once. The host (slave) gives way: it answers the
  equipment's ENQ with EOT, receives the block, and sends its own afterwards, from ENQ, not
  counted as a retry. The equipment (master) ignores everything but EOT after its ENQ.
- An ACK at once followed by an ENQ (E4 R1-4.3) is read as both: the block was sent, and the
  other end now wants to send.

## Messages (E4 §6–7, Figure 4)

A message body is split into blocks of 244 bytes, all but the last full, numbered from 1, the
E-bit on the last. An empty body is one block with no data. At most 32,767 blocks: a message
is at most 7,995,148 bytes.

On receipt, each correct block goes through:

1. **Routing.** Device id other than the configured one, or the receiver's own R-bit:
   discarded (`Event::Discarded`, `Routing`). The block was still ACKed: it arrived
   correctly, it is just not for this end.
2. **Duplicates.** A header equal to the previous accepted block's means the sender did not
   get the ACK and sent the block again: dropped silently. Can be turned off for equipment
   following the 1980 version, which may repeat headers.
3. **Expected blocks.** The next block of an open message (same system bytes, stream,
   function, W-bit, block number one higher) is added to it. Otherwise only a first block
   (number 0 or 1) is taken, starting a new message; anything else is discarded
   (`Unexpected`).
4. **Timers.** T4 limits the time between blocks of one message; when it expires the message
   is discarded (`InterBlockTimeout`), and a reply fails its `send` with
   `Error::ReplyDiscarded`. T3 runs from the last block of a primary to the first block of
   its reply.

A complete secondary goes to the transaction with its system bytes, when its stream matches
and its function is the primary's plus one, or 0. Everything else goes to the application:
primaries as `Event::Primary`, other secondaries as `Event::UnexpectedReply`.

Blocks of different messages may interleave on receipt. `secs1` sends one message at a time,
but goes back to idle between blocks, so the equipment may send in between.

## System bytes

E4 R1-5's scheme: the upper two bytes are a source id (`Config::source_id`, default 0), the
lower two a transaction id counting 1 to 65535 and wrapping to 1. A reply echoes the
primary's system bytes.

## Timers and parameters (E4 Table 4)

| Parameter | Meaning | Default | E4 range |
| --------- | ------- | ------- | -------- |
| T1 | inter-character, inside a block being received | 0.5 s | 0.1–10 s |
| T2 | protocol: ENQ→EOT, EOT→length, block→ACK | 10 s | 0.2–25 s |
| T3 | reply: last block of a primary → first block of its reply | 45 s | 1–120 s |
| T4 | inter-block, inside a message being received | 45 s | 1–120 s |
| RTY | retries before a send fails | 3 | 0–31 |
| DEVID | the equipment's device id | — | 0–32767 |
| M/S | master (equipment) or slave (host) | host | — |
| BAUD | line speed, set on the port or the terminal server | 9600 | 300–9600 |

`Config::validate` refuses zero and values above these ranges; values below them are
accepted so tests can run fast.

## What E4 §9 asks a host to document

| Item | `secs1` |
| ---- | ------- |
| Setting the parameters | `Config` fields, see the table above |
| Duplicate block detection | supported, on by default, `Config::duplicate_detection` |
| Multi-block messages, receiving | supported, any block size 10–254 |
| Multi-block messages, sending | supported, blocks filled to 244 bytes |
| Largest message received | `Config::max_message_length`, default the E4 maximum |
| Largest message sent | the E4 maximum, 244 × 32,767 bytes |
| Interleaving, receiving | supported |
| Interleaving, sending | not used: one message at a time |
| Device ids per port | one |
| Concurrent open transactions | no limit; 65,535 distinct system bytes |
