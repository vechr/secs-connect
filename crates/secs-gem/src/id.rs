//! Identifiers (DATAID, CEID, RPTID, VID, ECID, ALID) and the format each is sent in.

use std::fmt;

use secs2::Item;

use crate::Error;

/// An identifier: a number or a text, whatever format it travels in.
///
/// Equipment differ in how they send IDs: one tool's CEIDs are `U4`, another's `U2`, a third
/// uses `A`. An `Id` forgets the width, so `U2 7` and `U4 7` are the same `Id::Num(7)` and
/// a report registry keyed by `Id` works whatever the equipment sends. The format an ID is
/// **sent** in is set per kind in [`IdFormats`].
///
/// ```
/// use secs_gem::Id;
/// use secs2::Item;
///
/// assert_eq!(Id::from_item(&Item::u2(7)), Some(Id::Num(7)));
/// assert_eq!(Id::from_item(&Item::u4(7)), Some(Id::from(7u32)));
/// assert_eq!(Id::from_item(&Item::ascii("LOT_START")), Some(Id::from("LOT_START")));
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Id {
    /// A numeric ID, signed or unsigned.
    Num(i128),
    /// A text ID.
    Text(String),
}

impl Id {
    /// The ID an item carries: any single integer (any width), or a text (`A`, `J`, UTF-8
    /// `C2`). `None` for anything else.
    pub fn from_item(item: &Item) -> Option<Id> {
        if !matches!(
            item,
            Item::Binary(_) | Item::Boolean(_) | Item::F4(_) | Item::F8(_)
        ) {
            if let Some(n) = item.to_i64() {
                return Some(Id::Num(i128::from(n)));
            }
            if let Some(n) = item.to_u64() {
                return Some(Id::Num(i128::from(n)));
            }
        }
        item.as_str().map(|s| Id::Text(s.to_string()))
    }

    /// The ID as an item of `format`.
    ///
    /// # Errors
    ///
    /// [`Error::IdFormat`] when a number does not fit the format, or a text is sent in an
    /// integer format (or a number in `A`, which is allowed: it is written in decimal).
    pub fn to_item(&self, format: IdFormat) -> Result<Item, Error> {
        let misfit = || Error::IdFormat {
            id: self.clone(),
            format,
        };
        let n = match self {
            Id::Text(text) if format == IdFormat::A => return Ok(Item::ascii(text.as_str())),
            Id::Text(_) => return Err(misfit()),
            Id::Num(n) if format == IdFormat::A => return Ok(Item::ascii(n.to_string())),
            Id::Num(n) => *n,
        };
        macro_rules! fit {
            ($ctor:ident, $ty:ty) => {
                <$ty>::try_from(n).map(Item::$ctor).map_err(|_| misfit())
            };
        }
        match format {
            IdFormat::U1 => fit!(u1, u8),
            IdFormat::U2 => fit!(u2, u16),
            IdFormat::U4 => fit!(u4, u32),
            IdFormat::U8 => fit!(u8, u64),
            IdFormat::I1 => fit!(i1, i8),
            IdFormat::I2 => fit!(i2, i16),
            IdFormat::I4 => fit!(i4, i32),
            IdFormat::I8 => fit!(i8, i64),
            IdFormat::A => unreachable!("handled above"),
        }
    }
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

/// The SECS-II format an ID kind is sent in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IdFormat {
    /// `U1`.
    U1,
    /// `U2`.
    U2,
    /// `U4` — the most common.
    U4,
    /// `U8`.
    U8,
    /// `I1`.
    I1,
    /// `I2`.
    I2,
    /// `I4`.
    I4,
    /// `I8`.
    I8,
    /// `A`: text IDs.
    A,
}

impl fmt::Display for IdFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self, f)
    }
}

