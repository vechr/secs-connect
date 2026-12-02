//! Errors returned to callers.

use std::fmt;

use crate::header::RejectReason;

/// Why a call failed.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// The configuration is not usable; the text names the setting.
    InvalidConfig(String),
    /// Listening on the passive-mode address failed.
    Bind(std::io::Error),
    /// The connection is not in the SELECTED state, so nothing can be sent.
    NotSelected,
    /// No reply arrived within T3.
    ReplyTimeout {
        /// The primary's stream.
        stream: u8,
        /// The primary's function.
        function: u8,
    },
    /// No Linktest.rsp arrived within T6. The connection is closed as E37.1 requires.
    LinktestTimeout,
    /// The connection ended while the call was waiting.
    ConnectionLost,
    /// The peer answered with Reject.req.
    Rejected(RejectReason),
    /// The handle was closed.
    Closed,
    /// `reply` was called for a message that expects none (W-bit clear, or not a primary).
    NoReplyExpected,
    /// The message body could not be encoded.
    Encode(secs2::EncodeError),
    /// The reply body could not be decoded.
    Decode(secs2::DecodeError),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::InvalidConfig(m) => write!(f, "invalid HSMS configuration: {m}"),
            Error::Bind(e) => write!(f, "cannot listen: {e}"),
            Error::NotSelected => f.write_str("not selected: no HSMS session is established"),
            Error::ReplyTimeout { stream, function } => {
                write!(
                    f,
                    "T3 reply timeout waiting for the reply to S{stream}F{function}"
                )
            }
            Error::LinktestTimeout => f.write_str("T6 timeout waiting for Linktest.rsp"),
            Error::ConnectionLost => f.write_str("the connection ended before the reply"),
            Error::Rejected(reason) => write!(f, "the peer rejected the message: reason {reason}"),
            Error::Closed => f.write_str("the HSMS handle is closed"),
            Error::NoReplyExpected => f.write_str("the message is not a primary expecting a reply"),
            Error::Encode(e) => write!(f, "cannot encode the body: {e}"),
            Error::Decode(e) => write!(f, "cannot decode the reply body: {e}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Bind(e) => Some(e),
            Error::Encode(e) => Some(e),
            Error::Decode(e) => Some(e),
            _ => None,
        }
    }
}

impl From<secs2::EncodeError> for Error {
    fn from(e: secs2::EncodeError) -> Error {
        Error::Encode(e)
    }
}
