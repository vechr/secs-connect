//! Errors.

use std::fmt;

use crate::id::{Id, IdFormat};

/// Why a GEM call failed.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// The HSMS transport failed: not selected, T3, connection lost, rejected, refused with
    /// S9, …
    Hsms(hsms::Error),
    /// The SECS-I transport failed: not connected, send failed, T3, T4, line lost, refused
    /// with S9, …
    Secs1(secs1::Error),
    /// `reply` or `abort` got a message that came over another transport than this host's.
    OtherTransport,
    /// The equipment answered with an abort, `SxF0`: it will not handle the message (often
    /// because it is offline or the message is not supported in its current state).
    Aborted {
        /// The stream of the aborted message.
        stream: u8,
    },
    /// The equipment answered with a different message than the reply expected.
    UnexpectedReply {
        /// The expected reply, `SxFy`.
        expected: String,
        /// What arrived.
        got: String,
    },
    /// The reply's body does not have the structure E5 defines for it.
    Format {
        /// The message, `SxFy`.
        message: String,
        /// What was wrong.
        detail: String,
    },
    /// An ID does not fit the format configured for its kind.
    IdFormat {
        /// The ID.
        id: Id,
        /// The configured format.
        format: IdFormat,
    },
    /// A call needs a setting that is not configured.
    NotConfigured(&'static str),
    /// The equipment did not grant the multi-block message (S2F40 GRANT not 0), so it was
    /// not sent.
    NotGranted(crate::Ack),
    /// A message body could not be encoded.
    Encode(secs2::EncodeError),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Hsms(e) => e.fmt(f),
            Error::Secs1(e) => e.fmt(f),
            Error::OtherTransport => {
                f.write_str("the message came over another transport than this host's")
            }
            Error::Aborted { stream } => {
                write!(f, "the equipment aborted the transaction (S{stream}F0)")
            }
            Error::UnexpectedReply { expected, got } => {
                write!(f, "expected {expected}, the equipment answered {got}")
            }
            Error::Format { message, detail } => write!(f, "malformed {message}: {detail}"),
            Error::IdFormat { id, format } => write!(f, "ID {id} does not fit format {format}"),
            Error::NotConfigured(what) => write!(f, "not configured: {what}"),
            Error::NotGranted(grant) => write!(f, "multi-block message not granted: {grant}"),
            Error::Encode(e) => write!(f, "cannot encode the message: {e}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Hsms(e) => Some(e),
            Error::Secs1(e) => Some(e),
            Error::Encode(e) => Some(e),
            _ => None,
        }
    }
}

impl From<hsms::Error> for Error {
    fn from(e: hsms::Error) -> Error {
        Error::Hsms(e)
    }
}

impl From<secs1::Error> for Error {
    fn from(e: secs1::Error) -> Error {
        Error::Secs1(e)
    }
}

impl From<secs2::EncodeError> for Error {
    fn from(e: secs2::EncodeError) -> Error {
        Error::Encode(e)
    }
}
