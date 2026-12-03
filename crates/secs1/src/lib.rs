//! # secs1 — SECS-I transport for SECS-II
//!
//! SECS-I (SEMI E4) carries SECS-II messages over an RS-232 line: half duplex, one block of
//! at most 254 bytes at a time, each block asked for with ENQ, granted with EOT and
//! acknowledged with ACK. Older equipment speaks only SECS-I; on a modern host the line
//! usually reaches it through a TCP/IP terminal server, which this crate connects to as
//! well as to a local serial port.
//!
//! This crate runs one SECS-I line: the block transfer protocol (handshakes, contention,
//! checksums, retries, T1/T2), and the message protocol on top (blocking and reassembly,
//! duplicate detection, reply matching by system bytes, T3/T4). Message bodies are
//! [`secs2`] items; the API matches the `hsms` crate's.
//!
//! ```no_run
//! use secs1::{Config, Event, Link, Secs1};
//! use secs2::{Item, Message};
//!
//! # async fn run() -> Result<(), Box<dyn std::error::Error>> {
//! // The tool's RS-232 port, reached through a terminal server on 192.168.0.20:4001.
//! let link = Link::TcpClient { remote: "192.168.0.20:4001".parse()? };
//! let (secs1, mut events) = Secs1::start(Config::host(link, 0)).await?;
//! secs1.wait_connected().await?;
//!
//! // S1F13 W: establish communications.
//! let s1f14 = secs1.send(Message::new(1, 13, true, Some(Item::empty_list()))?).await?;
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
//! - [`Secs1`] — the handle: [`start`](Secs1::start), [`attach`](Secs1::attach),
//!   [`send`](Secs1::send), [`reply`](Secs1::reply), [`abort`](Secs1::abort),
//!   [`close`](Secs1::close), state.
//! - [`Events`] / [`Event`] — incoming primaries and line events.
//! - [`Config`], [`Link`], [`Role`], [`Timeouts`] — settings: the E4 Table 4 parameters.
//! - [`Header`], [`Block`], [`checksum`], [`ENQ`], [`EOT`], [`ACK`], [`NAK`] — the wire
//!   format, for tools and tests.
//!
//! ## Behaviour, by the standard
//!
//! | Situation | What happens |
//! | --------- | ------------ |
//! | ENQ received while idle | EOT, then the block is received |
//! | Both ends send ENQ (contention) | the host gives way: it receives, then sends its block (E4 §5.8.2.1) |
//! | No EOT, or no ACK, within T2 | the block is retried from ENQ; after RTY retries the send fails |
//! | Any character but ACK after a block | treated as NAK |
//! | No length byte within T2, a gap above T1 inside a block | NAK |
//! | Illegal length or wrong checksum | NAK once the sender stops (T1 of silence) |
//! | Device id other than the configured one, or the wrong R-bit | [`Event::Discarded`] (routing error) |
//! | A block equal to the previous one | dropped as a duplicate (configurable) |
//! | A block that is not the next of an open message nor a first block | [`Event::Discarded`] |
//! | No next block within T4 | the message is discarded; a reply fails with [`Error::ReplyDiscarded`] |
//! | No first reply block within T3 | [`Error::ReplyTimeout`]; the line stays open |
//! | A reply nobody waits for | [`Event::UnexpectedReply`] |
//! | S9F1/3/5/7/11 naming an open transaction | that call fails at once with [`Error::Refused`] |
//! | The TCP connection or port fails | reopened after `reconnect` |
//!
//! Messages are sent one at a time, their blocks in order; received messages may
//! interleave. System bytes are the source id and a transaction counter (E4 R1-5).

#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod block;
mod config;
mod connection;
mod error;
mod event;
mod header;
mod line;

pub use block::{
    ACK, Block, BlockError, ENQ, EOT, MAX_BLOCK_DATA, MAX_MESSAGE_LENGTH, NAK, checksum,
    valid_length,
};
pub use config::{Config, Link, Role, Timeouts};
pub use connection::Secs1;
pub use error::{Error, S9Error};
pub use event::{DiscardReason, DisconnectReason, Event, Events, Incoming, State};
pub use header::{Header, MAX_BLOCK_NUMBER, MAX_DEVICE_ID};

/// Compiles the README examples as doctests, so the documentation cannot drift.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct CrateReadme;
