//! # secs-testkit — a simulated GEM equipment for testing hosts
//!
//! A SECS/GEM host is hard to test: real equipment is expensive, busy in production and
//! cannot be made to fail on demand. This crate is the other end of the wire: an HSMS-SS
//! equipment with a working GEM model (variables, collection events and reports, alarms,
//! constants, remote commands, process programs, control state), scriptable per message,
//! and able to produce the faults real tools produce.
//!
//! ```
//! use std::time::Duration;
//! use secs2::Item;
//! use secs_testkit::{Delivery, Equipment, Response};
//!
//! # #[tokio::main(flavor = "current_thread")]
//! # async fn main() -> Result<(), Box<dyn std::error::Error>> {
//! // A tool with a temperature, a lot ID, a "lot started" event and an alarm.
//! let equipment = Equipment::builder()
//!     .identity("REFLOW-7", "2.1")
//!     .status_variable(1001u32, "Temp", "C", Item::f4(245.0))
//!     .data_variable(3001u32, "LotId", "", Item::ascii("LOT-1"))
//!     .collection_event(5001u32, "LotStarted", [3001u32, 1001])
//!     .alarm(7001u32, 4, "Overheat")
//!     .listen("127.0.0.1:0".parse()?)
//!     .await?;
//!
//! // The host under test connects to equipment.addr() …
//! let config = hsms::Config::active(equipment.addr(), 0);
//! let (host, _events) = hsms::Hsms::start(config).await?;
//! host.wait_selected().await?;
//!
//! // … and is answered by the GEM model:
//! let s1f2 = host.send(secs2::Message::from_sml("S1F1 W")?).await?.unwrap();
//! assert_eq!(s1f2.to_string(), r#"S1F2 <L [2] <A "REFLOW-7"> <A "2.1">> ."#);
//!
//! // Everything the host sent can be asserted, in order.
//! assert_eq!(equipment.expect("S1F1").await.name(), "S1F1");
//!
//! // Script a fault: the next S1F3 is never answered (the host's T3 expires).
//! equipment.once(1, 3, Response::Ignore);
//!
//! // The event is not sent: the host has not defined, linked and enabled it.
//! assert_eq!(equipment.trigger(5001u32).await?, Delivery::NotEnabled);
//! # Ok(())
//! # }
//! ```
//!
//! ## The GEM model
//!
//! What the equipment answers when no script says otherwise ([`Response::Default`]):
//!
//! | Host sends | Equipment |
//! | ---------- | --------- |
//! | S1F1 | S1F2 MDLN, SOFTREV |
//! | S1F3, S1F11 | status variable values / names (empty list: all; unknown SVID: zero-length) |
//! | S1F13 | S1F14 COMMACK 0; communicating |
//! | S1F15 / S1F17 | OFLACK 0, host off-line / ONLACK 0, 1 (equipment off-line) or 2 (already on-line) |
//! | S1F21, S1F23 | data variable names / event names and variables |
//! | S2F13, S2F15, S2F29 | constant values / set (EAC 1 unknown, 3 out of range, all or nothing) / names, ranges, defaults |
//! | S2F17, S2F31 | the time (set by S2F31, else UTC) / TIACK 0 for a 12- or 16-digit TIME, else 1 |
//! | S2F33 | define and delete reports: DRACK 3 (RPTID defined), 4 (unknown VID), all or nothing; an empty list deletes every report and link |
//! | S2F35 | link and unlink: LRACK 3 (already linked), 4 (unknown CEID), 5 (unknown RPTID) |
//! | S2F37 | enable/disable events (empty list: all); ERACK 1 for an unknown CEID |
//! | S2F21, S2F41, S2F49 | CMDA/HCACK from [`remote_command`](EquipmentBuilder::remote_command), 1 for others, 2 unless on-line/remote |
//! | S2F23 | starts or stops a trace (S6F1 per group of samples); TIAACK 1, 3, 4, 5 |
//! | S2F25, S2F39 | the same bytes back / GRANT 0 |
//! | S2F43 | spooled streams (STRACK 1 for stream 1, 4 for a secondary function): their messages are spooled while the host is away |
//! | S2F45, S2F47 | limits of variables declared with [`variable_limits`](EquipmentBuilder::variable_limits) (LVACK 1, 2, 4 with LIMITACK 3, 4, 5) / their attributes |
//! | S5F3, S5F5, S5F7 | enable/disable alarms (zero-length ALID: all) / alarm list / enabled alarms |
//! | S6F15, S6F19 | the event's report / a report's values |
//! | S6F17, S6F21 | the same, annotated (VID with each value) |
//! | S6F23 | transmit (RSDC 0) or purge (1) the spool; RSDA 2 when empty |
//! | S7F1, F3, F5, F17, F19 | grant, store, send, delete (ACKC7 4 when a PPID does not exist), list process programs |
//! | S10F3, S10F5 | ACKC10 0; the text is kept in [`State::terminal`] |
//! | another function of streams 1, 2, 5, 6, 7, 10 | S9F5 |
//! | another stream | S9F3 |
//! | a body the message does not allow | S9F7 |
//!
//! Every message with its request and reply structure: `docs/reference/testkit-messages.md` in the
//! repository.
//!
//! Off-line, everything but S1F13 and S1F17 is aborted (`SxF0`), and the equipment sends
//! nothing of its own. With [`strict_communication`](EquipmentBuilder::strict_communication),
//! the same holds until S1F13/S1F14. IDs from the host are compared whatever their width
//! (`U2 7` = `U4 7`); the equipment sends its own in one format
//! ([`id_format`](EquipmentBuilder::id_format)).
//!
//! The equipment's own messages: [`trigger`](Equipment::trigger) (S6F11),
//! [`trigger_annotated`](Equipment::trigger_annotated) (S6F13), S6F1 for a running trace,
//! [`request_time`](Equipment::request_time) (S2F17),
//! [`set_alarm`](Equipment::set_alarm) / [`clear_alarm`](Equipment::clear_alarm) (S5F1,
//! then the alarm's event), [`send_terminal`](Equipment::send_terminal) (S10F1),
//! [`send`](Equipment::send) (anything).
//!
//! ## Faults
//!
//! | Fault | How |
//! | ----- | --- |
//! | No reply (host T3) | [`Response::Ignore`] |
//! | Late reply | [`Response::after`] / [`Response::Delay`] |
//! | Abort `SxF0` | [`Response::Abort`] |
//! | S9F1/3/5/7/11 with the message's header | [`Response::Refuse`] |
//! | HSMS Reject.req | [`Response::Reject`] |
//! | Malformed reply body | [`Response::RawBody`] |
//! | Any bytes on the wire | [`Equipment::send_raw`] |
//! | Connection dropped / separated | [`Response::Disconnect`], [`Response::Separate`], [`Equipment::disconnect`], [`Equipment::separate`] |
//! | Select refused | [`EquipmentBuilder::select_status`] |
//! | Linktest unanswered (host T6) | [`EquipmentBuilder::answer_linktest`] |
//! | Off-line, local | [`Equipment::set_control_state`] |
//!
//! A response applies to one message with [`Equipment::once`], or to every message of a
//! kind with [`EquipmentBuilder::on`], whose handler sees the message and may return
//! [`Response::Default`] to fall back to the model.
//!
//! ## HSMS
//!
//! The equipment speaks HSMS-SS on its own implementation, using only `hsms`'s frame
//! types, so it is an independent peer of the host under test. Passive
//! ([`listen`](EquipmentBuilder::listen), one connection at a time, T7) or active
//! ([`connect`](EquipmentBuilder::connect), Select.req, T6, reconnect every T5). It answers
//! Select.req (status 1 when already selected), Linktest.req, Separate.req; rejects a data
//! message before select (reason 4), a response to nothing (3), an unknown SType (1) or
//! PType (2); fails its own transaction on Reject.req, `SxF0` or T3.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

