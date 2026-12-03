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
    /// The equipment refused the message with a stream 9 error message (SEMI E5 §10.9),
    /// whose MHEAD named this transaction, instead of replying.
    Refused(S9Error),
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
            Error::Refused(s9) => write!(f, "the equipment refused the message: {s9}"),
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

/// The stream 9 error messages that carry the header (MHEAD) of the message they refuse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum S9Error {
    /// S9F1: unrecognized device id.
    UnrecognizedDeviceId,
    /// S9F3: unrecognized stream.
    UnrecognizedStream,
    /// S9F5: unrecognized function.
    UnrecognizedFunction,
    /// S9F7: illegal data (the body is not what the message requires).
    IllegalData,
    /// S9F11: data too long.
    DataTooLong,
}

impl S9Error {
    /// The S9 function for a refusal that carries an MHEAD, or `None`.
    pub fn from_function(function: u8) -> Option<S9Error> {
        Some(match function {
            1 => S9Error::UnrecognizedDeviceId,
            3 => S9Error::UnrecognizedStream,
            5 => S9Error::UnrecognizedFunction,
            7 => S9Error::IllegalData,
            11 => S9Error::DataTooLong,
            _ => return None,
        })
    }

    /// The S9 function number.
    pub fn function(self) -> u8 {
        match self {
            S9Error::UnrecognizedDeviceId => 1,
            S9Error::UnrecognizedStream => 3,
            S9Error::UnrecognizedFunction => 5,
            S9Error::IllegalData => 7,
            S9Error::DataTooLong => 11,
        }
    }
}

impl fmt::Display for S9Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let what = match self {
            S9Error::UnrecognizedDeviceId => "unrecognized device id",
            S9Error::UnrecognizedStream => "unrecognized stream",
            S9Error::UnrecognizedFunction => "unrecognized function",
            S9Error::IllegalData => "illegal data",
            S9Error::DataTooLong => "data too long",
        };
        write!(f, "S9F{} {what}", self.function())
    }
}

impl From<secs2::EncodeError> for Error {
    fn from(e: secs2::EncodeError) -> Error {
        Error::Encode(e)
    }
}
