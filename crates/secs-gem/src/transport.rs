//! The transports a [`GemHost`](crate::GemHost) runs on: HSMS-SS (`hsms`) or SECS-I
//! (`secs1`). GEM is the same on both; only who is "ready" and how a reply finds its way back
//! differ, and that stays in here.

use std::fmt;

use secs2::{Item, Message};

use crate::Error;

/// Where a GEM host's messages go: an HSMS-SS connection or a SECS-I line.
///
/// [`GemHost::start`](crate::GemHost::start) takes either configuration directly:
///
/// ```no_run
/// use secs_gem::{GemConfig, GemHost};
///
/// # async fn run() -> Result<(), secs_gem::Error> {
/// // HSMS-SS
/// let hsms = hsms::Config::active("192.168.0.10:5000".parse().unwrap(), 0);
/// let (host, events) = GemHost::start(hsms, GemConfig::default()).await?;
///
/// // SECS-I, through a terminal server
/// let link = secs1::Link::TcpClient { remote: "192.168.0.20:4001".parse().unwrap() };
/// let (old_tool, old_events) = GemHost::start(secs1::Config::host(link, 0), GemConfig::default()).await?;
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Transport {
    /// HSMS-SS over TCP/IP.
    Hsms(hsms::Config),
    /// SECS-I over RS-232 or a terminal server.
    Secs1(secs1::Config),
}

impl From<hsms::Config> for Transport {
    fn from(config: hsms::Config) -> Transport {
        Transport::Hsms(config)
    }
}

impl From<secs1::Config> for Transport {
    fn from(config: secs1::Config) -> Transport {
        Transport::Secs1(config)
    }
}

/// The header a primary came with, which its reply needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Origin {
    /// Over HSMS-SS.
    Hsms(hsms::Header),
    /// Over SECS-I: the header of the message's first block.
    Secs1(secs1::Header),
}

impl Origin {
    /// The system bytes.
    pub fn system_bytes(&self) -> u32 {
        match self {
            Origin::Hsms(h) => h.system_bytes,
            Origin::Secs1(h) => h.system_bytes,
        }
    }
}

/// A primary from the equipment, with what is needed to answer it through
/// [`GemHost::reply`](crate::GemHost::reply) or [`GemHost::abort`](crate::GemHost::abort).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Incoming {
    /// The message.
    pub message: Message,
    /// The transport header it came with.
    pub origin: Origin,
}

impl From<hsms::Incoming> for Incoming {
    fn from(i: hsms::Incoming) -> Incoming {
        Incoming {
            message: i.message,
            origin: Origin::Hsms(i.header),
        }
    }
}

impl From<secs1::Incoming> for Incoming {
    fn from(i: secs1::Incoming) -> Incoming {
        Incoming {
            message: i.message,
            origin: Origin::Secs1(i.header),
        }
    }
}

impl Incoming {
    /// The message without its body: all a transport's `reply` reads besides the header.
    fn bare(&self) -> Message {
        let m = &self.message;
        Message::new(m.stream(), m.function(), m.w_bit(), None).expect("a received stream")
    }
}

/// What the transport reports, passed on as [`GemEvent::Transport`](crate::GemEvent).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum TransportEvent {
    /// From the HSMS-SS connection.
    Hsms(hsms::Event),
    /// From the SECS-I line.
    Secs1(secs1::Event),
}

impl fmt::Display for TransportEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TransportEvent::Hsms(e) => write!(f, "HSMS {e:?}"),
            TransportEvent::Secs1(e) => write!(f, "SECS-I {e:?}"),
        }
    }
}

/// A transport event, sorted by what GEM does with it.
pub(crate) enum LinkEvent {
    /// A primary from the equipment.
    Primary(Incoming),
    /// Messages may flow now: HSMS selected, SECS-I line open. Initialization starts.
    Ready(TransportEvent),
    /// The connection or line closed: communications are lost.
    Down(TransportEvent),
    /// Anything else, passed on.
    Other(TransportEvent),
}

/// The handle of the transport.
#[derive(Clone)]
pub(crate) enum Link {
    Hsms(hsms::Hsms),
    Secs1(secs1::Secs1),
}

impl fmt::Debug for Link {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Link::Hsms(h) => h.fmt(f),
            Link::Secs1(s) => s.fmt(f),
        }
    }
}

