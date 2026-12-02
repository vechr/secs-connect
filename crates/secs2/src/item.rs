//! The [`Item`] tree: a SECS-II message body.

use crate::Format;

/// A SECS-II data item: a list of items, or an array of values of one format.
///
/// Every non-list variant is an **array**. A single value is an array of length one, and an
/// empty array is legal (E5 gives a zero length a meaning per message, often "all" or "none").
///
/// Character strings ([`Ascii`](Item::Ascii), [`Jis8`](Item::Jis8),
/// [`Localized`](Item::Localized)) hold raw bytes rather than `String`: E5 leaves non-printing
/// characters to the equipment, and real equipment sends bytes that are not UTF-8. Keeping the
/// bytes makes decoding lossless; [`as_str`](Item::as_str) gives a `&str` when the bytes are
/// valid UTF-8.
///
/// # Equality
///
/// Floats compare by their **bit pattern**, so `F4(NaN) == F4(NaN)` and `F4(0.0) != F4(-0.0)`.
/// Two items are equal exactly when they encode to the same bytes, which is what a codec
/// needs, and it lets `Item` implement [`Eq`].
///
/// # Building items
///
/// ```
/// use secs2::Item;
///
/// // S1F3's body: request SVIDs 1001 and 1002.
/// let body = Item::list([Item::u4(1001), Item::u4(1002)]);
/// assert_eq!(body.len(), 2);
///
/// // `From` conversions pick the obvious format.
/// assert_eq!(Item::from("PPID-01"), Item::ascii("PPID-01"));
/// assert_eq!(Item::from(7u16), Item::u2(7));
/// assert_eq!(Item::from(vec![Item::from(true)]), Item::list([Item::boolean(true)]));
/// ```
#[derive(Debug, Clone)]
pub enum Item {
    /// `L`: an ordered list of items of any format.
    List(Vec<Item>),
    /// `B`: unspecified binary data. Most acknowledge codes (`COMMACK`, `HCACK`, …) are `B`.
    Binary(Vec<u8>),
    /// `BOOLEAN`: decoded as zero = false, anything else = true; encoded as `0x00`/`0x01`.
    Boolean(Vec<bool>),
    /// `A`: an ASCII string, as raw bytes.
    Ascii(Vec<u8>),
    /// `J`: a JIS-8 string, as raw bytes.
    Jis8(Vec<u8>),
    /// `C2`: a localized string (E5 §6.4): an encoding code and the string's raw bytes.
    ///
    /// The encoding codes E5 defines are in [`encoding`](crate::encoding); `2` is UTF-8.
    /// The bytes are not checked against the encoding.
    Localized {
        /// The 16-bit encoding code of the localized string header.
        encoding: u16,
        /// The string, in that encoding.
        text: Vec<u8>,
    },
    /// `I1`: 1-byte signed integers.
    I1(Vec<i8>),
    /// `I2`: 2-byte signed integers.
    I2(Vec<i16>),
    /// `I4`: 4-byte signed integers.
    I4(Vec<i32>),
    /// `I8`: 8-byte signed integers.
    I8(Vec<i64>),
    /// `U1`: 1-byte unsigned integers.
    U1(Vec<u8>),
    /// `U2`: 2-byte unsigned integers.
    U2(Vec<u16>),
    /// `U4`: 4-byte unsigned integers.
    U4(Vec<u32>),
    /// `U8`: 8-byte unsigned integers.
    U8(Vec<u64>),
    /// `F4`: 4-byte IEEE 754 floats.
    F4(Vec<f32>),
    /// `F8`: 8-byte IEEE 754 floats.
    F8(Vec<f64>),
}

/// The localized-string encoding codes defined by SEMI E5 §6.4.
///
/// Codes 15–32767 are reserved; 32768–65535 are free for custom use.
pub mod encoding {
    /// ISO 10646 UCS-2 (Unicode 2.0).
    pub const UCS2: u16 = 1;
    /// UTF-8.
    pub const UTF8: u16 = 2;
    /// ISO 646-1991, 7-bit ASCII.
    pub const ASCII: u16 = 3;
    /// ISO 8859-1, Latin-1.
    pub const LATIN1: u16 = 4;
    /// ISO 8859-11 (proposed), Thai.
    pub const ISO_8859_11: u16 = 5;
    /// TIS 620, Thai.
    pub const TIS620: u16 = 6;
    /// IS 13194 (1991), ISCII.
    pub const ISCII: u16 = 7;
    /// Shift JIS.
    pub const SHIFT_JIS: u16 = 8;
    /// Japanese EUC-JP.
    pub const EUC_JP: u16 = 9;
    /// Korean EUC-KR.
    pub const EUC_KR: u16 = 10;
    /// Simplified Chinese GB.
    pub const GB: u16 = 11;
    /// Simplified Chinese EUC-CN.
    pub const EUC_CN: u16 = 12;
    /// Traditional Chinese Big5.
    pub const BIG5: u16 = 13;
    /// Traditional Chinese EUC-TW.
    pub const EUC_TW: u16 = 14;
}

