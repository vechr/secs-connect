//! Identifiers of the simulated equipment (SVID, DVID, ECID, CEID, RPTID, ALID, DATAID).

use std::fmt;

use secs2::{Format, Item};

/// An identifier: a number or a text.
///
/// IDs from the host are compared by value whatever their width, so a report the host
/// defines with `U2 100` is the report the equipment later sends as `U4 100`, as on a real
/// tool. The equipment sends its own IDs in one format, set with
/// [`EquipmentBuilder::id_format`](crate::EquipmentBuilder::id_format).
///
/// ```
/// use secs2::Item;
/// use secs_testkit::Id;
///
/// assert_eq!(Id::from_item(&Item::u2(7)), Some(Id::from(7u32)));
/// assert_eq!(Id::from_item(&Item::ascii("LOT_START")), Some(Id::from("LOT_START")));
/// assert_eq!(Id::from_item(&Item::f4(7.0)), None);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Id {
    /// A numeric ID.
    Num(i128),
    /// A text ID.
    Text(String),
}

impl Id {
    /// The ID an item carries: a single integer of any width, or a text. `B` and `BOOLEAN`
    /// are not IDs.
    pub fn from_item(item: &Item) -> Option<Id> {
        if matches!(
            item,
            Item::Binary(_) | Item::Boolean(_) | Item::F4(_) | Item::F8(_) | Item::List(_)
        ) {
            return None;
        }
        if let Some(n) = item.to_i64() {
            return Some(Id::Num(i128::from(n)));
        }
        if let Some(n) = item.to_u64() {
            return Some(Id::Num(i128::from(n)));
        }
        item.as_str().map(|s| Id::Text(s.to_string()))
    }

    /// The ID as an item of `format` (an integer format or `A`). A text ID is always `A`; a
    /// number that does not fit `format` is sent as `U8`/`I8` rather than truncated.
    pub fn to_item(&self, format: Format) -> Item {
        let n = match self {
            Id::Text(text) => return Item::ascii(text.as_str()),
            Id::Num(n) => *n,
        };
        macro_rules! fit {
            ($ctor:ident, $ty:ty) => {
                if let Ok(v) = <$ty>::try_from(n) {
                    return Item::$ctor(v);
                }
            };
        }
        match format {
            Format::Ascii => return Item::ascii(n.to_string()),
            Format::U1 => fit!(u1, u8),
            Format::U2 => fit!(u2, u16),
            Format::U4 => fit!(u4, u32),
            Format::I1 => fit!(i1, i8),
            Format::I2 => fit!(i2, i16),
            Format::I4 => fit!(i4, i32),
            Format::I8 => fit!(i8, i64),
            _ => {}
        }
        match u64::try_from(n) {
            Ok(v) => Item::u8(v),
            Err(_) => Item::i8(i64::try_from(n).unwrap_or(i64::MIN)),
        }
    }
}

/// Whether `format` can carry the equipment's IDs.
pub(crate) fn is_id_format(format: Format) -> bool {
    matches!(
        format,
        Format::U1
            | Format::U2
            | Format::U4
            | Format::U8
            | Format::I1
            | Format::I2
            | Format::I4
            | Format::I8
            | Format::Ascii
    )
}

impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Id::Num(n) => write!(f, "{n}"),
            Id::Text(t) => write!(f, "{t:?}"),
        }
    }
}

macro_rules! from_int {
    ($($ty:ty),*) => {
        $(impl From<$ty> for Id {
            fn from(n: $ty) -> Id {
                Id::Num(i128::from(n))
            }
        })*
    };
}

from_int!(u8, u16, u32, u64, i8, i16, i32, i64);

impl From<&str> for Id {
    fn from(text: &str) -> Id {
        Id::Text(text.to_string())
    }
}

impl From<String> for Id {
    fn from(text: String) -> Id {
        Id::Text(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_forget_their_width() {
        for item in [
            Item::u1(7),
            Item::u2(7),
            Item::u4(7),
            Item::u8(7),
            Item::i1(7),
            Item::i8(7),
        ] {
            assert_eq!(Id::from_item(&item), Some(Id::Num(7)), "{item}");
        }
        assert_eq!(
            Id::from_item(&Item::u8(u64::MAX)),
            Some(Id::Num(u64::MAX.into()))
        );
        assert_eq!(Id::from_item(&Item::i4(-3)), Some(Id::Num(-3)));
        assert_eq!(Id::from_item(&Item::binary_byte(7)), None);
        assert_eq!(Id::from_item(&Item::U4(vec![1, 2])), None);
        assert_eq!(Id::from_item(&Item::empty_list()), None);
    }

    #[test]
    fn ids_are_sent_in_the_configured_format() {
        let id = Id::from(300u32);
        assert_eq!(id.to_item(Format::U4), Item::u4(300));
        assert_eq!(id.to_item(Format::U2), Item::u2(300));
        assert_eq!(id.to_item(Format::I4), Item::i4(300));
        assert_eq!(id.to_item(Format::Ascii), Item::ascii("300"));
        // Too wide for U1: widened, never truncated.
        assert_eq!(id.to_item(Format::U1), Item::u8(300));
        assert_eq!(Id::from(-1i32).to_item(Format::U4), Item::i8(-1));
        assert_eq!(Id::from("A").to_item(Format::U4), Item::ascii("A"));
    }
}
