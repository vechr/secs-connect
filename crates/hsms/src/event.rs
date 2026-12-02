//! What the connection reports: state, incoming primaries, and the unusual.

use std::fmt;
use std::net::SocketAddr;

use secs2::{DecodeError, Message};
use tokio::sync::mpsc;

use crate::header::Header;

/// The HSMS-SS connection state (E37.1 §5.1), plus `Closed` once the handle is shut down.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum State {
    /// No TCP/IP connection.
    NotConnected,
    /// Connected, Select procedure not yet completed.
    NotSelected,
    /// Selected: data messages may flow.
    Selected,
    /// [`Hsms::close`](crate::Hsms::close) ran; the connection will not come back.
    Closed,
}

/// A data message received from the peer, with the header it came in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Incoming {
    /// The message.
    pub message: Message,
    /// The header: session (device) id and system bytes, needed to reply.
    pub header: Header,
}

/// Why a connection ended.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum DisconnectReason {
    /// Active mode: the TCP connect failed or took longer than T5.
    ConnectFailed(String),
    /// The Select procedure failed: T6/T7, a non-zero SelectStatus, or a message other than
    /// the expected one.
    SelectFailed(String),
    /// The peer sent Separate.req.
    Separated,
    /// The peer closed the TCP connection.
    PeerClosed,
    /// A message violated HSMS framing: T8, a length below 10 or above the maximum.
    Protocol(String),
    /// No Linktest.rsp within T6.
    LinktestTimeout,
    /// The socket failed.
    Io(String),
    /// [`Hsms::close`](crate::Hsms::close) was called.
    Shutdown,
}

impl fmt::Display for DisconnectReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DisconnectReason::ConnectFailed(m) => write!(f, "connect failed: {m}"),
            DisconnectReason::SelectFailed(m) => write!(f, "select failed: {m}"),
            DisconnectReason::Separated => f.write_str("peer sent Separate.req"),
            DisconnectReason::PeerClosed => f.write_str("peer closed the connection"),
            DisconnectReason::Protocol(m) => write!(f, "protocol error: {m}"),
            DisconnectReason::LinktestTimeout => f.write_str("T6 linktest timeout"),
            DisconnectReason::Io(m) => write!(f, "TCP/IP error: {m}"),
            DisconnectReason::Shutdown => f.write_str("closed locally"),
        }
    }
}

/// Something the connection reports. Read them from [`Events`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Event {
    /// The TCP connection is up (state NOT SELECTED).
    Connected {
        /// The peer's address.
        peer: SocketAddr,
    },
    /// The Select procedure succeeded (state SELECTED).
    Selected,
    /// The connection ended (state NOT CONNECTED, or CLOSED after `close`).
    Disconnected {
        /// Why.
        reason: DisconnectReason,
    },
    /// A primary message from the peer. When its W-bit is set, answer it with
    /// [`Hsms::reply`](crate::Hsms::reply).
    Primary(Incoming),
    /// A reply that matches no open transaction (it arrived after T3, or was never asked
    /// for). E37 leaves its handling to the application.
    UnexpectedReply(Incoming),
    /// A data message whose body is not valid SECS-II. A primary with the W-bit set still
    /// expects an answer; `SxF0` (abort) is the usual one.
    BadBody {
        /// The message's header.
        header: Header,
        /// What was wrong with the body.
        error: DecodeError,
    },
    /// A Reject.req that refers to no open transaction of ours.
    RejectReceived {
        /// Its header: byte 2 is the rejected SType/PType, byte 3 the reason.
        header: Header,
    },
}

/// The stream of [`Event`]s of one connection.
///
/// Keep reading it: the events are queued without bound, and an incoming primary with
/// the W-bit set needs a reply within the peer's T3.
#[derive(Debug)]
pub struct Events {
    pub(crate) rx: mpsc::UnboundedReceiver<Event>,
}

impl Events {
    /// The next event, or `None` once the connection is closed and every event was read.
    pub async fn recv(&mut self) -> Option<Event> {
        self.rx.recv().await
    }

    /// The next event if one is waiting.
    pub fn try_recv(&mut self) -> Option<Event> {
        self.rx.try_recv().ok()
    }
}
