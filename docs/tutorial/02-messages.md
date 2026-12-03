# Tutorial 2: messages with `secs2`

**Goal**: build, print, encode and read SECS-II messages, the data every other layer moves.
**You need**: [Tutorial 1](01-first-run.md). No equipment, no network.
**Time**: 20 minutes.

[← First run](01-first-run.md) · [Next: Talking HSMS →](03-talking-hsms.md)

Every SECS/GEM exchange, over HSMS or SECS-I, is a **message**: a stream number, a function
number, a W-bit (reply wanted), and an optional **body**. The body is one **item**, and an
item is either a **list** of items or a vector of values of one **format** (`A` text, `B`
binary, `U4` unsigned 32-bit, `F4` float, …). That is all of SECS-II (SEMI E5). `secs2` is
this model in Rust, with no I/O.

Add it to a project:

```toml
[dependencies]
secs2 = { git = "https://github.com/zulfikar4568/secs-connect" }
```

## Step 1: build an item

An `Item` is a tree. Constructors make one value of a format; `Item::list` nests them:

```rust
use secs2::{Format, Item};

let temp = Item::f4(245.5);                 // <F4 245.5>
let lot = Item::ascii("LOT-0042");          // <A "LOT-0042">
let ok = Item::binary_byte(0);              // <B 0x00>, how acknowledge codes travel

// A report: <L [2] <A "LOT-0042"> <F4 245.5>>
let report = Item::list([lot.clone(), temp.clone()]);
assert_eq!(report.format(), Format::List);
assert_eq!(report.len(), 2);
assert_eq!(report.to_string(), r#"<L [2] <A "LOT-0042"> <F4 245.5>>"#);

// One item may hold several values of its format: a vector.
let svids = Item::U4(vec![1001, 1002, 1003]);
assert_eq!(svids.to_string(), "<U4 1001 1002 1003>");
assert_eq!(svids.len(), 3);

// And an empty item is legal: E5 uses it for "all" or "unknown".
assert_eq!(Item::empty(Format::U4).to_string(), "<U4>");
assert_eq!(Item::empty_list().to_string(), "<L [0]>");
# let _ = ok;
```

The fifteen formats of E5 Table 1 are all there: `L`, `B`, `BOOLEAN`, `A`, `J`, `C2`
(localized text), `I1`–`I8`, `U1`–`U8`, `F4`, `F8`.

## Step 2: build a message

A `Message` adds the stream, function and W-bit:

```rust
use secs2::{Item, Message};

// S1F3 W: "send me status variables 1001 and 1002".
let request = Message::new(1, 3, true, Some(Item::list([Item::u4(1001), Item::u4(1002)])))?;
assert_eq!(request.name(), "S1F3");
assert!(request.w_bit() && request.is_primary());
assert_eq!(request.reply_function(), Some(4));

// The reply the equipment would send: S1F4 with the values, no W-bit.
let reply = request.reply(Some(Item::list([Item::f4(245.5), Item::u2(80)]))).unwrap();
assert_eq!(reply.name(), "S1F4");
assert!(!reply.w_bit() && reply.is_reply());

// SxF0 is the abort: "I will not handle this".
assert!(request.abort().is_abort());

// Streams have 7 bits on the wire.
assert!(Message::new(128, 1, false, None).is_err());
# Ok::<(), secs2::StreamOutOfRange>(())
```

Odd functions are primaries; a primary's reply is the next function; function 0 is the
abort. That rule is what transports use to match replies to requests.

## Step 3: print and read SML

SML is the text form of messages, used in logs, tests and equipment manuals. `Display`
prints it, on one line with `{}` or indented with `{:#}`; `from_sml` reads it back:

```rust
use secs2::Message;

let m = Message::from_sml(r#"S6F11 W <L [3] <U4 1> <U4 5001> <L [1] <L [2] <U4 100> <L [2] <A "LOT-1"> <F4 239>>>>>"#)?;
assert_eq!(m.name(), "S6F11");

println!("{m:#}");
// S6F11 W
// <L [3]
//   <U4 1>
//   <U4 5001>
//   <L [1]
//   ...

// Printing then parsing gives back the same message.
assert_eq!(Message::from_sml(&m.to_string())?, m);
# Ok::<(), secs2::Error>(())
```

The parser also reads what equipment manuals and definition files write: a message label
(`ERS: S6F11 W`), data item names (`<U4 CEID 5001>`), property blocks, `*` and `//`
comments, and both `<U4 1 2>` and `<U4[2] 1 2>`. Errors say where:

```rust
use secs2::Message;

let error = Message::from_sml("S1F3 W <L [1] <U4 99999999999>>").unwrap_err();
println!("{error}"); // line 1, column …: the value does not fit U4
```

## Step 4: encode and decode the body

Transports carry the body as bytes; stream, function and W-bit travel in the transport's
header. `encode_body` and `decode_body` convert:

```rust
use secs2::{Item, Message};

let request = Message::new(1, 3, true, Some(Item::list([Item::u4(1001), Item::u4(1002)])))?;
let bytes = request.encode_body()?;
assert_eq!(
    bytes,
    [
        0x01, 0x02,                         // list, 1 length byte: 2 elements
        0xB1, 0x04, 0x00, 0x00, 0x03, 0xE9, // U4, 4 bytes: 1001
        0xB1, 0x04, 0x00, 0x00, 0x03, 0xEA, // U4, 4 bytes: 1002
    ]
);

// The receiving side gets stream, function, W-bit from the header, and the body bytes.
let back = Message::decode_body(1, 3, true, &bytes)?;
assert_eq!(back, request);
# Ok::<(), secs2::Error>(())
```

Each item is a **format byte** (6 bits of format code, 2 bits saying how many length bytes
follow), 1–3 **length bytes**, then the values big-endian. A list's length counts elements;
every other length counts bytes. The [SECS-II encoding reference](../reference/secs-ii-encoding.md)
has every format byte and worked examples.

## Step 5: read values out of a reply

Replies arrive as `Item` trees. The accessors return `Option`, so a body that does not look
as expected is handled, not a crash:

```rust
use secs2::Message;

let s1f4 = Message::from_sml(r#"S1F4 <L [3] <F4 245.5> <U2 80> <A "IDLE">>"#)?;
let values = s1f4.body().and_then(|b| b.as_list()).unwrap_or(&[]);

let temp = values.first().and_then(|v| v.to_f64());     // any numeric format → f64
let speed = values.get(1).and_then(|v| v.to_u64());      // any integer format → u64
let state = values.get(2).and_then(|v| v.as_str());      // text, when valid UTF-8
assert_eq!((temp, speed, state), (Some(245.5), Some(80), Some("IDLE")));

// Index into nested lists with get():
assert_eq!(s1f4.body().and_then(|b| b.get(1)).and_then(|v| v.to_u64()), Some(80));

// A value of another format than expected is None, not a panic:
assert_eq!(values[2].to_f64(), None);
# Ok::<(), secs2::Error>(())
```

`to_u64`, `to_i64` and `to_f64` read a **single** value of any width (`U1` 5 and `U4` 5 both
give 5), which is what equipment sends for IDs and codes. That leniency matters: tools
differ in the widths they use.

## Step 6: untrusted input

Bytes come from the network. Decoding never panics, rejects malformed input with the offset
and the reason, and is bounded by `DecodeLimits`:

```rust
use secs2::{DecodeErrorKind, DecodeLimits, Item};

// A U4 item claiming 4 bytes, with only 2 following.
let error = Item::decode(&[0xB1, 0x04, 0x00, 0x01]).unwrap_err();
assert!(matches!(error.kind, DecodeErrorKind::UnexpectedEof { .. }));

// A list header claiming 16 million elements allocates nothing for them.
assert!(Item::decode(&[0x03, 0xFF, 0xFF, 0xFF]).is_err());

// Bound nesting and item count further for input you trust less.
let limits = DecodeLimits { max_depth: 8, max_items: 10_000 };
// <L [1] <L [1] … <L [0]> … >>: ten lists, each holding the next.
let mut deep = [0x01, 0x01].repeat(9);
deep.extend([0x01, 0x00]);
assert!(Item::decode_with(&deep, limits).is_err());
assert!(Item::decode(&deep).is_ok()); // the default allows 64 levels
```

## What you learned

- A message is stream, function, W-bit and one optional item; an item is a list or a vector
  of one format.
- SML is how messages are written by people; `secs2` prints and reads it exactly.
- The body travels as bytes in a transport frame; `encode_body`/`decode_body` convert.
- Accessors are lenient about integer widths and strict about structure.

How the codec is built (the iterative decoder, the SML tokenizer) is in
[Internals: `secs2`](../internals/secs2.md).

## Next

[Tutorial 3](03-talking-hsms.md) sends these messages to a tool over HSMS.
