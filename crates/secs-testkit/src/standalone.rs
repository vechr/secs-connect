//! The simulated tool's GEM behaviour without a connection, for tools that carry the
//! messages themselves: a tester's equipment mode, say. The answers and the state they build
//! (reports, links, enables, alarms, constants, control state) are the ones [`Equipment`]
//! gives over HSMS.
//!
//! [`Equipment`]: crate::Equipment

use secs2::{Item, Message};

use crate::equipment::{Delivery, EquipmentBuilder};
use crate::error::Error;
use crate::id::Id;
use crate::model::{Model, State};
use crate::response::Response;

/// A GEM model answering host primaries and building the tool's own messages, with no
/// connection of its own. Built by [`EquipmentBuilder::into_model`]; the builder's link
/// settings and scripted handlers do not apply.
///
/// ```
/// use secs2::{Item, Message};
/// use secs_testkit::{Equipment, Response};
///
/// let mut model = Equipment::builder()
///     .status_variable(1001u32, "Temp", "C", Item::f4(245.0))
///     .into_model();
/// let s1f3 = Message::from_sml("S1F3 W <L <U4 1001>>").unwrap();
/// assert_eq!(model.respond(&s1f3), Response::sml("<L [1] <F4 245>>"));
/// ```
#[derive(Debug)]
pub struct GemModel {
    model: Model,
}

impl EquipmentBuilder {
    /// The model alone, without a connection: see [`GemModel`].
    pub fn into_model(self) -> GemModel {
        GemModel { model: self.model }
    }
}

impl GemModel {
    /// The built-in answer to a host primary: [`Response::Reply`], [`Response::Abort`]
    /// (off-line, or not communicating in strict mode) or [`Response::Refuse`] (illegal
    /// data). Updates the state as the tool would.
    pub fn respond(&mut self, primary: &Message) -> Response {
        self.model.respond(primary)
    }

    /// The S6F11 W for event `ceid`: its linked reports with the variables' current values.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownId`] for an event the builder did not define; `Ok(Err(delivery))`
    /// when the tool would not send it (off-line, not communicating, not enabled).
    pub fn event(&mut self, ceid: impl Into<Id>) -> Result<Result<Message, Delivery>, Error> {
        let ceid = ceid.into();
        if !self.model.events.iter().any(|e| e.id == ceid) {
            return Err(Error::UnknownId(format!("event {ceid}")));
        }
        if let Some(not_sent) = self.gate() {
            return Ok(Err(not_sent));
        }
        Ok(match self.model.event_report(&ceid) {
            Some(body) => Ok(message(6, 11, body)),
            None => Err(Delivery::NotEnabled),
        })
    }

    /// Sets (`set`) or clears alarm `alid`. Returns the messages the tool sends for it, in
    /// order: S5F1 W when the host enabled the alarm, then the S6F11 W of its set or clear
    /// event when that event is enabled. Empty when the tool is off-line or, in strict
    /// mode, not communicating; the alarm state changes either way.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownId`] for an alarm the builder did not define.
    pub fn alarm(&mut self, alid: impl Into<Id>, set: bool) -> Result<Vec<Message>, Error> {
        let alid = alid.into();
        let (body, event) = self
            .model
            .change_alarm(&alid, set)
            .ok_or_else(|| Error::UnknownId(format!("alarm {alid}")))?;
        if self.gate().is_some() {
            return Ok(Vec::new());
        }
        let mut out: Vec<Message> = body.map(|b| message(5, 1, b)).into_iter().collect();
        if let Some(ceid) = event
            && let Some(report) = self.model.event_report(&ceid)
        {
            out.push(message(6, 11, report));
        }
        Ok(out)
    }

    /// The current value of a status variable, data variable or equipment constant.
    pub fn value(&self, vid: impl Into<Id>) -> Option<Item> {
        self.model.value(&vid.into())
    }

    /// Sets a variable's value, as the tool's own process would.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownId`] for a variable the builder did not define.
    pub fn set_value(&mut self, vid: impl Into<Id>, value: Item) -> Result<(), Error> {
        let vid = vid.into();
        if self.model.set_value(&vid, value) {
            Ok(())
        } else {
            Err(Error::UnknownId(format!("variable {vid}")))
        }
    }

    /// What the host has built up, and the control state.
    pub fn state(&self) -> &State {
        &self.model.state
    }

    /// Whether the tool would send now: on-line, and communicating in strict mode.
    fn gate(&self) -> Option<Delivery> {
        let model = &self.model;
        if !model.state.control_state.is_online() {
            Some(Delivery::Offline)
        } else if model.strict_communication && !model.state.communicating {
            Some(Delivery::NotCommunicating)
        } else {
            None
        }
    }
}

fn message(stream: u8, function: u8, body: Item) -> Message {
    Message::new(stream, function, true, Some(body)).expect("stream below 128")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Equipment;

    fn sml(text: &str) -> Message {
        Message::from_sml(text).unwrap()
    }

    #[test]
    fn events_and_alarms_follow_what_the_host_set_up() {
        let mut m = Equipment::builder()
            .status_variable(1001u32, "Temp", "C", Item::u4(245))
            .collection_event(5001u32, "LotStarted", [1001u32])
            .alarm(7001u32, 4, "Overheat")
            .into_model();
        assert!(matches!(m.event(5001u32), Ok(Err(Delivery::NotEnabled))));
        assert!(m.event(9u32).is_err());

        for request in [
            "S2F33 W <L <U4 1> <L <L <U4 100> <L <U4 1001>>>>>",
            "S2F35 W <L <U4 2> <L <L <U4 5001> <L <U4 100>>>>>",
            "S2F37 W <L <BOOLEAN TRUE> <L>>",
            "S5F3 W <L <B 0x80> <U4 7001>>",
        ] {
            assert!(
                matches!(m.respond(&sml(request)), Response::Reply(_)),
                "{request}"
            );
        }
        m.set_value(1001u32, Item::u4(250)).unwrap();
        let report = m.event(5001u32).unwrap().unwrap();
        assert_eq!(report.name(), "S6F11");
        let reports = report.body().unwrap().get(2).unwrap();
        assert_eq!(
            reports.get(0).unwrap().get(1).unwrap().get(0),
            Some(&Item::u4(250))
        );

        let sent = m.alarm(7001u32, true).unwrap();
        assert_eq!(sent.len(), 1);
        assert_eq!(
            sent[0].body().unwrap().get(0),
            Some(&Item::binary_byte(0x84))
        );
        assert!(m.state().active_alarms.contains(&Id::from(7001u32)));
    }
}