impl Link {
    /// Whether messages may flow now.
    pub(crate) fn is_ready(&self) -> bool {
        match self {
            Link::Hsms(h) => h.state() == hsms::State::Selected,
            Link::Secs1(s) => s.state() == secs1::State::Connected,
        }
    }

    /// The error a call gets once the transport is closed for good.
    pub(crate) fn closed_error(&self) -> Error {
        match self {
            Link::Hsms(_) => Error::Hsms(hsms::Error::Closed),
            Link::Secs1(_) => Error::Secs1(secs1::Error::Closed),
        }
    }

    /// Completes once the transport is closed for good.
    pub(crate) async fn closed(&self) {
        match self {
            Link::Hsms(h) => {
                let _ = h
                    .state_changes()
                    .wait_for(|s| *s == hsms::State::Closed)
                    .await;
            }
            Link::Secs1(s) => {
                let _ = s
                    .state_changes()
                    .wait_for(|s| *s == secs1::State::Closed)
                    .await;
            }
        }
    }

    pub(crate) async fn close(&self) {
        match self {
            Link::Hsms(h) => h.close().await,
            Link::Secs1(s) => s.close().await,
        }
    }

    pub(crate) async fn send(&self, message: Message) -> Result<Option<Message>, Error> {
        Ok(match self {
            Link::Hsms(h) => h.send(message).await?,
            Link::Secs1(s) => s.send(message).await?,
        })
    }

    pub(crate) async fn reply(&self, to: &Incoming, body: Option<Item>) -> Result<(), Error> {
        match (self, to.origin) {
            (Link::Hsms(h), Origin::Hsms(header)) => {
                let to = hsms::Incoming {
                    message: to.bare(),
                    header,
                };
                Ok(h.reply(&to, body).await?)
            }
            (Link::Secs1(s), Origin::Secs1(header)) => {
                let to = secs1::Incoming {
                    message: to.bare(),
                    header,
                };
                Ok(s.reply(&to, body).await?)
            }
            _ => Err(Error::OtherTransport),
        }
    }

    pub(crate) async fn abort(&self, to: &Incoming) -> Result<(), Error> {
        match (self, to.origin) {
            (Link::Hsms(h), Origin::Hsms(header)) => {
                let to = hsms::Incoming {
                    message: to.bare(),
                    header,
                };
                Ok(h.abort(&to).await?)
            }
            (Link::Secs1(s), Origin::Secs1(header)) => {
                let to = secs1::Incoming {
                    message: to.bare(),
                    header,
                };
                Ok(s.abort(&to).await?)
            }
            _ => Err(Error::OtherTransport),
        }
    }
}

/// The event stream of the transport.
pub(crate) enum LinkEvents {
    Hsms(hsms::Events),
    Secs1(secs1::Events),
}

impl LinkEvents {
    pub(crate) async fn recv(&mut self) -> Option<LinkEvent> {
        Some(match self {
            LinkEvents::Hsms(events) => match events.recv().await? {
                hsms::Event::Primary(incoming) => LinkEvent::Primary(incoming.into()),
                e @ hsms::Event::Selected => LinkEvent::Ready(TransportEvent::Hsms(e)),
                e @ hsms::Event::Disconnected { .. } => LinkEvent::Down(TransportEvent::Hsms(e)),
                e => LinkEvent::Other(TransportEvent::Hsms(e)),
            },
            LinkEvents::Secs1(events) => match events.recv().await? {
                secs1::Event::Primary(incoming) => LinkEvent::Primary(incoming.into()),
                e @ secs1::Event::Connected { .. } => LinkEvent::Ready(TransportEvent::Secs1(e)),
                e @ secs1::Event::Disconnected { .. } => LinkEvent::Down(TransportEvent::Secs1(e)),
                e => LinkEvent::Other(TransportEvent::Secs1(e)),
            },
        })
    }
}

/// Whether an error means the transport is gone, so a sequence should stop rather than
/// carry on with the next step.
pub(crate) fn connection_gone(e: &Error) -> bool {
    matches!(
        e,
        Error::Hsms(hsms::Error::NotSelected | hsms::Error::ConnectionLost | hsms::Error::Closed)
            | Error::Secs1(
                secs1::Error::NotConnected | secs1::Error::ConnectionLost | secs1::Error::Closed
            )
    )
}
