//! Item → bytes (SEMI E5 §6.2–6.4).

use crate::{EncodeError, Format, Item};

/// The largest length an item header can carry: three length bytes.
///
/// For a list it is the number of elements; for anything else the number of body bytes
/// (for a localized string, including its 2-byte encoding header).
pub const MAX_ITEM_LENGTH: usize = 0xFF_FFFF;

/// How many length bytes a length needs. Always at least one: E5 forbids zero.
fn length_bytes(length: usize) -> usize {
    match length {
        0..=0xFF => 1,
        0x100..=0xFFFF => 2,
        _ => 3,
    }
}

impl Item {
    /// The body length the item header will carry: elements for a list, otherwise bytes.
    fn header_length(&self) -> usize {
        match self {
            Item::List(items) => items.len(),
            Item::Localized { text, .. } => text.len() + 2,
            other => other.len() * other.format().element_size(),
        }
    }

    /// The number of bytes [`to_bytes`](Item::to_bytes) produces, header included.
    ///
    /// For an item too long to encode the figure is what it would take; encoding it still
    /// fails.
    pub fn encoded_len(&self) -> usize {
        let length = self.header_length();
        let header = 1 + length_bytes(length);
        match self {
            Item::List(items) => header + items.iter().map(Item::encoded_len).sum::<usize>(),
            _ => header + length,
        }
    }

    /// Encodes the item.
    ///
    /// Lengths are written with the fewest length bytes that hold them.
    ///
    /// ```
    /// use secs2::Item;
    /// // E5 6.5 example b: three ASCII characters.
    /// assert_eq!(Item::ascii("ABC").to_bytes().unwrap(), [0x41, 0x03, b'A', b'B', b'C']);
    /// assert_eq!(Item::empty_list().to_bytes().unwrap(), [0x01, 0x00]);
    /// ```
    ///
    /// # Errors
    ///
    /// [`EncodeError::TooLong`] when this item or one inside it exceeds
    /// [`MAX_ITEM_LENGTH`].
    pub fn to_bytes(&self) -> Result<Vec<u8>, EncodeError> {
        let mut out = Vec::with_capacity(self.encoded_len());
        self.encode_into(&mut out)?;
        Ok(out)
    }

    /// Appends the encoded item to `out`.
    ///
    /// # Errors
    ///
    /// As [`to_bytes`](Item::to_bytes). On error `out` is left as it was.
    pub fn encode_into(&self, out: &mut Vec<u8>) -> Result<(), EncodeError> {
        let start = out.len();
        let result = self.write(out);
        if result.is_err() {
            out.truncate(start);
        }
        result
    }

    fn write(&self, out: &mut Vec<u8>) -> Result<(), EncodeError> {
        write_header(out, self.format(), self.header_length())?;
        match self {
            Item::List(items) => {
                for item in items {
                    item.write(out)?;
                }
            }
            Item::Binary(v) | Item::Ascii(v) | Item::Jis8(v) | Item::U1(v) => {
                out.extend_from_slice(v)
            }
            Item::Localized { encoding, text } => {
                out.extend_from_slice(&encoding.to_be_bytes());
                out.extend_from_slice(text);
            }
            Item::Boolean(v) => out.extend(v.iter().map(|&b| u8::from(b))),
            Item::I1(v) => out.extend(v.iter().map(|x| x.to_be_bytes()[0])),
            Item::I2(v) => v
                .iter()
                .for_each(|x| out.extend_from_slice(&x.to_be_bytes())),
            Item::I4(v) => v
                .iter()
                .for_each(|x| out.extend_from_slice(&x.to_be_bytes())),
            Item::I8(v) => v
                .iter()
                .for_each(|x| out.extend_from_slice(&x.to_be_bytes())),
            Item::U2(v) => v
                .iter()
                .for_each(|x| out.extend_from_slice(&x.to_be_bytes())),
            Item::U4(v) => v
                .iter()
                .for_each(|x| out.extend_from_slice(&x.to_be_bytes())),
            Item::U8(v) => v
                .iter()
                .for_each(|x| out.extend_from_slice(&x.to_be_bytes())),
            Item::F4(v) => v
                .iter()
                .for_each(|x| out.extend_from_slice(&x.to_be_bytes())),
            Item::F8(v) => v
                .iter()
                .for_each(|x| out.extend_from_slice(&x.to_be_bytes())),
        }
        Ok(())
    }
}

