//! Item format codes (SEMI E5 §6, Table 1).

use std::fmt;

/// The format of a SECS-II item: the upper six bits of its format byte.
///
/// The discriminants are the format codes as SEMI E5 writes them, in octal.
///
/// | Format        | Octal | SML       | Element size |
/// | ------------- | ----- | --------- | ------------ |
/// | [`List`]      | 00    | `L`       | (elements)   |
/// | [`Binary`]    | 10    | `B`       | 1            |
/// | [`Boolean`]   | 11    | `BOOLEAN` | 1            |
/// | [`Ascii`]     | 20    | `A`       | 1            |
/// | [`Jis8`]      | 21    | `J`       | 1            |
/// | [`Localized`] | 22    | `C2`      | 1 (+2 header)|
/// | [`I8`]        | 30    | `I8`      | 8            |
/// | [`I1`]        | 31    | `I1`      | 1            |
/// | [`I2`]        | 32    | `I2`      | 2            |
/// | [`I4`]        | 34    | `I4`      | 4            |
/// | [`F8`]        | 40    | `F8`      | 8            |
/// | [`F4`]        | 44    | `F4`      | 4            |
/// | [`U8`]        | 50    | `U8`      | 8            |
/// | [`U1`]        | 51    | `U1`      | 1            |
/// | [`U2`]        | 52    | `U2`      | 2            |
/// | [`U4`]        | 54    | `U4`      | 4            |
///
/// [`List`]: Format::List
/// [`Binary`]: Format::Binary
/// [`Boolean`]: Format::Boolean
/// [`Ascii`]: Format::Ascii
/// [`Jis8`]: Format::Jis8
/// [`Localized`]: Format::Localized
/// [`I8`]: Format::I8
/// [`I1`]: Format::I1
/// [`I2`]: Format::I2
/// [`I4`]: Format::I4
/// [`F8`]: Format::F8
/// [`F4`]: Format::F4
/// [`U8`]: Format::U8
/// [`U1`]: Format::U1
/// [`U2`]: Format::U2
/// [`U4`]: Format::U4
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum Format {
    /// An ordered list of items; its length counts elements, not bytes.
    List = 0o00,
    /// Unspecified binary data.
    Binary = 0o10,
    /// Booleans, one byte each: zero is false, anything else true.
    Boolean = 0o11,
    /// An ASCII character string.
    Ascii = 0o20,
    /// A JIS-8 character string.
    Jis8 = 0o21,
    /// A localized (multi-byte) character string with a 2-byte encoding header (E5 §6.4).
    Localized = 0o22,
    /// 8-byte signed integers.
    I8 = 0o30,
    /// 1-byte signed integers.
    I1 = 0o31,
    /// 2-byte signed integers.
    I2 = 0o32,
    /// 4-byte signed integers.
    I4 = 0o34,
    /// 8-byte IEEE 754 floating point numbers.
    F8 = 0o40,
    /// 4-byte IEEE 754 floating point numbers.
    F4 = 0o44,
    /// 8-byte unsigned integers.
    U8 = 0o50,
    /// 1-byte unsigned integers.
    U1 = 0o51,
    /// 2-byte unsigned integers.
    U2 = 0o52,
    /// 4-byte unsigned integers.
    U4 = 0o54,
}

impl Format {
    /// Every defined format, in format-code order.
    pub const ALL: [Format; 16] = [
        Format::List,
        Format::Binary,
        Format::Boolean,
        Format::Ascii,
        Format::Jis8,
        Format::Localized,
        Format::I8,
        Format::I1,
        Format::I2,
        Format::I4,
        Format::F8,
        Format::F4,
        Format::U8,
        Format::U1,
        Format::U2,
        Format::U4,
    ];

    /// The six-bit format code.
    pub const fn code(self) -> u8 {
        self as u8
    }