/// The format of each ID kind, as the equipment's GEM manual specifies. All `U4` by default.
///
/// Getting one of these wrong is the most common reason a define-report or link request is
/// refused (DRACK/LRACK 2, "invalid format"): read them from the equipment's documentation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IdFormats {
    /// DATAID.
    pub dataid: IdFormat,
    /// CEID (collection event).
    pub ceid: IdFormat,
    /// RPTID (report).
    pub rptid: IdFormat,
    /// VID, SVID, DVID (variables).
    pub vid: IdFormat,
    /// ECID (equipment constant).
    pub ecid: IdFormat,
    /// ALID (alarm).
    pub alid: IdFormat,
    /// TRID (trace request).
    pub trid: IdFormat,
}

impl IdFormats {
    /// Every kind in one format.
    pub const fn all(format: IdFormat) -> IdFormats {
        IdFormats {
            dataid: format,
            ceid: format,
            rptid: format,
            vid: format,
            ecid: format,
            alid: format,
            trid: format,
        }
    }
}

impl Default for IdFormats {
    fn default() -> IdFormats {
        IdFormats::all(IdFormat::U4)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widths_are_forgotten() {
        for item in [
            Item::u1(7),
            Item::u2(7),
            Item::u4(7),
            Item::u8(7),
            Item::i1(7),
            Item::i2(7),
            Item::i4(7),
            Item::i8(7),
        ] {
            assert_eq!(Id::from_item(&item), Some(Id::Num(7)), "{item}");
        }
        assert_eq!(Id::from_item(&Item::i4(-3)), Some(Id::Num(-3)));
        assert_eq!(
            Id::from_item(&Item::u8(u64::MAX)),
            Some(Id::Num(u64::MAX as i128))
        );
        assert_eq!(Id::from_item(&Item::ascii("X")), Some(Id::Text("X".into())));
        assert_eq!(Id::from_item(&Item::binary_byte(1)), None);
        assert_eq!(Id::from_item(&Item::f4(1.0)), None);
        assert_eq!(Id::from_item(&Item::U4(vec![1, 2])), None);
        assert_eq!(Id::from_item(&Item::empty_list()), None);
    }

    #[test]
    fn to_item_in_every_format() {
        let id = Id::from(200u32);
        assert_eq!(id.to_item(IdFormat::U1).unwrap(), Item::u1(200));
        assert_eq!(id.to_item(IdFormat::U2).unwrap(), Item::u2(200));
        assert_eq!(id.to_item(IdFormat::U4).unwrap(), Item::u4(200));
        assert_eq!(id.to_item(IdFormat::U8).unwrap(), Item::u8(200));
        assert_eq!(id.to_item(IdFormat::I2).unwrap(), Item::i2(200));
        assert_eq!(id.to_item(IdFormat::I4).unwrap(), Item::i4(200));
        assert_eq!(id.to_item(IdFormat::I8).unwrap(), Item::i8(200));
        assert_eq!(id.to_item(IdFormat::A).unwrap(), Item::ascii("200"));
        assert!(matches!(
            id.to_item(IdFormat::I1),
            Err(Error::IdFormat { .. })
        ));
        assert!(Id::from(-1i32).to_item(IdFormat::U4).is_err());
        assert!(Id::from(70000u32).to_item(IdFormat::U2).is_err());
        assert_eq!(
            Id::from("A1").to_item(IdFormat::A).unwrap(),
            Item::ascii("A1")
        );
        assert!(Id::from("A1").to_item(IdFormat::U4).is_err());
    }

    #[test]
    fn round_trip_through_items() {
        for format in [
            IdFormat::U1,
            IdFormat::U2,
            IdFormat::U4,
            IdFormat::U8,
            IdFormat::I1,
            IdFormat::I2,
            IdFormat::I4,
            IdFormat::I8,
        ] {
            let id = Id::from(100u8);
            assert_eq!(Id::from_item(&id.to_item(format).unwrap()), Some(id));
        }
    }

    #[test]
    fn display() {
        assert_eq!(Id::from(5u8).to_string(), "5");
        assert_eq!(Id::from("A").to_string(), "\"A\"");
    }
}