fn write_header(out: &mut Vec<u8>, format: Format, length: usize) -> Result<(), EncodeError> {
    if length > MAX_ITEM_LENGTH {
        return Err(EncodeError::TooLong { format, length });
    }
    let n = length_bytes(length);
    out.push((format.code() << 2) | n as u8);
    out.extend_from_slice(&(length as u32).to_be_bytes()[4 - n..]);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn length_byte_boundaries() {
        assert_eq!(
            Item::Binary(vec![0; 0xFF]).to_bytes().unwrap()[..2],
            [0x21, 0xFF]
        );
        assert_eq!(
            Item::Binary(vec![0; 0x100]).to_bytes().unwrap()[..3],
            [0x22, 0x01, 0x00]
        );
        assert_eq!(
            Item::Binary(vec![0; 0xFFFF]).to_bytes().unwrap()[..3],
            [0x22, 0xFF, 0xFF]
        );
        assert_eq!(
            Item::Binary(vec![0; 0x10000]).to_bytes().unwrap()[..4],
            [0x23, 0x01, 0x00, 0x00]
        );
    }

    #[test]
    fn length_counts_bytes_not_values() {
        // 300 U2 values = 600 bytes: needs two length bytes.
        let bytes = Item::U2(vec![0; 300]).to_bytes().unwrap();
        assert_eq!(bytes[..3], [0xA8 | 2, 0x02, 0x58]);
        assert_eq!(bytes.len(), 3 + 600);
    }

    #[test]
    fn list_length_counts_elements() {
        let list = Item::List(vec![Item::u4(1); 256]);
        let bytes = list.to_bytes().unwrap();
        assert_eq!(bytes[..3], [0x02, 0x01, 0x00]);
        assert_eq!(bytes.len(), 3 + 256 * 6);
        assert_eq!(list.encoded_len(), bytes.len());
    }

    #[test]
    fn largest_item_encodes_and_one_more_fails() {
        let max = Item::Binary(vec![0; MAX_ITEM_LENGTH]);
        let bytes = max.to_bytes().unwrap();
        assert_eq!(bytes[..4], [0x23, 0xFF, 0xFF, 0xFF]);
        assert_eq!(bytes.len(), MAX_ITEM_LENGTH + 4);

        let too_long = Item::Binary(vec![0; MAX_ITEM_LENGTH + 1]);
        assert_eq!(
            too_long.to_bytes(),
            Err(EncodeError::TooLong {
                format: Format::Binary,
                length: MAX_ITEM_LENGTH + 1
            })
        );
    }

    #[test]
    fn too_long_counts_value_bytes() {
        // 0x400000 U4 values = 0x1000000 bytes, one more than three length bytes hold.
        let too_long = Item::U4(vec![0; 0x40_0000]);
        assert!(matches!(
            too_long.to_bytes(),
            Err(EncodeError::TooLong {
                length: 0x100_0000,
                ..
            })
        ));
    }

    #[test]
    fn localized_header_counts_towards_the_limit() {
        let fits = Item::localized(2, vec![0; MAX_ITEM_LENGTH - 2]);
        assert!(fits.to_bytes().is_ok());
        let too_long = Item::localized(2, vec![0; MAX_ITEM_LENGTH - 1]);
        assert!(
            matches!(too_long.to_bytes(), Err(EncodeError::TooLong { length, .. }) if length == MAX_ITEM_LENGTH + 1)
        );
    }

    #[test]
    fn failed_encode_leaves_buffer_untouched() {
        let mut out = vec![0xAA, 0xBB];
        let nested = Item::list([Item::u1(1), Item::Binary(vec![0; MAX_ITEM_LENGTH + 1])]);
        assert!(nested.encode_into(&mut out).is_err());
        assert_eq!(out, [0xAA, 0xBB]);
    }

    #[test]
    fn booleans_encode_as_zero_and_one() {
        assert_eq!(
            Item::Boolean(vec![true, false]).to_bytes().unwrap(),
            [0x25, 0x02, 0x01, 0x00]
        );
    }

    #[test]
    fn negative_integers_are_twos_complement_big_endian() {
        assert_eq!(Item::i1(-1).to_bytes().unwrap(), [0x65, 0x01, 0xFF]);
        assert_eq!(Item::i2(-2).to_bytes().unwrap(), [0x69, 0x02, 0xFF, 0xFE]);
        assert_eq!(
            Item::i4(-2).to_bytes().unwrap(),
            [0x71, 0x04, 0xFF, 0xFF, 0xFF, 0xFE]
        );
        assert_eq!(
            Item::i8(i64::MIN).to_bytes().unwrap(),
            [0x61, 0x08, 0x80, 0, 0, 0, 0, 0, 0, 0]
        );
    }

    #[test]
    fn floats_are_ieee754_big_endian() {
        assert_eq!(
            Item::f4(1.0).to_bytes().unwrap(),
            [0x91, 0x04, 0x3F, 0x80, 0x00, 0x00]
        );
        assert_eq!(
            Item::f8(-2.0).to_bytes().unwrap(),
            [0x81, 0x08, 0xC0, 0, 0, 0, 0, 0, 0, 0]
        );
    }

    #[test]
    fn unsigned_format_bytes() {
        assert_eq!(Item::u1(0xAB).to_bytes().unwrap(), [0xA5, 0x01, 0xAB]);
        assert_eq!(
            Item::u2(0x1234).to_bytes().unwrap(),
            [0xA9, 0x02, 0x12, 0x34]
        );
        assert_eq!(
            Item::u4(0x12345678).to_bytes().unwrap(),
            [0xB1, 0x04, 0x12, 0x34, 0x56, 0x78]
        );
        assert_eq!(
            Item::u8(0x0102030405060708).to_bytes().unwrap(),
            [0xA1, 0x08, 1, 2, 3, 4, 5, 6, 7, 8]
        );
    }

    #[test]
    fn localized_writes_encoding_header() {
        assert_eq!(
            Item::utf8("é").to_bytes().unwrap(),
            [0x49, 0x04, 0x00, 0x02, 0xC3, 0xA9]
        );
        assert_eq!(
            Item::localized(0xFFFF, "").to_bytes().unwrap(),
            [0x49, 0x02, 0xFF, 0xFF]
        );
    }

    #[test]
    fn empty_arrays() {
        for f in Format::ALL {
            let item = Item::empty(f);
            let bytes = item.to_bytes().unwrap();
            let expected_len = if f == Format::Localized { 2 } else { 0 };
            assert_eq!(bytes[0], (f.code() << 2) | 1, "{f}");
            assert_eq!(bytes[1] as usize, expected_len, "{f}");
        }
    }
}
