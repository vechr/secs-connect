//! Bytes → item (SEMI E5 §6.2–6.4).
//!
//! The decoder is written for input from the network, which is untrusted:
//!
//! - it never panics and never reads past the input;
//! - it never allocates more than the input can fill, whatever a header claims (a list header
//!   claiming 16 million elements followed by nothing allocates nothing of that size);
//! - it is iterative, so nesting depth costs heap, not stack, and is capped by
//!   [`DecodeLimits::max_depth`];
//! - the total number of items is capped by [`DecodeLimits::max_items`], which bounds memory
//!   for bodies made of many tiny items.

use crate::{DecodeError, DecodeErrorKind, Format, Item};

/// Bounds applied while decoding, to keep hostile or corrupt input from exhausting memory.
///
/// ```
/// use secs2::{DecodeLimits, Item};
/// let limits = DecodeLimits { max_depth: 2, ..DecodeLimits::default() };
/// let three_deep = [0x01, 0x01, 0x01, 0x01, 0x01, 0x00];
/// assert!(Item::decode_with(&three_deep, limits).is_err());
/// assert!(Item::decode(&three_deep).is_ok());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DecodeLimits {
    /// The deepest list nesting accepted; a top-level list is depth 1. Default 64.
    pub max_depth: usize,
    /// The most items (lists included) one body may contain. Default 1,048,576.
    pub max_items: usize,
}

impl DecodeLimits {
    /// The defaults: depth 64, 1,048,576 items.
    pub const DEFAULT: DecodeLimits = DecodeLimits {
        max_depth: 64,
        max_items: 1 << 20,
    };
}

impl Default for DecodeLimits {
    fn default() -> DecodeLimits {
        DecodeLimits::DEFAULT
    }
}

impl Item {
    /// Decodes one item that must span the whole input, with [`DecodeLimits::DEFAULT`].
    ///
    /// ```
    /// use secs2::Item;
    /// // E5 6.5 example a: one binary byte 10101010.
    /// assert_eq!(Item::decode(&[0x21, 0x01, 0xAA]).unwrap(), Item::binary_byte(0xAA));
    /// // Trailing bytes are an error: a message body is exactly one item.
    /// assert!(Item::decode(&[0x21, 0x01, 0xAA, 0x00]).is_err());
    /// ```
    ///
    /// # Errors
    ///
    /// A [`DecodeError`] saying what was wrong and at which byte.
    pub fn decode(bytes: &[u8]) -> Result<Item, DecodeError> {
        Item::decode_with(bytes, DecodeLimits::DEFAULT)
    }

    /// Decodes one item that must span the whole input.
    ///
    /// # Errors
    ///
    /// As [`decode`](Item::decode), plus the limit errors.
    pub fn decode_with(bytes: &[u8], limits: DecodeLimits) -> Result<Item, DecodeError> {
        let (item, used) = Item::decode_prefix(bytes, limits)?;
        if used < bytes.len() {
            return Err(DecodeError {
                offset: used,
                kind: DecodeErrorKind::TrailingBytes {
                    count: bytes.len() - used,
                },
            });
        }
        Ok(item)
    }

    /// Decodes the item at the start of `bytes` and returns it with the number of bytes it
    /// took. Whatever follows is left alone.
    ///
    /// ```
    /// use secs2::{DecodeLimits, Item};
    /// let (item, used) = Item::decode_prefix(&[0xA5, 0x01, 0x07, 0xFF], DecodeLimits::DEFAULT).unwrap();
    /// assert_eq!((item, used), (Item::u1(7), 3));
    /// ```
    ///
    /// # Errors
    ///
    /// As [`decode_with`](Item::decode_with), except that trailing bytes are not an error.
    pub fn decode_prefix(bytes: &[u8], limits: DecodeLimits) -> Result<(Item, usize), DecodeError> {
        if bytes.is_empty() {
            return Err(DecodeError {
                offset: 0,
                kind: DecodeErrorKind::Empty,
            });
        }
        let mut reader = Reader { bytes, pos: 0 };
        // Open lists: the elements read so far and how many are still to come.
        let mut open: Vec<(Vec<Item>, usize)> = Vec::new();
        let mut items = 0usize;

        loop {
            let start = reader.pos;
            let (format, length) = reader.header()?;

            items += 1;
            if items > limits.max_items {
                return Err(error(
                    start,
                    DecodeErrorKind::TooManyItems {
                        max_items: limits.max_items,
                    },
                ));
            }

            let mut item = if format == Format::List {
                if open.len() >= limits.max_depth {
                    return Err(error(
                        start,
                        DecodeErrorKind::TooDeep {
                            max_depth: limits.max_depth,
                        },
                    ));
                }
                if length > 0 {
                    // Every element takes at least two bytes, so the input bounds the
                    // capacity, whatever the header claims.
                    let capacity = length.min(reader.remaining() / 2);
                    open.push((Vec::with_capacity(capacity), length));
                    continue;
                }
                Item::List(Vec::new())
            } else {
                reader.body(start, format, length)?
            };

            // Hand the finished item to its list, closing every list it completes.
            loop {
                let Some((elements, remaining)) = open.last_mut() else {
                    return Ok((item, reader.pos));
                };
                elements.push(item);
                *remaining -= 1;
                if *remaining > 0 {
                    break;
                }
                let Some((elements, _)) = open.pop() else {
                    unreachable!("a list was just borrowed from the stack")
                };
                item = Item::List(elements);
            }
        }
    }
}

