//! SML, the SECS Message Language: the text form of items and messages.
//!
//! SML is how SECS traffic is logged and how messages are written in tests, tools and
//! message definition files. There is no formal standard for it; this crate prints a strict,
//! lossless dialect and reads that dialect plus the common variations found in equipment
//! logs and message definition files.
//!
//! # Printing
//!
//! [`Item`](crate::Item) and [`Message`](crate::Message) implement
//! [`Display`](std::fmt::Display). `{}` prints on one line, `{:#}` one item per line with
//! two-space indentation:
//!
//! ```text
//! S6F11 W
//! <L [3]
//!   <U4 1>
//!   <U4 1000>
//!   <L [1]
//!     <L [2]
//!       <U4 100>
//!       <L [2]
//!         <A "LOT-0001">
//!         <F4 72.5>
//!       >
//!     >
//!   >
//! >
//! .
//! ```
//!
//! Printing is exact: parsing the output gives back an equal item, for every item, with one
//! exception — a NaN prints as `NaN` and parses back as the canonical NaN, so a NaN with
//! another payload changes bits. The printer escapes every byte outside printable ASCII as
//! `\xHH`, so its output is plain ASCII.
//!
//! # Grammar
//!
//! ```text
//! message  = [ label ":" ] header [ "W" ] [ item ] [ "." ]
//! header   = "S" digits "F" digits             stream 0-127, function 0-255
//! item     = "<" format [ count ] [ name ] [ properties ] values ">"
//! count    = "[" n "]" | "[" min ".." max "]"
//! ```
//!
//! | Format             | Values                                                       | Example                     |
//! | ------------------ | ------------------------------------------------------------ | --------------------------- |
//! | `L`                | items                                                        | `<L [2] <U1 1> <A "x">>`    |
//! | `B`                | bytes, decimal or `0x` hex                                   | `<B 0x00 0xFF>`             |
//! | `BOOLEAN` (`BOOL`, `BL`) | `TRUE` / `FALSE` / `T` / `F`, or a byte (non-zero = true) | `<BOOLEAN TRUE FALSE>`  |
//! | `A`, `J`           | quoted strings and character codes, concatenated             | `<A "line" 0x0D 0x0A>`      |
//! | `C2`               | an encoding code, then as `A`                                | `<C2 2 "héllo">`            |
//! | `I1` … `I8`        | integers in range, decimal or `0x` hex, optional sign        | `<I2 -1 0x7FFF>`            |
//! | `U1` … `U8`        | integers in range, decimal or `0x` hex                       | `<U4 1001 1002>`            |
//! | `F4`, `F8`         | Rust float syntax, plus `NaN`, `inf`, `-inf`                 | `<F4 72.5 1e-3>`            |
//!
//! ## Values
//!
//! - Format names and `TRUE`/`FALSE` ignore case. Whitespace and line breaks are free.
//! - `<U4>` and `<A>` are empty items (zero length).
//! - **Double-quoted strings take escapes**: `\\ \" \' \n \r \t \0 \xHH`.
//!   **Single-quoted strings are literal**, so a Windows path is written as it is:
//!   `<A 'Recipes\Line1\Etch'>`. Any other character is stored as its UTF-8 bytes.
//! - Binary values without `0x` are **decimal** (`<B 128>`), as message definition files
//!   write acknowledge codes. Some old dialects wrote bare hex (`<B FF>`); a bare one- or
//!   two-digit hex word that is not a decimal number is refused with a hint instead of being
//!   misread.
//!
//! ## Annotations, read and dropped
//!
//! Message definition files annotate messages; the parser accepts and discards:
//!
//! - a message label: `ALARM_REPORT: S5F1 W`;
//! - a data item name after the format and count: `<U4[1] CEID 1000>`, `<A MDLN 'X'>`,
//!   `<U2 $SLOT 3>`. A name starts with a letter, `_` or `$` and is not itself a value of
//!   the format (`T`/`F` are booleans, `inf`/`NaN` are floats);
//! - a property block: `<U4 CEID {Alias="EVENT"} 1000>`;
//! - comments: `* to the end of the line`, `// to the end of the line`, `/* block */`.
//!
//! ## Counts
//!
//! `[n]` must equal the element count: items for `L`, values for arrays, bytes for strings.
//! `[min..max]` requires the count to lie in the range.
//!
//! ## Templates are refused
//!
//! This crate reads **concrete** messages. Definition files also hold templates, which the
//! parser refuses with an error that says so:
//!
//! - `<V SVID>`: `V` stands for "any format", which has no encoding;
//! - `<B[1] SFCD >`: a count with no value;
//! - `<L[0] <A PRJOBID>>`: a `[0]` list holding a prototype element ("repeat this").
//!
//! Typed message definitions and templates belong to the GEM layer.

mod parse;
mod print;
