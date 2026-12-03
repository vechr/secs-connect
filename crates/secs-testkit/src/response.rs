//! What the equipment does with a primary from the host: the built-in behaviour, a scripted
//! reply, or a fault.

use std::time::Duration;

use hsms::{RejectReason, S9Error};
use secs2::{Item, Message};

/// The equipment's answer to one primary from the host.
///
/// Returned by a handler registered with [`EquipmentBuilder::on`](crate::EquipmentBuilder::on)
/// or queued with [`Equipment::once`](crate::Equipment::once). Everything except
/// [`Default`](Response::Default) and [`Reply`](Response::Reply) is a fault a real tool can
/// produce, so a host can be tested against each.
#[derive(Debug, Clone, PartialEq)]
pub enum Response {
    /// The built-in GEM behaviour (see the crate documentation).
    Default,
    /// Reply `SxF(y+1)` with this body.
    Reply(Option<Item>),
    /// Reply `SxF0`: the transaction is aborted.
    Abort,
    /// Send nothing: the host waits for its T3.
    Ignore,
    /// Do what the inner response says, `Duration` later. The built-in behaviour still takes
    /// effect at once (a report defined by a delayed S2F33 exists before its S2F34 is sent).
    Delay(Duration, Box<Response>),
    /// Refuse with a stream 9 message carrying the primary's header (S9F1/3/5/7/11).
    Refuse(S9Error),
    /// Answer with an HSMS Reject.req for the primary.
    Reject(RejectReason),
    /// Reply `SxF(y+1)` whose body is these bytes as they are: a malformed reply.
    RawBody(Vec<u8>),
    /// Close the TCP connection without Separate.req, as a crashing tool would.
    Disconnect,
    /// Send Separate.req, then close the connection.
    Separate,
}

impl Response {
    /// A reply with `body`.
    pub fn reply(body: Item) -> Response {
        Response::Reply(Some(body))
    }

    /// A reply whose body is the SML of one item, e.g. `"<B 0>"`.
    ///
    /// # Panics
    ///
    /// When `body` is not valid SML: it is test input, written by hand.
    pub fn sml(body: &str) -> Response {
        match Item::from_sml(body) {
            Ok(item) => Response::reply(item),
            Err(e) => panic!("Response::sml({body:?}): {e}"),
        }
    }

    /// `self`, `delay` later.
    pub fn after(self, delay: Duration) -> Response {
        Response::Delay(delay, Box::new(self))
    }
}

/// A handler for host primaries of one stream and function.
pub(crate) type Handler = std::sync::Arc<dyn Fn(&Message) -> Response + Send + Sync>;