macro_rules! scalar_constructors {
    ($($(#[$doc:meta])* $name:ident: $ty:ty => $variant:ident;)*) => {
        $(
            $(#[$doc])*
            pub fn $name(value: $ty) -> Item {
                Item::$variant(vec![value])
            }
        )*
    };
}

impl Item {
    /// A list of items.
    pub fn list(items: impl IntoIterator<Item = Item>) -> Item {
        Item::List(items.into_iter().collect())
    }

    /// An empty list, `<L [0]>`.
    pub fn empty_list() -> Item {
        Item::List(Vec::new())
    }

    /// An empty item of any format: `<L [0]>`, `<U4>`, `<A "">`, …
    ///
    /// An empty localized string gets encoding code 0 ("none").
    pub fn empty(format: Format) -> Item {
        match format {
            Format::List => Item::List(Vec::new()),
            Format::Binary => Item::Binary(Vec::new()),
            Format::Boolean => Item::Boolean(Vec::new()),
            Format::Ascii => Item::Ascii(Vec::new()),
            Format::Jis8 => Item::Jis8(Vec::new()),
            Format::Localized => Item::localized(0, Vec::new()),
            Format::I1 => Item::I1(Vec::new()),
            Format::I2 => Item::I2(Vec::new()),
            Format::I4 => Item::I4(Vec::new()),
            Format::I8 => Item::I8(Vec::new()),
            Format::U1 => Item::U1(Vec::new()),
            Format::U2 => Item::U2(Vec::new()),
            Format::U4 => Item::U4(Vec::new()),
            Format::U8 => Item::U8(Vec::new()),
            Format::F4 => Item::F4(Vec::new()),
            Format::F8 => Item::F8(Vec::new()),
        }
    }

    /// Binary data.
    pub fn binary(bytes: impl Into<Vec<u8>>) -> Item {
        Item::Binary(bytes.into())
    }

    /// An ASCII string. Accepts `&str`, `String`, `&[u8]` or `Vec<u8>`.
    pub fn ascii(text: impl Into<Vec<u8>>) -> Item {
        Item::Ascii(text.into())
    }

    /// A JIS-8 string, as raw bytes.
    pub fn jis8(text: impl Into<Vec<u8>>) -> Item {
        Item::Jis8(text.into())
    }

    /// A localized string with an explicit encoding code and raw bytes.
    pub fn localized(encoding: u16, text: impl Into<Vec<u8>>) -> Item {
        Item::Localized {
            encoding,
            text: text.into(),
        }
    }

    /// A UTF-8 localized string (encoding code 2).
    pub fn utf8(text: &str) -> Item {
        Item::localized(encoding::UTF8, text)
    }

    scalar_constructors! {
        /// A single binary byte, as acknowledge codes are sent.
        binary_byte: u8 => Binary;
        /// A single boolean.
        boolean: bool => Boolean;
        /// A single `I1`.
        i1: i8 => I1;
        /// A single `I2`.
        i2: i16 => I2;
        /// A single `I4`.
        i4: i32 => I4;
        /// A single `I8`.
        i8: i64 => I8;
        /// A single `U1`.
        u1: u8 => U1;
        /// A single `U2`.
        u2: u16 => U2;
        /// A single `U4`.
        u4: u32 => U4;
        /// A single `U8`.
        u8: u64 => U8;
        /// A single `F4`.
        f4: f32 => F4;
        /// A single `F8`.
        f8: f64 => F8;
    }

    /// The item's format.
    pub fn format(&self) -> Format {
        match self {
            Item::List(_) => Format::List,
            Item::Binary(_) => Format::Binary,
            Item::Boolean(_) => Format::Boolean,
            Item::Ascii(_) => Format::Ascii,
            Item::Jis8(_) => Format::Jis8,
            Item::Localized { .. } => Format::Localized,
            Item::I1(_) => Format::I1,
            Item::I2(_) => Format::I2,
            Item::I4(_) => Format::I4,
            Item::I8(_) => Format::I8,
            Item::U1(_) => Format::U1,
            Item::U2(_) => Format::U2,
            Item::U4(_) => Format::U4,
            Item::U8(_) => Format::U8,
            Item::F4(_) => Format::F4,
            Item::F8(_) => Format::F8,
        }
    }

    /// The number of elements: a list's items, an array's values, a string's bytes.
    ///
    /// This is the count SML shows in brackets, not the encoded length (see
    /// [`encoded_len`](Item::encoded_len)). A localized string counts its text bytes only.
    pub fn len(&self) -> usize {
        match self {
            Item::List(v) => v.len(),
            Item::Binary(v) | Item::Ascii(v) | Item::Jis8(v) | Item::U1(v) => v.len(),
            Item::Localized { text, .. } => text.len(),
            Item::Boolean(v) => v.len(),
            Item::I1(v) => v.len(),
            Item::I2(v) => v.len(),
            Item::I4(v) => v.len(),
            Item::I8(v) => v.len(),
            Item::U2(v) => v.len(),
            Item::U4(v) => v.len(),
            Item::U8(v) => v.len(),
            Item::F4(v) => v.len(),
            Item::F8(v) => v.len(),
        }
    }

    /// Whether [`len`](Item::len) is zero.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Whether this is a list.
    pub fn is_list(&self) -> bool {
        matches!(self, Item::List(_))
    }

    /// The list's elements, or `None` for a non-list.
    pub fn as_list(&self) -> Option<&[Item]> {
        match self {
            Item::List(items) => Some(items),
            _ => None,
        }
    }

    /// The list's elements, mutably, or `None` for a non-list.
    pub fn as_list_mut(&mut self) -> Option<&mut Vec<Item>> {
        match self {
            Item::List(items) => Some(items),
            _ => None,
        }
    }

    /// The list's elements by value, or the item back when it is not a list.
    pub fn into_list(self) -> Result<Vec<Item>, Item> {
        match self {
            Item::List(items) => Ok(items),
            other => Err(other),
        }
    }

    /// The `index`-th element of a list, or `None` when out of range or not a list.
    ///
    /// ```
    /// use secs2::Item;
    /// let body = Item::list([Item::binary_byte(0), Item::ascii("OK")]);
    /// assert_eq!(body.get(1).and_then(Item::as_str), Some("OK"));
    /// assert_eq!(body.get(2), None);
    /// ```
    pub fn get(&self, index: usize) -> Option<&Item> {
        self.as_list()?.get(index)
    }

    /// The raw bytes of a `B`, `A`, `J`, `U1` or `C2` item.
    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Item::Binary(v) | Item::Ascii(v) | Item::Jis8(v) | Item::U1(v) => Some(v),
            Item::Localized { text, .. } => Some(text),
            _ => None,
        }
    }

    /// The text of an `A`, `J`, or UTF-8/ASCII `C2` item, when its bytes are valid UTF-8.
    ///
    /// JIS-8 shares ASCII's lower half, so a `J` item of plain ASCII reads back too. A `C2`
    /// item in any other encoding returns `None`: use [`as_bytes`](Item::as_bytes).
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Item::Ascii(v) | Item::Jis8(v) => std::str::from_utf8(v).ok(),
            Item::Localized { encoding, text }
                if *encoding == encoding::UTF8 || *encoding == encoding::ASCII =>
            {
                std::str::from_utf8(text).ok()
            }
            _ => None,
        }
    }

    /// The value of a single-element `BOOLEAN` item.
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Item::Boolean(v) if v.len() == 1 => Some(v[0]),
            _ => None,
        }
    }

    /// The value of a single-element integer or `B` item, as `u64`.
    ///
    /// Any integer width is accepted, because equipment differ in which width they use for
    /// an ID (`U2` vs `U4`, sometimes `I4`). A negative value returns `None`. A single `B`
    /// byte is accepted because acknowledge codes are binary.
    ///
    /// ```
    /// use secs2::Item;
    /// assert_eq!(Item::u2(7).to_u64(), Some(7));
    /// assert_eq!(Item::i4(7).to_u64(), Some(7));
    /// assert_eq!(Item::i4(-7).to_u64(), None);
    /// assert_eq!(Item::binary_byte(0).to_u64(), Some(0));
    /// assert_eq!(Item::U4(vec![1, 2]).to_u64(), None); // not a single value
    /// ```
    pub fn to_u64(&self) -> Option<u64> {
        match self {
            Item::Binary(v) | Item::U1(v) => single(v).map(u64::from),
            Item::U2(v) => single(v).map(u64::from),
            Item::U4(v) => single(v).map(u64::from),
            Item::U8(v) => single(v),
            Item::I1(v) => single(v).and_then(|x| u64::try_from(x).ok()),
            Item::I2(v) => single(v).and_then(|x| u64::try_from(x).ok()),
            Item::I4(v) => single(v).and_then(|x| u64::try_from(x).ok()),
            Item::I8(v) => single(v).and_then(|x| u64::try_from(x).ok()),
            _ => None,
        }
    }

    /// The value of a single-element integer or `B` item, as `i64`.
    ///
    /// A `U8` above `i64::MAX` returns `None`.
    pub fn to_i64(&self) -> Option<i64> {
        match self {
            Item::Binary(v) | Item::U1(v) => single(v).map(i64::from),
            Item::U2(v) => single(v).map(i64::from),
            Item::U4(v) => single(v).map(i64::from),
            Item::U8(v) => single(v).and_then(|x| i64::try_from(x).ok()),
            Item::I1(v) => single(v).map(i64::from),
            Item::I2(v) => single(v).map(i64::from),
            Item::I4(v) => single(v).map(i64::from),
            Item::I8(v) => single(v),
            _ => None,
        }
    }

    /// The value of a single-element numeric item, as `f64`.
    ///
    /// Integers convert with `as`, so an `I8`/`U8` beyond 2^53 is rounded.
    pub fn to_f64(&self) -> Option<f64> {
        match self {
            Item::F4(v) => single(v).map(f64::from),
            Item::F8(v) => single(v),
            _ => self
                .to_i64()
                .map(|x| x as f64)
                .or_else(|| self.to_u64().map(|x| x as f64)),
        }
    }
}

