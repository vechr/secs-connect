//! # secs-gem — a SECS/GEM (SEMI E30) host
//!
//! The top layer of `secs-connect`: a GEM host for one piece of equipment, over an HSMS-SS
//! connection ([`hsms`]) carrying SECS-II messages ([`secs2`]).
//!
//! - **Typed messages** for what a host sends and receives ([`messages`]): status and data
//!   variables, equipment constants, clock, reports and event links, host commands, alarms,
//!   event reports, process programs, terminal text, stream 9 errors.
//! - **[`GemHost`]**: runs the initialization sequence after every (re)connection —
//!   establish communications, then optionally on-line request, clock, reports and links,
//!   alarms, control state — answers event reports, alarms and terminal text the moment they
//!   arrive, names event report values by VID, and offers every request as one `async` call.
//! - **IDs in any format** ([`Id`], [`IdFormats`]): equipment send CEIDs, VIDs, RPTIDs as
//!   `U2`, `U4`, `A`…; the host matches them whatever the width, and sends them as
//!   configured.
//!
//! ```no_run
//! use secs_gem::{EventLink, GemConfig, GemEvent, GemHost, Id, ReportDefinition};
//!
//! # async fn run() -> Result<(), secs_gem::Error> {
//! let mut config = GemConfig::default();
//! config.reports = vec![ReportDefinition::new(100u32, [1001u32, 1002])];
//! config.links = vec![EventLink::new(2001u32, [100u32])];
//! config.init.enable_alarms = true;
//!
//! let transport = hsms::Config::active("192.168.0.10:5000".parse().unwrap(), 0);
//! let (host, mut events) = GemHost::start(transport, config).await?;
//! host.wait_communicating().await?;
//!
//! let values = host.status_values(&[Id::from(1u32), Id::from(2u32)]).await?;
//! let reply = host.host_command("START", &[]).await?;
//!
//! while let Some(event) = events.recv().await {
//!     if let GemEvent::Collection(e) = event {
//!         println!("event {}: {:?}", e.ceid, e.value(&Id::from(1001u32)));
//!     }
//! }
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod ack;
mod config;
mod error;
mod host;
mod id;
pub mod messages;
mod reports;
mod state;
mod time;
mod transport;

pub use ack::{Ack, AckKind};
pub use config::{Clock, Establish, GemConfig, InitSteps, Unhandled};
pub use error::Error;
pub use host::{GemEvent, GemEvents, GemHost, InitReport, InitStep};
pub use id::{Id, IdFormat, IdFormats};
pub use reports::{CollectionEvent, EventLink, Report, ReportDefinition, ReportRegistry};
pub use state::{CommState, ControlState};
pub use time::{TimeFormat, format_unix, utc_now};
pub use transport::{Incoming, Origin, Transport, TransportEvent};

/// Compiles and runs the README examples as doctests, so the documentation cannot drift.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct CrateReadme;
