# Internals: `secs2`

How the SECS-II codec is built. For using it, see [Tutorial 2](../tutorial/02-messages.md);
for the byte format, the [SECS-II encoding reference](../reference/secs-ii-encoding.md).

## Modules

| File | Holds |
| ---- | ----- |
| `src/format.rs` | `Format`: the 16 format codes of E5 Table 1, their octal codes, element sizes, SML names |
| `src/item.rs` | `Item`, the body tree; constructors, accessors, `encoding` (localized-string codes) |
| `src/encode.rs` | `Item` → bytes; `MAX_ITEM_LENGTH` |
| `src/decode.rs` | bytes → `Item`; `DecodeLimits` |
| `src/message.rs` | `Message`: stream, function, W-bit, body; reply/abort helpers |
| `src/sml/parse.rs` | SML text → `Item` / `Message` |
| `src/sml/print.rs` | `Display` for `Item` and `Message` |
| `src/error.rs` | `Error`, `EncodeError`, `DecodeError` (+ kind), `SmlError`, `StreamOutOfRange` |

No dependencies, no I/O, `#![forbid(unsafe_code)]`.

## The item tree

```rust,ignore
pub enum Item {
    List(Vec<Item>),
    Binary(Vec<u8>), Boolean(Vec<bool>),
    Ascii(Vec<u8>), Jis8(Vec<u8>), Localized { encoding: u16, text: Vec<u8> },
    I1(Vec<i8>), I2(Vec<i16>), I4(Vec<i32>), I8(Vec<i64>),
    U1(Vec<u8>), U2(Vec<u16>), U4(Vec<u32>), U8(Vec<u64>),
    F4(Vec<f32>), F8(Vec<f64>),
}
```

- **Every value format is a vector.** E5 items are arrays; a "single value" is an array of
  one. Constructors such as `Item::u4(7)` build `U4(vec![7])`.
- **Text is bytes.** `Ascii`, `Jis8` and `Localized` keep the bytes as received; `as_str`
  returns `Some` only when they are valid UTF-8. A tool sending Latin-1 or Shift-JIS loses
  nothing.
- **Accessors are width-agnostic.** `to_u64`, `to_i64`, `to_f64` read a single value of any
  integer or float format, because tools differ in widths. Structural accessors (`as_list`,
  `get`) return `Option`.

## Encoding

`Item::to_bytes` writes depth-first into one `Vec<u8>` sized by `encoded_len` first (one
allocation). Each item header is:

```text
format byte = (format code << 2) | number of length bytes (1–3)
length      = big-endian, the fewest bytes that hold it: ≤ 0xFF → 1, ≤ 0xFFFF → 2, else 3
```

The length counts elements for a list and bytes otherwise (for `Localized`, including its
2-byte encoding header). A length above `MAX_ITEM_LENGTH` (0xFF_FFFF) is
`EncodeError::TooLong`. Values are written big-endian (`to_be_bytes`), floats as IEEE 754.

## Decoding

`Item::decode_prefix` (in `decode.rs`) is the core; `decode` and `decode_with` add "no
trailing bytes". The input is untrusted, so the decoder is built around four rules:

1. **Iterative, not recursive.** A stack `open: Vec<(Vec<Item>, remaining)>` holds the lists
   being filled. A list header pushes a frame; every finished item is pushed into the top
   frame, and a frame whose `remaining` reaches 0 is popped and becomes an item for the
   frame below, in a loop. Nesting depth costs heap, never stack.
2. **Allocation bounded by the input.** A list header may claim 16 million elements; the
   frame's capacity is `min(claimed, remaining bytes / 2)`, because every element takes at
   least two bytes. A value item's body is sliced from the input only after checking the
   input holds it.
3. **Limits.** `DecodeLimits::max_depth` (64) bounds the stack, `max_items` (1,048,576) the
   total number of items: memory is bounded for bodies made of many tiny items.
4. **Precise errors.** Every error carries the byte offset and a `DecodeErrorKind`:
   `UnexpectedEof`, `Empty`, `ZeroLengthBytes` (E5 forbids 0 length bytes),
   `UnknownFormat`, `MisalignedLength` (not a multiple of the element size),
   `LocalizedTooShort`, `TooDeep`, `TooManyItems`, `TrailingBytes`.

Lenient where equipment is: lengths written with more length bytes than needed are
accepted, and any non-zero boolean byte is true.

## SML

**Printing** (`print.rs`) is exact and lossless: `{}` on one line, `{:#}` indented by two
spaces. Strings are double-quoted with every byte outside printable ASCII escaped as `\xHH`,
binary as `0xHH`, floats in Rust's shortest round-trip form (`NaN`, `inf`).

**Parsing** (`parse.rs`) is two stages:

1. **Tokenizer** (`tokenize`): characters → `Open <`, `Close >`, `OpenBracket [`,
   `CloseBracket ]`, `Word`, `Str` (with escapes in `"…"`, literal in `'…'`), `End`, each
   with its line and column. Comments (`*`, `//`, `/* */`) are skipped here.
2. **Parser** (`Parser`): recursive descent, one call per list level, bounded by
   `max_depth`. For each item: the format word, an optional count `[n]` or `[min..max]`, an
   optional data item name, an optional `{…}` property block, then values parsed for the
   format (integers range-checked, binary decimal or `0x`, booleans `TRUE/FALSE/T/F`).

The accepted dialect is wider than the printed one, so definition files and tool logs
parse: message labels (`ERS: S6F11 W`), names (`<U4 CEID 5001>`), properties, counts. A word
that could be a name or a value is decided by the format (`T` is a boolean, a name in a `U4`).

## Messages

`Message` is plain data with a constructor that refuses streams above 127 (the W-bit
shares the byte). The rules transports rely on are methods: `is_primary` (odd function),
`reply_function` (function + 1, `None` for a secondary), `is_abort` (function 0),
`reply`/`abort` builders. Encoding a message encodes its body only: the header belongs to
the transport.

## How it is tested

| Suite | Proves |
| ----- | ------ |
| unit tests | every format byte, length boundaries (255/256, 65535/65536), every error kind |
| `tests/golden.rs` | E5 §6.5's worked examples, byte for byte |
| `tests/reference_vectors.rs` | 1,500 random items and length boundaries encoded by an independent Python implementation decode to the same items |
| `tests/properties.rs` | random trees: `decode(encode(x)) == x`, `parse(print(x)) == x` |
| `tests/robustness.rs` | arbitrary and mutated bytes and text never panic |
| `tests/definition_files.rs` | every message of real `.xsc` definition files parses or is refused only as a template |
| `fuzz/` | cargo-fuzz targets `decode` and `sml` (nightly) |