fn single<T: Copy>(values: &[T]) -> Option<T> {
    match values {
        [x] => Some(*x),
        _ => None,
    }
}

impl PartialEq for Item {
    fn eq(&self, other: &Item) -> bool {
        use Item::*;
        match (self, other) {
            (List(a), List(b)) => a == b,
            (Binary(a), Binary(b)) | (Ascii(a), Ascii(b)) | (Jis8(a), Jis8(b)) | (U1(a), U1(b)) => {
                a == b
            }
            (
                Localized {
                    encoding: ea,
                    text: ta,
                },
                Localized {
                    encoding: eb,
                    text: tb,
                },
            ) => ea == eb && ta == tb,
            (Boolean(a), Boolean(b)) => a == b,
            (I1(a), I1(b)) => a == b,
            (I2(a), I2(b)) => a == b,
            (I4(a), I4(b)) => a == b,
            (I8(a), I8(b)) => a == b,
            (U2(a), U2(b)) => a == b,
            (U4(a), U4(b)) => a == b,
            (U8(a), U8(b)) => a == b,
            (F4(a), F4(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
            }
            (F8(a), F8(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
            }
            _ => false,
        }
    }
}

impl Eq for Item {}

impl From<Vec<Item>> for Item {
    fn from(items: Vec<Item>) -> Item {
        Item::List(items)
    }
}

impl From<&str> for Item {
    fn from(text: &str) -> Item {
        Item::ascii(text)
    }
}

impl From<String> for Item {
    fn from(text: String) -> Item {
        Item::ascii(text)
    }
}

macro_rules! from_scalar {
    ($($ty:ty => $ctor:ident),* $(,)?) => {
        $(
            impl From<$ty> for Item {
                fn from(value: $ty) -> Item {
                    Item::$ctor(value)
                }
            }
        )*
    };
}

from_scalar! {
    bool => boolean,
    i8 => i1, i16 => i2, i32 => i4, i64 => i8,
    u8 => u1, u16 => u2, u32 => u4, u64 => u8,
    f32 => f4, f64 => f8,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floats_compare_by_bits() {
        assert_eq!(Item::f4(f32::NAN), Item::f4(f32::NAN));
        assert_ne!(Item::f4(0.0), Item::f4(-0.0));
        assert_ne!(Item::f8(0.0), Item::f8(-0.0));
        assert_ne!(Item::F8(vec![1.0]), Item::F8(vec![1.0, 1.0]));
    }

    #[test]
    fn same_values_different_format_are_not_equal() {
        assert_ne!(Item::binary(vec![1]), Item::U1(vec![1]));
        assert_ne!(Item::ascii("A"), Item::jis8("A"));
        assert_ne!(Item::u2(1), Item::u4(1));
        assert_ne!(Item::utf8("x"), Item::localized(encoding::ASCII, "x"));
    }

    #[test]
    fn integer_accessors() {
        assert_eq!(Item::u8(u64::MAX).to_u64(), Some(u64::MAX));
        assert_eq!(Item::u8(u64::MAX).to_i64(), None);
        assert_eq!(Item::i8(i64::MIN).to_i64(), Some(i64::MIN));
        assert_eq!(Item::i8(i64::MIN).to_u64(), None);
        assert_eq!(Item::i1(-1).to_i64(), Some(-1));
        assert_eq!(Item::u1(200).to_i64(), Some(200));
        assert_eq!(Item::ascii("1").to_u64(), None);
        assert_eq!(Item::U2(vec![]).to_u64(), None);
        assert_eq!(Item::f4(1.5).to_u64(), None);
    }

    #[test]
    fn float_accessor() {
        assert_eq!(Item::f4(1.5).to_f64(), Some(1.5));
        assert_eq!(Item::f8(-2.25).to_f64(), Some(-2.25));
        assert_eq!(Item::i2(-3).to_f64(), Some(-3.0));
        assert_eq!(Item::u8(u64::MAX).to_f64(), Some(u64::MAX as f64));
        assert_eq!(Item::boolean(true).to_f64(), None);
    }

    #[test]
    fn string_accessors() {
        assert_eq!(Item::ascii("ABC").as_str(), Some("ABC"));
        assert_eq!(Item::Ascii(vec![0xFF]).as_str(), None);
        assert_eq!(Item::Ascii(vec![0xFF]).as_bytes(), Some(&[0xFF][..]));
        assert_eq!(Item::utf8("héllo").as_str(), Some("héllo"));
        assert_eq!(Item::localized(encoding::SHIFT_JIS, "abc").as_str(), None);
        assert_eq!(Item::u4(1).as_bytes(), None);
    }

    #[test]
    fn lengths() {
        assert_eq!(Item::empty_list().len(), 0);
        assert!(Item::empty_list().is_empty());
        assert_eq!(Item::U4(vec![1, 2, 3]).len(), 3);
        assert_eq!(Item::utf8("ab").len(), 2);
        assert_eq!(Item::list([Item::u1(1), Item::empty_list()]).len(), 2);
    }

    #[test]
    fn list_accessors() {
        let mut item = Item::list([Item::u1(1)]);
        item.as_list_mut().unwrap().push(Item::u1(2));
        assert_eq!(item.get(1), Some(&Item::u1(2)));
        assert_eq!(item.clone().into_list().unwrap().len(), 2);
        assert_eq!(Item::u1(1).into_list(), Err(Item::u1(1)));
        assert_eq!(Item::u1(1).get(0), None);
        assert_eq!(Item::boolean(true).as_bool(), Some(true));
        assert_eq!(Item::Boolean(vec![true, false]).as_bool(), None);
    }

    #[test]
    fn from_conversions() {
        assert_eq!(Item::from(1i8).format(), Format::I1);
        assert_eq!(Item::from(1i16).format(), Format::I2);
        assert_eq!(Item::from(1i32).format(), Format::I4);
        assert_eq!(Item::from(1i64).format(), Format::I8);
        assert_eq!(Item::from(1u8).format(), Format::U1);
        assert_eq!(Item::from(1u16).format(), Format::U2);
        assert_eq!(Item::from(1u32).format(), Format::U4);
        assert_eq!(Item::from(1u64).format(), Format::U8);
        assert_eq!(Item::from(1f32).format(), Format::F4);
        assert_eq!(Item::from(1f64).format(), Format::F8);
        assert_eq!(Item::from(String::from("x")).format(), Format::Ascii);
    }
}
