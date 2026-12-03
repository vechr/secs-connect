//! What the line reports: state, incoming primaries, and the unusual.

use std::fmt;

use secs2::{DecodeError, Message};
use tokio::sync::mpsc;

use crate::header::Header;

/// The line state, plus `Closed` once the handle is shut down.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum State {
    /// The line is not open: connecting, reopening, or waiting for a terminal server.
    NotConnected,
    /// The line is open: messages may flow. SECS-I has no session to establish; whether
    /// the equipment is there shows only when it answers.
    Connected,
    /// [`Secs1::close`](crate::Secs1::close) ran, or an attached stream ended.
    Closed,
}

/// A message received from the other end, with the header of its first block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Incoming {
    /// The message.
    pub message: Message,
    /// The first block's header: device id and system bytes, needed to reply.
    pub header: Header,
}

/// Why the line closed.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum DisconnectReason {
    /// The TCP connect, or opening the serial port, failed.
    ConnectFailed(String),
    /// The other end closed the TCP connection, or the attached stream ended.
    PeerClosed,
    /// Reading or writing failed.
    Io(String),
    /// [`Secs1::close`](crate::Secs1::close) was called.
    Shutdown,
}

impl fmt::Display for DisconnectReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DisconnectReason::ConnectFailed(m) => write!(f, "cannot open the line: {m}"),
            DisconnectReason::PeerClosed => f.write_str("the other end closed the line"),
            DisconnectReason::Io(m) => write!(f, "I/O error: {m}"),
            DisconnectReason::Shutdown => f.write_str("closed locally"),
        }
    }
}

/// Why a correctly received block, or the message it began, was thrown away (E4 §7.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum DiscardReason {
    /// The device id is not the configured one, or the R-bit points the wrong way: a
    /// routing error (E4 §7.4.1).
    Routing,
    /// The block is neither the next block of an open message nor the first block of a
    /// message (E4 §7.4.4.2).
    Unexpected,
    /// The next block of a multi-block message did not arrive within T4 (E4 §7.4.3).
    InterBlockTimeout,
    /// The message grew beyond the configured maximum length.
    TooLong,
}

impl fmt::Display for DiscardReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            DiscardReason::Routing => "wrong device id or R-bit",
            DiscardReason::Unexpected => "not an expected block",
            DiscardReason::InterBlockTimeout => "T4 inter-block timeout",
            DiscardReason::TooLong => "message too long",
        })
    }
}

/// Something the line reports. Read them from [`Events`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Event {
    /// The line is open.
    Connected {
        /// The other end: a socket address or a port name.
        peer: String,
    },
    /// The line closed (state NOT CONNECTED, or CLOSED after `close`).
    Disconnected {
        /// Why.
        reason: DisconnectReason,
    },
    /// A primary message from the other end. When its W-bit is set, answer it with
    /// [`Secs1::reply`](crate::Secs1::reply).
    Primary(Incoming),
    /// A reply that matches no open transaction (it arrived after T3, or was never asked
    /// for).
    UnexpectedReply(Incoming),
    /// A message whose body is not valid SECS-II. A primary with the W-bit set still
    /// expects an answer; `SxF0` (abort) is the usual one.
    BadBody {
        /// The first block's header.
        header: Header,
        /// What was wrong with the body.
        error: DecodeError,
    },
    /// A block, or the message it belonged to, was thrown away.
    Discarded {
        /// The header of the block discarded, or of the first block of the message.
        header: Header,
        /// Why.
        reason: DiscardReason,
    },
}

/// The stream of [`Event`]s of one line.
///
/// Keep reading it: the events are queued without bound, and an incoming primary with
/// the W-bit set needs a reply within the other end's T3.
#[derive(Debug)]
pub struct Events {
    pub(crate) rx: mpsc::UnboundedReceiver<Event>,
}

impl Events {
    /// The next event, or `None` once the line is closed and every event was read.
    pub async fn recv(&mut self) -> Option<Event> {
        self.rx.recv().await
    }

    /// The next event if one is waiting.
    pub fn try_recv(&mut self) -> Option<Event> {
        self.rx.try_recv().ok()
    }
}
