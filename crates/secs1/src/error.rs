//! Errors returned to callers.

use std::fmt;

use crate::event::DiscardReason;

/// Why a call failed.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// The configuration is not usable; the text names the setting.
    InvalidConfig(String),
    /// Listening on the TCP server address failed.
    Bind(std::io::Error),
    /// The line is not open, so nothing can be sent.
    NotConnected,
    /// A block was not accepted after the retry limit: a failed send (E4 §5.8.2).
    SendFailed {
        /// The message's stream.
        stream: u8,
        /// The message's function.
        function: u8,
    },
    /// The first block of the reply did not arrive within T3.
    ReplyTimeout {
        /// The primary's stream.
        stream: u8,
        /// The primary's function.
        function: u8,
    },
    /// The reply started but was discarded before its last block: T4, or too long.
    ReplyDiscarded(DiscardReason),
    /// The line closed while the call was waiting.
    ConnectionLost,
    /// The equipment refused the message with a stream 9 error message (SEMI E5 §10.9),
    /// whose MHEAD named this transaction, instead of replying.
    Refused(S9Error),
    /// The handle was closed.
    Closed,
    /// `reply` was called for a message that expects none (W-bit clear, or not a primary).
    NoReplyExpected,
    /// The body is longer than a SECS-I message can be (244 × 32,767 bytes).
    MessageTooLong(usize),
    /// The message body could not be encoded.
    Encode(secs2::EncodeError),
    /// The reply body could not be decoded.
    Decode(secs2::DecodeError),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::InvalidConfig(m) => write!(f, "invalid SECS-I configuration: {m}"),
            Error::Bind(e) => write!(f, "cannot listen: {e}"),
            Error::NotConnected => f.write_str("not connected: the SECS-I line is not open"),
            Error::SendFailed { stream, function } => write!(
                f,
                "send failed: a block of S{stream}F{function} was not accepted within the retry limit"
            ),
            Error::ReplyTimeout { stream, function } => {
                write!(
                    f,
                    "T3 reply timeout waiting for the reply to S{stream}F{function}"
                )
            }
            Error::ReplyDiscarded(reason) => write!(f, "the reply was discarded: {reason}"),
            Error::ConnectionLost => f.write_str("the line closed before the reply"),
            Error::Refused(s9) => write!(f, "the equipment refused the message: {s9}"),
            Error::Closed => f.write_str("the SECS-I handle is closed"),
            Error::NoReplyExpected => f.write_str("the message is not a primary expecting a reply"),
            Error::MessageTooLong(n) => write!(
                f,
                "a {n}-byte body is longer than a SECS-I message can be (244 x 32767)"
            ),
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
