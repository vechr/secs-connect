//! Error types.

use std::error::Error as StdError;
use std::fmt;

use crate::Format;

/// An item could not be encoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EncodeError {
    /// The item's length does not fit in three length bytes (more than 16,777,215 bytes, or
    /// elements for a list).
    TooLong {
        /// The item's format.
        format: Format,
        /// The length it would need: bytes, or elements for a list.
        length: usize,
    },
}

impl fmt::Display for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EncodeError::TooLong { format, length } => write!(
                f,
                "{format} item length {length} exceeds the SECS-II maximum of {}",
                crate::MAX_ITEM_LENGTH
            ),
        }
    }
}

impl StdError for EncodeError {}

/// Bytes could not be decoded into an item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodeError {
    /// Byte offset in the input where the problem was found (the start of the offending item
    /// header for structural errors).
    pub offset: usize,
    /// What was wrong.
    pub kind: DecodeErrorKind,
}

/// What was wrong with the bytes, see [`DecodeError`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum DecodeErrorKind {
    /// The input ended inside an item.
    UnexpectedEof {
        /// How many more bytes the item needed, at least.
        needed: usize,
    },
    /// The input was empty where an item was required.
    Empty,
    /// The format byte's two low bits were zero, which E5 §6.2.1 makes illegal.
    ZeroLengthBytes,
    /// The format byte's upper six bits are not a format E5 defines.
    UnknownFormat {
        /// The six-bit format code (shown in octal in messages).
        code: u8,
    },
    /// The length is not a multiple of the format's element size.
    MisalignedLength {
        /// The item's format.
        format: Format,
        /// The length in bytes.
        length: usize,
    },
    /// A localized string shorter than its 2-byte encoding header.
    LocalizedTooShort {
        /// The length in bytes.
        length: usize,
    },
    /// Lists were nested deeper than [`DecodeLimits::max_depth`](crate::DecodeLimits).
    TooDeep {
        /// The limit.
        max_depth: usize,
    },
    /// More items than [`DecodeLimits::max_items`](crate::DecodeLimits).
    TooManyItems {
        /// The limit.
        max_items: usize,
    },
    /// Bytes were left after the item; a message body is exactly one item.
    TrailingBytes {
        /// How many.
        count: usize,
    },
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "at byte {}: ", self.offset)?;
        match &self.kind {
            DecodeErrorKind::UnexpectedEof { needed } => {
                write!(f, "input ends {needed} byte(s) short of a complete item")
            }
            DecodeErrorKind::Empty => f.write_str("no item: the input is empty"),
            DecodeErrorKind::ZeroLengthBytes => {
                f.write_str("format byte declares zero length bytes (illegal, SEMI E5 6.2.1)")
            }
            DecodeErrorKind::UnknownFormat { code } => {
                write!(f, "unknown format code {code:o} (octal)")
            }
            DecodeErrorKind::MisalignedLength { format, length } => write!(
                f,
                "{format} item length {length} is not a multiple of {}",
                format.element_size()
            ),
            DecodeErrorKind::LocalizedTooShort { length } => write!(
                f,
                "localized string length {length} is shorter than its 2-byte encoding header"
            ),
            DecodeErrorKind::TooDeep { max_depth } => {
                write!(f, "lists nested deeper than the limit of {max_depth}")
            }
            DecodeErrorKind::TooManyItems { max_items } => {
                write!(f, "more than the limit of {max_items} items")
            }
            DecodeErrorKind::TrailingBytes { count } => {
                write!(f, "{count} byte(s) left after the item")
            }
        }
    }
}

impl StdError for DecodeError {}

/// SML text could not be parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmlError {
    /// 1-based line of the problem.
    pub line: usize,
    /// 1-based column (in characters) of the problem.
    pub column: usize,
    /// What was wrong.
    pub message: String,
}

impl fmt::Display for SmlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SML {}:{}: {}", self.line, self.column, self.message)
    }
}

impl StdError for SmlError {}

/// A stream number above 127: the stream shares its byte with the W-bit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamOutOfRange(pub u8);

impl fmt::Display for StreamOutOfRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "stream {} is out of range (0-127)", self.0)
    }
}

impl StdError for StreamOutOfRange {}

/// Any error this crate returns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// See [`EncodeError`].
    Encode(EncodeError),
    /// See [`DecodeError`].
    Decode(DecodeError),
    /// See [`SmlError`].
    Sml(SmlError),
    /// See [`StreamOutOfRange`].
    StreamOutOfRange(StreamOutOfRange),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Encode(e) => e.fmt(f),
            Error::Decode(e) => e.fmt(f),
            Error::Sml(e) => e.fmt(f),
            Error::StreamOutOfRange(e) => e.fmt(f),
        }
    }
}

impl StdError for Error {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        Some(match self {
            Error::Encode(e) => e,
            Error::Decode(e) => e,
            Error::Sml(e) => e,
            Error::StreamOutOfRange(e) => e,
        })
    }
}

impl From<EncodeError> for Error {
    fn from(e: EncodeError) -> Error {
        Error::Encode(e)
    }
}

impl From<DecodeError> for Error {
    fn from(e: DecodeError) -> Error {
        Error::Decode(e)
    }
}

impl From<SmlError> for Error {
    fn from(e: SmlError) -> Error {
        Error::Sml(e)
    }
}

impl From<StreamOutOfRange> for Error {
    fn from(e: StreamOutOfRange) -> Error {
        Error::StreamOutOfRange(e)
    }
}
