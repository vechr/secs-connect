# secs2

The SECS-II (SEMI E5) message codec: message bodies to Rust values and back, and SML, their
text form. No dependencies, no I/O, no `unsafe`.

- [Concepts](#concepts)
- [Building items](#building-items)
- [Reading items](#reading-items)
- [Encoding and decoding](#encoding-and-decoding)
- [Messages](#messages)
- [SML](#sml)
- [Untrusted input](#untrusted-input)
- [Errors](#errors)
- [How it is tested](#how-it-is-tested)

The API reference is `cargo doc -p secs2 --open`; the wire format, byte by byte, is
[`docs/reference/secs-ii-encoding.md`](../../docs/reference/secs-ii-encoding.md).

## Concepts

A SECS-II **message** is `SxFy`: a stream (0–127), a function (0–255), a W-bit ("reply
expected") and an optional **body**. The body is one **item**:

- a **list** (`L`) of items, nested as deep as needed, or
- an **array** of values of one format: `B` binary, `BOOLEAN`, `A` ASCII, `J` JIS-8,
  `C2` localized string, `I1`/`I2`/`I4`/`I8`, `U1`/`U2`/`U4`/`U8`, `F4`/`F8`.

Every array may hold zero, one or many values. A "single" `U4` is an array of length one,
and an empty array (`<U4>`) is a legal item that many messages give a meaning to (S1F3 with
an empty list asks for every status variable).

In this crate that is [`Item`](src/item.rs) (an enum, one variant per format) and
[`Message`](src/message.rs).

| E5 term          | secs2                                   |
| ---------------- | --------------------------------------- |
| item format code | `Format` (`Format::U4`, `.code() == 0o54`) |
| list             | `Item::List(Vec<Item>)`                 |
| item (array)     | `Item::U4(Vec<u32>)`, `Item::Ascii(Vec<u8>)`, … |
| message          | `Message` (stream, function, W-bit, body) |

## Building items

```rust
use secs2::Item;

Item::list([Item::u4(1001), Item::u4(1002)]);   // <L [2] <U4 1001> <U4 1002>>
Item::U4(vec![1, 2, 3]);                         // <U4 1 2 3>
Item::ascii("LOT-0001");                          // <A "LOT-0001">
Item::binary_byte(0);                             // <B 0x00>   (acknowledge codes)
Item::boolean(true);                              // <BOOLEAN TRUE>
Item::utf8("Grüße");                              // <C2 2 "Gr\xC3\xBC\xC3\x9Fe">
Item::empty(secs2::Format::U4);                   // <U4>
Item::from(7u16);                                 // <U2 7>  — From picks the format by type
Item::from_sml("<L [1] <U4 7>>")?;                // or write it in SML
# Ok::<(), secs2::SmlError>(())
```

Strings are **bytes**, not `String`: E5 leaves non-printing characters to the equipment and
real equipment sends bytes that are not UTF-8. Keeping bytes makes decoding lossless.

## Reading items

```rust
use secs2::Item;
let body = Item::from_sml(r#"<L [3] <B 0x00> <U2 1000> <A "OK">>"#)?;

body.get(0).and_then(Item::to_u64);     // Some(0)    any integer width, or one B byte
body.get(1).and_then(Item::to_u64);     // Some(1000) — U2 here, U4 on another tool: same call
body.get(2).and_then(Item::as_str);     // Some("OK")
body.as_list().map(<[Item]>::len);       // Some(3)
# Ok::<(), secs2::SmlError>(())
```

`to_u64`/`to_i64` accept **any** integer width on purpose: equipment differ in whether an ID
(CEID, VID, RPTID, ALID) is `U2`, `U4` or `I4`, and the host should not care.

## Encoding and decoding

```rust
use secs2::{DecodeLimits, Item};

let item = Item::list([Item::u4(1), Item::ascii("A")]);
let bytes = item.to_bytes()?;                     // minimal length bytes
assert_eq!(item.encoded_len(), bytes.len());
assert_eq!(Item::decode(&bytes)?, item);          // whole input must be one item

let mut stream = bytes.clone();
stream.extend([0xDE, 0xAD]);
let (first, used) = Item::decode_prefix(&stream, DecodeLimits::DEFAULT)?;   // leaves the rest
# Ok::<(), secs2::Error>(())
```

- Encoding writes the fewest length bytes (1–3). An item longer than 16,777,215 bytes
  (elements, for a list) is `EncodeError::TooLong`.
- Decoding accepts any number of length bytes, any non-zero byte as `true`, and string
  bytes that are not UTF-8. It refuses what E5 forbids: unknown format codes, zero length
  bytes, lengths that are not a multiple of the value size, a localized string shorter than
  its 2-byte header, and trailing bytes.

## Messages

```rust
use secs2::{Item, Message};

let s1f13 = Message::new(1, 13, true, Some(Item::empty_list()))?;   // stream > 127 is an error
let s1f14 = s1f13.reply(Some(Item::from_sml(r#"<L [2] <B 0> <L [0]>>"#).unwrap())).unwrap();
assert_eq!(s1f14.name(), "S1F14");
assert!(!s1f14.w_bit());

let body = s1f13.encode_body()?;                                    // empty Vec for no body
let back = Message::decode_body(1, 13, true, &body)?;               // the transport gives S, F, W
# Ok::<(), secs2::Error>(())
```

`is_primary()` (odd function), `is_reply()` (even, not 0), `is_abort()` (`SxF0`),
`reply_function()`, `reply(body)` and `abort()` follow the E5 conventions.

## SML

Printing: `item.to_string()` gives one line, `format!("{item:#}")` an indented block.
Parsing: `Item::from_sml`, `Message::from_sml`, or `.parse()`.

```text
S5F1 W
<L [3]
  <B 0x04>
  <I1 17>
  <A "T1 HIGH">
>
.
```

The parser reads this crate's dialect plus what equipment logs and message definition files
write: `NAME:` labels, data item names (`<U4[1] CEID 1000>`), `{…}` property blocks, `*`,
`//` and `/* */` comments, `[min..max]` counts, literal single-quoted strings
(`'C:\recipes\a'`). It refuses templates (`<V …>`, a count with no value) with an error that
says so. The full grammar is in the `secs2::sml` module documentation.

Two choices worth knowing:

- `<B 128>` is **decimal**; hex needs `0x`. Bare hex from old dialects (`<B FF>`) is
  refused with a hint, never misread.
- `"…"` takes escapes (`\n`, `\x0D`, …); `'…'` is literal.

## Untrusted input

Bytes from the network may be corrupt or hostile. The decoder:

- never panics and never reads past the input;
- never allocates more than the input can fill, whatever a header claims;
- does not recurse, so deep nesting cannot overflow the stack;
- stops at `DecodeLimits { max_depth: 64, max_items: 1_048_576 }` by default.

```rust
use secs2::{DecodeLimits, Item};
let strict = DecodeLimits { max_depth: 8, max_items: 10_000 };
let _ = Item::decode_with(&[0x01, 0x00], strict);
```

The SML parser recurses once per list level and is bounded by the same `max_depth`.

## Errors

| Type | When | Carries |
| ---- | ---- | ------- |
| `EncodeError::TooLong` | an item exceeds 16,777,215 | format, length |
| `DecodeError` | bad bytes | byte `offset`, `kind` (`UnexpectedEof { needed }`, `UnknownFormat`, `MisalignedLength`, `TooDeep`, …) |
| `SmlError` | bad SML | 1-based `line`, `column`, `message` |
| `StreamOutOfRange` | stream > 127 | the stream |
| `Error` | any of the above | `From` conversions, so `?` works |

## How it is tested

| Suite | What it proves |
| ----- | -------------- |
| unit tests (`src/**`) | every format, boundary, error kind and SML rule, one by one |
| `tests/golden.rs` | byte-exact against the worked examples of SEMI E5 §6.5 and real GEM bodies |
| `tests/reference_vectors.rs` | byte-exact against an **independent** implementation: 1,500 random items plus 1/2/3-length-byte boundary items (lists of 65,536 elements, 64 KiB arrays) |
| `tests/properties.rs` | over thousands of random trees: decode∘encode = id, encoding is canonical, wide length bytes decode the same, SML round-trips (compact and pretty), every strict prefix is reported incomplete, limits are exact |
| `tests/robustness.rs` | random, plausible and mutated bytes and text never panic, and whatever is accepted round-trips; `--ignored` soak runs push millions of inputs |
| `tests/definition_files.rs` | every message in real equipment definition files (when `references/` is present): concrete ones round-trip, only templates are refused |
| `fuzz/` | coverage-guided fuzzing of the decoder and the SML parser (nightly) |

The test suites were also checked by injecting bugs into the codec (a length-byte boundary,
boolean decoding, list bookkeeping, string escaping, the localized header); each one was
caught.