fn error(offset: usize, kind: DecodeErrorKind) -> DecodeError {
    DecodeError { offset, kind }
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl Reader<'_> {
    fn remaining(&self) -> usize {
        self.bytes.len() - self.pos
    }

    /// Reads an item header: the format and the length (elements for a list, else bytes).
    fn header(&mut self) -> Result<(Format, usize), DecodeError> {
        let start = self.pos;
        let Some(&format_byte) = self.bytes.get(start) else {
            // The smallest item is a format byte and one length byte.
            return Err(error(start, DecodeErrorKind::UnexpectedEof { needed: 2 }));
        };
        let length_bytes = usize::from(format_byte & 0b11);
        if length_bytes == 0 {
            return Err(error(start, DecodeErrorKind::ZeroLengthBytes));
        }
        let code = format_byte >> 2;
        let Some(format) = Format::from_code(code) else {
            return Err(error(start, DecodeErrorKind::UnknownFormat { code }));
        };
        let available = self.remaining() - 1;
        if available < length_bytes {
            return Err(error(
                start,
                DecodeErrorKind::UnexpectedEof {
                    needed: length_bytes - available,
                },
            ));
        }
        let length = self.bytes[start + 1..start + 1 + length_bytes]
            .iter()
            .fold(0usize, |acc, &b| (acc << 8) | usize::from(b));
        self.pos = start + 1 + length_bytes;
        Ok((format, length))
    }

    /// Reads a non-list item's body of `length` bytes.
    fn body(&mut self, start: usize, format: Format, length: usize) -> Result<Item, DecodeError> {
        if length % format.element_size() != 0 {
            return Err(error(
                start,
                DecodeErrorKind::MisalignedLength { format, length },
            ));
        }
        if format == Format::Localized && length < 2 {
            return Err(error(start, DecodeErrorKind::LocalizedTooShort { length }));
        }
        if self.remaining() < length {
            return Err(error(
                start,
                DecodeErrorKind::UnexpectedEof {
                    needed: length - self.remaining(),
                },
            ));
        }
        let data = &self.bytes[self.pos..self.pos + length];
        self.pos += length;

        Ok(match format {
            Format::List => unreachable!("lists are read by decode_prefix"),
            Format::Binary => Item::Binary(data.to_vec()),
            Format::Boolean => Item::Boolean(data.iter().map(|&b| b != 0).collect()),
            Format::Ascii => Item::Ascii(data.to_vec()),
            Format::Jis8 => Item::Jis8(data.to_vec()),
            Format::Localized => Item::Localized {
                encoding: u16::from_be_bytes(be(&data[..2])),
                text: data[2..].to_vec(),
            },
            Format::U1 => Item::U1(data.to_vec()),
            Format::I1 => Item::I1(data.iter().map(|&b| i8::from_be_bytes([b])).collect()),
            Format::I2 => Item::I2(values(data, i16::from_be_bytes)),
            Format::I4 => Item::I4(values(data, i32::from_be_bytes)),
            Format::I8 => Item::I8(values(data, i64::from_be_bytes)),
            Format::U2 => Item::U2(values(data, u16::from_be_bytes)),
            Format::U4 => Item::U4(values(data, u32::from_be_bytes)),
            Format::U8 => Item::U8(values(data, u64::from_be_bytes)),
            Format::F4 => Item::F4(values(data, f32::from_be_bytes)),
            Format::F8 => Item::F8(values(data, f64::from_be_bytes)),
        })
    }
}

/// Copies an `N`-byte slice into an array. The caller guarantees the length.
fn be<const N: usize>(chunk: &[u8]) -> [u8; N] {
    let mut array = [0u8; N];
    array.copy_from_slice(chunk);
    array
}