mod equipment;
mod error;
mod id;
mod link;
mod model;
mod response;
mod standalone;

pub use equipment::{Delivery, Equipment, EquipmentBuilder};
pub use error::Error;
pub use id::Id;
pub use model::{ControlState, State};
pub use response::Response;
pub use standalone::GemModel;

/// Compiles and runs the README examples as doctests, so the documentation cannot drift.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct CrateReadme;

/// The workspace README, tested here: this crate reaches every layer it shows (`secs-gem` as a
/// dev-dependency).
#[cfg(doctest)]
#[doc = include_str!("../../../README.md")]
struct WorkspaceReadme;

/// The pages of `docs/`, tested here for the same reason: every Rust example in them is
/// compiled, and run unless marked `no_run`.
#[cfg(doctest)]
mod docs {
    macro_rules! pages {
        ($($name:ident = $path:literal;)*) => {
            $(
                #[doc = include_str!(concat!("../../../docs/", $path))]
                struct $name;
            )*
        };
    }

    pages! {
        Index = "README.md";
        FirstRun = "tutorial/01-first-run.md";
        Messages = "tutorial/02-messages.md";
        TalkingHsms = "tutorial/03-talking-hsms.md";
        GemHost = "tutorial/04-gem-host.md";
        Requests = "tutorial/05-requests-and-commands.md";
        Testing = "tutorial/06-testing-your-host.md";
        Secs1Tools = "tutorial/07-secs1-tools.md";
        ConnectRealTool = "how-to/connect-a-real-tool.md";
        CollectData = "how-to/collect-data.md";
        Production = "how-to/production.md";
        Troubleshooting = "how-to/troubleshooting.md";
        Architecture = "concepts/architecture.md";
        GemBehaviour = "concepts/gem-behaviour.md";
        GemMessages = "reference/gem-messages.md";
        SecsIiEncoding = "reference/secs-ii-encoding.md";
        HsmsReference = "reference/hsms.md";
        Secs1Reference = "reference/secs1.md";
        InternalsSecs2 = "internals/secs2.md";
        InternalsHsms = "internals/hsms.md";
        InternalsSecs1 = "internals/secs1.md";
        InternalsGem = "internals/gem.md";
        InternalsTestkit = "internals/testkit.md";
        TestkitMessages = "reference/testkit-messages.md";
    }
}
