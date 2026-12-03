//! # hsms — HSMS-SS transport for SECS-II, host side
//!
//! HSMS (SEMI E37) carries SECS-II messages over TCP/IP; HSMS-SS (SEMI E37.1) is its
//! single-session subset, the one equipment uses as a SECS-I replacement. This crate runs
//! one HSMS-SS connection: it connects (active) or listens (passive), performs the Select
//! procedure, keeps the link alive with Linktest, matches replies to their primaries by
//! system bytes, enforces T3/T5/T6/T7/T8, and reconnects after failures.
//!
//! Message bodies are [`secs2`] items; this crate adds only the transport.
//!
//! ```no_run
//! use hsms::{Config, Event, Hsms};
//! use secs2::{Item, Message};
//!
//! # async fn run() -> Result<(), Box<dyn std::error::Error>> {
//! let config = Config::active("192.168.0.10:5000".parse()?, 0);
//! let (hsms, mut events) = Hsms::start(config).await?;
//! hsms.wait_selected().await?;
//!
//! // S1F13 W: establish communications.
//! let s1f14 = hsms.send(Message::new(1, 13, true, Some(Item::empty_list()))?).await?;
//! println!("{:#}", s1f14.unwrap());
//!
//! tokio::spawn(async move {
//!     while let Some(event) = events.recv().await {
//!         match event {
//!             Event::Primary(incoming) => println!("{}", incoming.message),
//!             Event::Disconnected { reason } => println!("disconnected: {reason}"),
//!             _ => {}
//!         }
//!     }
//! });
//! # Ok(())
//! # }
//! ```
//!
//! ## What is where
//!
//! - [`Hsms`] — the handle: [`start`](Hsms::start), [`send`](Hsms::send),
//!   [`reply`](Hsms::reply), [`abort`](Hsms::abort), [`linktest`](Hsms::linktest),
//!   [`close`](Hsms::close), state; for fault injection, [`send_raw`](Hsms::send_raw) and
//!   [`set_reply_mask`](Hsms::set_reply_mask).
//! - [`Events`] / [`Event`] — incoming primaries and connection events.
//! - [`Config`], [`Mode`], [`Timeouts`], [`Quirks`] — settings.
//! - [`Header`], [`SType`], [`SelectStatus`], [`RejectReason`], [`Frame`] — the wire
//!   format, for tools and tests.
//!
//! ## Behaviour, by the standard
//!
//! | Situation | What happens |
//! | --------- | ------------ |
//! | Active: connect fails | retried every T5 |
//! | Active: no Select.rsp within T6, non-zero SelectStatus, or any other message | close, retry after T5 |
//! | Passive: no Select.req within T7, or any other message first | close, accept again |
//! | Passive: a second connection while one is in use | closed at once |
//! | Select.req while selected | Select.rsp status 1 (already active), session kept |
//! | Linktest.req | Linktest.rsp |
//! | No Linktest.rsp within T6 | close |
//! | A reply within T3 | returned by [`send`](Hsms::send) |
//! | No reply within T3 | [`Error::ReplyTimeout`]; the connection stays up |
//! | A reply nobody waits for | [`Event::UnexpectedReply`] |
//! | Reject.req for an open transaction | that call fails with [`Error::Rejected`] |
//! | S9F1/3/5/7/11 naming an open transaction | that call fails at once with [`Error::Refused`] |
//! | A response for no open transaction | Reject.req reason 3 |
//! | PType other than 0 | Reject.req reason 2 |
//! | Deselect.req or an undefined SType | Reject.req reason 1 |
//! | Separate.req | close |
//! | Length below 10, above the maximum, or a gap longer than T8 inside a message | close |
//! | [`close`](Hsms::close) while selected | Separate.req, then close |

#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod config;
mod connection;
mod error;
mod event;
mod frame;
mod header;

pub use config::{Config, Mode, Quirks, Timeouts};
pub use connection::Hsms;
pub use error::{Error, S9Error};
pub use event::{DisconnectReason, Event, Events, Incoming, State};
pub use frame::{Frame, FrameError, read_frame};
pub use header::{
    CONTROL_SESSION_ID, Header, MAX_DEVICE_ID, PTYPE_SECS2, RejectReason, SType, SelectStatus,
};

/// Compiles the README examples as doctests, so the documentation cannot drift.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct CrateReadme;