fn values<T, const N: usize>(data: &[u8], from_be: fn([u8; N]) -> T) -> Vec<T> {
    data.chunks_exact(N).map(|c| from_be(be(c))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(bytes: &[u8]) -> DecodeErrorKind {
        Item::decode(bytes).unwrap_err().kind
    }

    #[test]
    fn empty_input() {
        assert_eq!(kind(&[]), DecodeErrorKind::Empty);
    }

    #[test]
    fn zero_length_bytes_is_illegal() {
        for f in Format::ALL {
            let e = Item::decode(&[f.code() << 2, 0]).unwrap_err();
            assert_eq!(
                e,
                DecodeError {
                    offset: 0,
                    kind: DecodeErrorKind::ZeroLengthBytes
                }
            );
        }
    }

    #[test]
    fn every_undefined_format_code_is_rejected() {
        for code in (0u8..64).filter(|c| Format::from_code(*c).is_none()) {
            assert_eq!(
                kind(&[(code << 2) | 1, 0]),
                DecodeErrorKind::UnknownFormat { code },
                "code {code:o}"
            );
        }
    }

    #[test]
    fn misaligned_lengths() {
        assert_eq!(
            kind(&[0xA9, 0x03, 0, 0, 0]),
            DecodeErrorKind::MisalignedLength {
                format: Format::U2,
                length: 3
            }
        );
        assert_eq!(
            kind(&[0x91, 0x06, 0, 0, 0, 0, 0, 0]),
            DecodeErrorKind::MisalignedLength {
                format: Format::F4,
                length: 6
            }
        );
        assert_eq!(
            kind(&[0x61, 0x04, 0, 0, 0, 0]),
            DecodeErrorKind::MisalignedLength {
                format: Format::I8,
                length: 4
            }
        );
    }

    #[test]
    fn localized_needs_its_header() {
        assert_eq!(
            kind(&[0x49, 0x00]),
            DecodeErrorKind::LocalizedTooShort { length: 0 }
        );
        assert_eq!(
            kind(&[0x49, 0x01, 0x00]),
            DecodeErrorKind::LocalizedTooShort { length: 1 }
        );
        assert_eq!(
            Item::decode(&[0x49, 0x02, 0x00, 0x02]).unwrap(),
            Item::utf8("")
        );
    }

    #[test]
    fn truncation_reports_how_much_is_missing() {
        // Header cut inside its length bytes.
        assert_eq!(
            kind(&[0x23, 0x00]),
            DecodeErrorKind::UnexpectedEof { needed: 2 }
        );
        assert_eq!(kind(&[0x21]), DecodeErrorKind::UnexpectedEof { needed: 1 });
        // Body cut short.
        assert_eq!(
            kind(&[0x41, 0x05, b'A', b'B']),
            DecodeErrorKind::UnexpectedEof { needed: 3 }
        );
        // List missing elements.
        assert_eq!(
            Item::decode(&[0x01, 0x02, 0xA5, 0x01, 0x07]).unwrap_err(),
            DecodeError {
                offset: 5,
                kind: DecodeErrorKind::UnexpectedEof { needed: 2 }
            }
        );
    }

    #[test]
    fn huge_claimed_list_allocates_nothing_large() {
        // 16,777,215 elements claimed, none present.
        let e = Item::decode(&[0x03, 0xFF, 0xFF, 0xFF]).unwrap_err();
        assert_eq!(e.kind, DecodeErrorKind::UnexpectedEof { needed: 2 });
        // A huge binary claimed with three bytes present.
        let e = Item::decode(&[0x23, 0xFF, 0xFF, 0xFF, 1, 2, 3]).unwrap_err();
        assert_eq!(
            e.kind,
            DecodeErrorKind::UnexpectedEof {
                needed: 0xFF_FFFF - 3
            }
        );
    }

    #[test]
    fn non_minimal_length_bytes_are_accepted() {
        assert_eq!(
            Item::decode(&[0x22, 0x00, 0x01, 0x7F]).unwrap(),
            Item::binary_byte(0x7F)
        );
        assert_eq!(
            Item::decode(&[0x23, 0x00, 0x00, 0x01, 0x7F]).unwrap(),
            Item::binary_byte(0x7F)
        );
        assert_eq!(
            Item::decode(&[0x03, 0x00, 0x00, 0x00]).unwrap(),
            Item::empty_list()
        );
        assert_eq!(
            Item::decode(&[0x02, 0x00, 0x01, 0xA5, 0x01, 0x01]).unwrap(),
            Item::list([Item::u1(1)])
        );
    }

    #[test]
    fn any_nonzero_byte_is_true() {
        assert_eq!(
            Item::decode(&[0x25, 0x04, 0x00, 0x01, 0x80, 0xFF]).unwrap(),
            Item::Boolean(vec![false, true, true, true])
        );
    }

    #[test]
    fn nested_lists_close_correctly() {
        // <L [2] <L [2] <U1 1> <L [0]>> <U1 2>>
        let bytes = [
            0x01, 0x02, 0x01, 0x02, 0xA5, 0x01, 0x01, 0x01, 0x00, 0xA5, 0x01, 0x02,
        ];
        assert_eq!(
            Item::decode(&bytes).unwrap(),
            Item::list([Item::list([Item::u1(1), Item::empty_list()]), Item::u1(2),])
        );
    }

    #[test]
    fn depth_limit_is_exact() {
        let nested = |depth: usize| {
            let mut bytes = vec![];
            for _ in 0..depth - 1 {
                bytes.extend([0x01, 0x01]);
            }
            bytes.extend([0x01, 0x00]);
            bytes
        };
        let limits = DecodeLimits {
            max_depth: 5,
            ..DecodeLimits::DEFAULT
        };
        assert!(Item::decode_with(&nested(5), limits).is_ok());
        let e = Item::decode_with(&nested(6), limits).unwrap_err();
        assert_eq!(
            e,
            DecodeError {
                offset: 10,
                kind: DecodeErrorKind::TooDeep { max_depth: 5 }
            }
        );

        let no_lists = DecodeLimits {
            max_depth: 0,
            ..DecodeLimits::DEFAULT
        };
        assert!(Item::decode_with(&[0x01, 0x00], no_lists).is_err());
        assert!(Item::decode_with(&[0xA5, 0x01, 0x00], no_lists).is_ok());
    }

    #[test]
    fn very_deep_nesting_does_not_overflow_the_stack() {
        let depth = 200_000;
        let mut bytes = Vec::with_capacity(depth * 2);
        for _ in 0..depth - 1 {
            bytes.extend([0x01, 0x01]);
        }
        bytes.extend([0x01, 0x00]);
        // Rejected by the default limit...
        assert!(matches!(
            kind(&bytes),
            DecodeErrorKind::TooDeep { max_depth: 64 }
        ));
        // ...and decoded without recursion when the limit allows it.
        let limits = DecodeLimits {
            max_depth: usize::MAX,
            ..DecodeLimits::DEFAULT
        };
        let item = Item::decode_with(&bytes, limits).unwrap();
        // Take it apart iteratively too: dropping a 200,000-deep tree recursively would
        // overflow the test thread's stack.
        let mut current = item;
        let mut seen = 1;
        while let Item::List(mut children) = current {
            match children.pop() {
                Some(child) => {
                    current = child;
                    seen += 1;
                }
                None => break,
            }
        }
        assert_eq!(seen, depth);
    }

    #[test]
    fn item_limit_counts_lists_and_leaves() {
        // <L [3] <U1 1> <U1 2> <U1 3>> is four items.
        let bytes = [0x01, 0x03, 0xA5, 1, 1, 0xA5, 1, 2, 0xA5, 1, 3];
        assert!(
            Item::decode_with(
                &bytes,
                DecodeLimits {
                    max_items: 4,
                    ..DecodeLimits::DEFAULT
                }
            )
            .is_ok()
        );
        assert_eq!(
            Item::decode_with(
                &bytes,
                DecodeLimits {
                    max_items: 3,
                    ..DecodeLimits::DEFAULT
                }
            )
            .unwrap_err(),
            DecodeError {
                offset: 8,
                kind: DecodeErrorKind::TooManyItems { max_items: 3 }
            }
        );
    }

    #[test]
    fn trailing_bytes() {
        assert_eq!(
            Item::decode(&[0x01, 0x00, 0xA5]).unwrap_err(),
            DecodeError {
                offset: 2,
                kind: DecodeErrorKind::TrailingBytes { count: 1 }
            }
        );
    }

    #[test]
    fn prefix_reports_bytes_used() {
        let bytes = [0x01, 0x01, 0x41, 0x01, b'X', 0xDE, 0xAD];
        let (item, used) = Item::decode_prefix(&bytes, DecodeLimits::DEFAULT).unwrap();
        assert_eq!(item, Item::list([Item::ascii("X")]));
        assert_eq!(used, 5);
    }
}
