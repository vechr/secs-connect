# SECS-II encoding, byte by byte

A reference for reading hex dumps and for checking `secs2` against the standard
(SEMI E5 §6). Every example here is a test in `crates/secs2/tests/golden.rs` or the unit
tests.

See also: [Tutorial 2](../tutorial/02-messages.md) for using `secs2`,
[Internals: `secs2`](../internals/secs2.md) for how the codec is built.

## Where the body sits

A SECS-II message body travels inside a transport frame. Over HSMS (SEMI E37) the frame is:

```text
┌──────────────┬────────────────────────── 10-byte header ─────────────────────────┬──────────┐
│ length (4 B) │ session id (2) │ W+stream (1) │ function (1) │ PType │ SType │ system bytes (4) │ body … │
└──────────────┴───────────────────────────────────────────────────────────────────┴──────────┘
```

Over SECS-I (SEMI E4) the same 10-byte header starts every block, with the R-bit, the
E-bit and a block number instead of PType and SType ([SECS-I reference](secs1.md)).

`secs2` handles only the **body**; stream, function and W-bit come from the header and are
given to `Message::decode_body`. The stream shares its byte with the W-bit (high bit), which
is why a stream is 0–127.

## Item header

Every item starts with a format byte and 1–3 length bytes:

```text
 format byte                 length bytes (big-endian)
┌─────────────────┬─────┐   ┌──────┬──────┬──────┐
│ format code (6) │ n(2)│   │  1st │ (2nd)│ (3rd)│     n = number of length bytes, 1..3
└─────────────────┴─────┘   └──────┴──────┴──────┘
```

- `n = 0` is illegal (E5 §6.2.1).
- The length counts **bytes** of the body that follows — except for a list, where it counts
  **elements**.
- 3 length bytes hold at most 16,777,215. Encoders use the fewest bytes; decoders must
  accept more than needed.

## Format codes (E5 Table 1)

| Format | Octal | Format byte, n = 1 / 2 / 3 | Value size | SML |
| ------ | ----- | -------------------------- | ---------- | --- |
| List | 00 | `01` `02` `03` | elements | `L` |
| Binary | 10 | `21` `22` `23` | 1 | `B` |
| Boolean | 11 | `25` `26` `27` | 1 | `BOOLEAN` |
| ASCII | 20 | `41` `42` `43` | 1 | `A` |
| JIS-8 | 21 | `45` `46` `47` | 1 | `J` |
| Localized string | 22 | `49` `4A` `4B` | 1 (+2 header) | `C2` |
| I8 | 30 | `61` `62` `63` | 8 | `I8` |
| I1 | 31 | `65` `66` `67` | 1 | `I1` |
| I2 | 32 | `69` `6A` `6B` | 2 | `I2` |
| I4 | 34 | `71` `72` `73` | 4 | `I4` |
| F8 | 40 | `81` `82` `83` | 8 | `F8` |
| F4 | 44 | `91` `92` `93` | 4 | `F4` |
| U8 | 50 | `A1` `A2` `A3` | 8 | `U8` |
| U1 | 51 | `A5` `A6` `A7` | 1 | `U1` |
| U2 | 52 | `A9` `AA` `AB` | 2 | `U2` |
| U4 | 54 | `B1` `B2` `B3` | 4 | `U4` |

Any other code is undefined and refused.

## Values

- Integers: two's complement, most significant byte first.
- Floats: IEEE 754, the byte holding the sign first.
- Boolean: one byte each; zero is false, anything else true (`secs2` writes `01`).
- ASCII/JIS-8: one byte per character; the bytes are kept as they are.
- Localized string (E5 §6.4): a 2-byte encoding code, then the string. The item length
  **includes** those 2 bytes. Codes: 1 UCS-2, 2 UTF-8, 3 ASCII, 4 Latin-1, 8 Shift JIS,
  9 EUC-JP, 10 EUC-KR, 11 GB, 13 Big5 (`secs2::encoding`).
- The length of an array item must be a multiple of its value size.

## Worked examples

**One binary byte 0xAA** — E5 §6.5 a

```text
21 01 AA                       <B 0xAA>
```

**Three ASCII characters** — E5 §6.5 b

```text
41 03 41 42 43                 <A "ABC">
```

**Three I2 values** — E5 §6.5 c

```text
69 06 00 01 FF FE 12 34        <I2 1 -2 4660>
```

**One F4** — E5 §6.5 d

```text
91 04 C2 ED 40 00              <F4 -118.625>
```

**S5F1 alarm report body** — E5 §6.5 e (17 bytes)

```text
01 03                          <L [3]
   21 01 04                       <B 0x04>          ALCD
   65 01 11                       <I1 17>           ALID
   41 07 54 31 20 48 49 47 48     <A "T1 HIGH">     ALTX
                               >
```

**S2F33 define report** — DATAID 1, report 100 with VIDs 1001 and 1002

```text
01 02                          <L [2]
   B1 04 00 00 00 01              <U4 1>                     DATAID
   01 01                          <L [1]
      01 02                          <L [2]
         B1 04 00 00 00 64              <U4 100>             RPTID
         01 02                          <L [2]
            B1 04 00 00 03 E9              <U4 1001>         VID
            B1 04 00 00 03 EA              <U4 1002>         VID
```

**Length-byte boundaries**

```text
21 FF ……(255 bytes)            <B> with 255 bytes: 1 length byte
22 01 00 ……(256 bytes)         256 bytes: 2 length bytes
23 01 00 00 ……                 65,536 bytes: 3 length bytes
02 01 00 ……                    a list of 256 elements: 2 length bytes
A9 02 02 58 ……                 300 U2 values = 600 bytes: the length counts bytes
```

**Empty items** — zero length, still one length byte

```text
01 00                          <L [0]>
B1 00                          <U4>
41 00                          <A "">
49 02 00 00                    <C2 0 "">   the 2-byte header is always there
```
