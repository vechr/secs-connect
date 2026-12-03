//! # secs2 — the SECS-II message codec
//!
//! SECS-II (SEMI E5) is the message format of SECS/GEM, the protocol semiconductor and
//! electronics equipment speaks to its host. This crate turns SECS-II message bodies into
//! Rust values and back, and reads and writes SML, their text form. It has no runtime
//! dependencies, does no I/O, and is the bottom layer of the `secs-connect` workspace: the
//! HSMS transport and the GEM host layer build on it.
//!
//! [`Item`] is a dynamic tree that holds any body, the way it arrives off the wire. Typed
//! message definitions (SxFy with named data items, templates) belong to the GEM layer, not
//! here.
//!
//! ## Example
//!
//! ```
//! use secs2::{Item, Message};
//!
//! // S1F3 W: "send me status variables 1001 and 1002".
//! let request = Message::new(1, 3, true, Some(Item::list([Item::u4(1001), Item::u4(1002)])))?;
//! let body: Vec<u8> = request.encode_body()?;
//! assert_eq!(body, [0x01, 0x02, 0xB1, 0x04, 0, 0, 0x03, 0xE9, 0xB1, 0x04, 0, 0, 0x03, 0xEA]);
//!
//! // The equipment answers S1F4 with the values; decode its body.
//! let reply_body = [0x01, 0x02, 0x41, 0x04, b'I', b'D', b'L', b'E', 0x91, 0x04, 0x42, 0x91, 0x00, 0x00];
//! let reply = Message::decode_body(1, 4, false, &reply_body)?;
//! let values = reply.body().and_then(|b| b.as_list()).unwrap();
//! assert_eq!(values[0].as_str(), Some("IDLE"));
//! assert_eq!(values[1].to_f64(), Some(72.5));
//!
//! // Log it as SML, and read SML back.
//! assert_eq!(reply.to_string(), r#"S1F4 <L [2] <A "IDLE"> <F4 72.5>> ."#);
//! assert_eq!(secs2::Message::from_sml(&reply.to_string())?, reply);
//! # Ok::<(), secs2::Error>(())
//! ```
//!
//! ## What is where
//!
//! - [`Item`] — the body tree: lists and the 15 value formats of E5 Table 1, constructors,
//!   accessors, encoding ([`to_bytes`](Item::to_bytes)) and decoding
//!   ([`decode`](Item::decode)).
//! - [`Format`] — the format codes.
//! - [`Message`] — stream, function, W-bit and body.
//! - [`DecodeLimits`] — bounds for untrusted input.
//! - [`sml`] — the SML dialect, its grammar and guarantees.
//! - [`Error`] and the specific [`EncodeError`], [`DecodeError`], [`SmlError`],
//!   [`StreamOutOfRange`].
//!
//! ## Guarantees
//!
//! - **Exact.** `Item::decode(&item.to_bytes()?) == item` for every item that fits the length
//!   limit, and `Item::from_sml(&item.to_string()) == item` for every item without an
//!   unusual NaN payload. Both are checked by property tests over random trees.
//! - **Strict where E5 is strict.** Unknown format codes, a format byte with zero length
//!   bytes, lengths that are not a multiple of the value size and trailing bytes are errors.
//! - **Lenient where real equipment is.** Lengths written with more length bytes than needed
//!   are accepted, any non-zero boolean byte is true, string bytes need not be UTF-8.
//! - **Safe on hostile input.** Decoding never panics, never allocates beyond what the input
//!   can fill, does not recurse, and is bounded by [`DecodeLimits`]. Checked by randomized
//!   tests over arbitrary and mutated bytes, and by the cargo-fuzz targets in `fuzz/`.
//! - **No `unsafe`.**

#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod decode;
mod encode;
mod error;
mod format;
mod item;
mod message;
pub mod sml;

pub use decode::DecodeLimits;
pub use encode::MAX_ITEM_LENGTH;
pub use error::{DecodeError, DecodeErrorKind, EncodeError, Error, SmlError, StreamOutOfRange};
pub use format::Format;
pub use item::{Item, encoding};
pub use message::Message;

/// Compiles and runs the README examples as doctests, so the documentation cannot drift.
/// (The workspace README is tested by the `secs-testkit` crate, which reaches every layer.)
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct CrateReadme;
