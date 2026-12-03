//! Errors of the simulated equipment.

use std::fmt;

use hsms::RejectReason;

/// Why something the equipment was asked to do failed.
#[derive(Debug)]
pub enum Error {
    /// The builder's settings cannot work (an ID format that cannot carry IDs, …).
    InvalidConfig(String),
    /// The listening address could not be bound.
    Bind(std::io::Error),
    /// No host is connected and selected.
    NotSelected,
    /// Communication was not established in time.
    NotCommunicating,
    /// The host did not reply within T3.
    ReplyTimeout,
    /// The connection ended before the host replied.
    ConnectionLost,
    /// The host answered with an HSMS Reject.req.
    Rejected(RejectReason),
    /// The host aborted the transaction (`SxF0`).
    Aborted,
    /// The host's reply body is not valid SECS-II.
    Decode(secs2::Error),
    /// The host's reply is not the one the message calls for.
    UnexpectedReply(secs2::Message),
    /// The message cannot be encoded.
    Encode(secs2::Error),
    /// No variable, event or alarm has this ID.
    UnknownId(String),
    /// The equipment was closed.
    Closed,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::InvalidConfig(why) => write!(f, "invalid equipment configuration: {why}"),
            Error::Bind(e) => write!(f, "cannot listen: {e}"),
            Error::NotSelected => f.write_str("no host is connected and selected"),
            Error::NotCommunicating => f.write_str("communication is not established"),
            Error::ReplyTimeout => f.write_str("the host did not reply within T3"),
            Error::ConnectionLost => f.write_str("the connection ended before the reply"),
            Error::Rejected(reason) => write!(f, "the host rejected the message, reason {reason}"),
            Error::Aborted => f.write_str("the host aborted the transaction"),
            Error::Decode(e) => write!(f, "the host's reply cannot be decoded: {e}"),
            Error::UnexpectedReply(m) => write!(f, "unexpected reply from the host: {m}"),
            Error::Encode(e) => write!(f, "the message cannot be encoded: {e}"),
            Error::UnknownId(what) => write!(f, "unknown {what}"),
            Error::Closed => f.write_str("the equipment is closed"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Bind(e) => Some(e),
            Error::Decode(e) | Error::Encode(e) => Some(e),
            _ => None,
        }
    }
}