    /// The format for a six-bit format code, or `None` when E5 defines none.
    ///
    /// ```
    /// use secs2::Format;
    /// assert_eq!(Format::from_code(0o54), Some(Format::U4));
    /// assert_eq!(Format::from_code(0o77), None);
    /// ```
    pub const fn from_code(code: u8) -> Option<Format> {
        Some(match code {
            0o00 => Format::List,
            0o10 => Format::Binary,
            0o11 => Format::Boolean,
            0o20 => Format::Ascii,
            0o21 => Format::Jis8,
            0o22 => Format::Localized,
            0o30 => Format::I8,
            0o31 => Format::I1,
            0o32 => Format::I2,
            0o34 => Format::I4,
            0o40 => Format::F8,
            0o44 => Format::F4,
            0o50 => Format::U8,
            0o51 => Format::U1,
            0o52 => Format::U2,
            0o54 => Format::U4,
            _ => return None,
        })
    }

    /// The size in bytes of one value, which the item length must be a multiple of.
    ///
    /// A list's length counts elements, so its "element size" is 1. A localized string's
    /// length is its bytes plus the 2-byte encoding header, so its element size is 1 too.
    pub const fn element_size(self) -> usize {
        match self {
            Format::List
            | Format::Binary
            | Format::Boolean
            | Format::Ascii
            | Format::Jis8
            | Format::Localized
            | Format::I1
            | Format::U1 => 1,
            Format::I2 | Format::U2 => 2,
            Format::I4 | Format::U4 | Format::F4 => 4,
            Format::I8 | Format::U8 | Format::F8 => 8,
        }
    }

    /// The SML name, as [`Display`](fmt::Display) prints it.
    pub const fn sml_name(self) -> &'static str {
        match self {
            Format::List => "L",
            Format::Binary => "B",
            Format::Boolean => "BOOLEAN",
            Format::Ascii => "A",
            Format::Jis8 => "J",
            Format::Localized => "C2",
            Format::I8 => "I8",
            Format::I1 => "I1",
            Format::I2 => "I2",
            Format::I4 => "I4",
            Format::F8 => "F8",
            Format::F4 => "F4",
            Format::U8 => "U8",
            Format::U1 => "U1",
            Format::U2 => "U2",
            Format::U4 => "U4",
        }
    }

    /// The format for an SML name, ignoring ASCII case.
    ///
    /// `BOOL` and `BL` are accepted as well as `BOOLEAN`.
    pub fn from_sml_name(name: &str) -> Option<Format> {
        if name.eq_ignore_ascii_case("BOOL") || name.eq_ignore_ascii_case("BL") {
            return Some(Format::Boolean);
        }
        Format::ALL
            .into_iter()
            .find(|f| f.sml_name().eq_ignore_ascii_case(name))
    }
}

impl fmt::Display for Format {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.sml_name())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_round_trip_and_nothing_else_is_defined() {
        for code in 0u8..64 {
            match Format::from_code(code) {
                Some(f) => assert_eq!(f.code(), code),
                None => assert!(!Format::ALL.iter().any(|f| f.code() == code)),
            }
        }
        assert_eq!(
            (0u8..64).filter_map(Format::from_code).count(),
            Format::ALL.len()
        );
    }

    #[test]
    fn sml_names_round_trip_in_any_case() {
        for f in Format::ALL {
            assert_eq!(Format::from_sml_name(f.sml_name()), Some(f));
            assert_eq!(Format::from_sml_name(&f.sml_name().to_lowercase()), Some(f));
        }
        assert_eq!(Format::from_sml_name("bool"), Some(Format::Boolean));
        assert_eq!(Format::from_sml_name("U3"), None);
        assert_eq!(Format::from_sml_name(""), None);
    }

    #[test]
    fn element_sizes() {
        assert_eq!(Format::U2.element_size(), 2);
        assert_eq!(Format::F4.element_size(), 4);
        assert_eq!(Format::I8.element_size(), 8);
        assert_eq!(Format::Ascii.element_size(), 1);
    }
}
