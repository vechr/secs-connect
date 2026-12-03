//! Report definitions, event links, and decoding event reports into named values.
//!
//! An S6F11 carries values only: which VID each value is, the host knows from the report
//! definitions it sent (S2F33), or from the equipment's documentation for reports the
//! equipment has built in. [`ReportRegistry`] remembers both, and turns an [`EventReport`]
//! into a [`CollectionEvent`] whose values can be looked up by VID.

use std::collections::HashMap;

use secs2::Item;
use tracing::warn;

use crate::id::Id;
use crate::messages::s6::EventReport;

/// A report: an RPTID and the VIDs whose values it carries, in order (S2F33).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportDefinition {
    /// RPTID.
    pub rptid: Id,
    /// VIDs, in report order.
    pub vids: Vec<Id>,
}

impl ReportDefinition {
    /// A report definition.
    ///
    /// ```
    /// use secs_gem::ReportDefinition;
    /// let lot = ReportDefinition::new(100u32, [1001u32, 1002]);
    /// let named = ReportDefinition::new("LOT", ["LotId", "Recipe"]);
    /// assert_eq!(lot.vids.len(), 2);
    /// ```
    pub fn new<V: Into<Id>>(
        rptid: impl Into<Id>,
        vids: impl IntoIterator<Item = V>,
    ) -> ReportDefinition {
        ReportDefinition {
            rptid: rptid.into(),
            vids: vids.into_iter().map(Into::into).collect(),
        }
    }
}

/// A collection event and the reports sent when it happens (S2F35).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventLink {
    /// CEID.
    pub ceid: Id,
    /// RPTIDs.
    pub rptids: Vec<Id>,
}

impl EventLink {
    /// An event link.
    pub fn new<R: Into<Id>>(ceid: impl Into<Id>, rptids: impl IntoIterator<Item = R>) -> EventLink {
        EventLink {
            ceid: ceid.into(),
            rptids: rptids.into_iter().map(Into::into).collect(),
        }
    }
}

/// One report of a [`CollectionEvent`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// RPTID.
    pub rptid: Id,
    /// The values, in report order.
    pub values: Vec<Item>,
    /// The VID of each value, when the report's definition is known and has as many VIDs as
    /// values arrived; `None` otherwise.
    pub vids: Option<Vec<Id>>,
}

/// An event report with its values named: what [`GemEvent::Collection`](crate::GemEvent)
/// carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectionEvent {
    /// DATAID.
    pub dataid: Id,
    /// CEID: which event happened.
    pub ceid: Id,
    /// The reports linked to the event.
    pub reports: Vec<Report>,
}

impl CollectionEvent {
    /// The value of `vid`, from the first report that carries it.
    ///
    /// ```
    /// use secs_gem::{CollectionEvent, Id, Report};
    /// use secs2::Item;
    ///
    /// let event = CollectionEvent {
    ///     dataid: Id::from(1u8),
    ///     ceid: Id::from(1000u32),
    ///     reports: vec![Report {
    ///         rptid: Id::from(100u8),
    ///         values: vec![Item::ascii("LOT-1"), Item::f4(72.5)],
    ///         vids: Some(vec![Id::from(1001u32), Id::from(1002u32)]),
    ///     }],
    /// };
    /// assert_eq!(event.value(&Id::from(1002u32)), Some(&Item::f4(72.5)));
    /// ```
    pub fn value(&self, vid: &Id) -> Option<&Item> {
        self.values().find(|(v, _)| *v == vid).map(|(_, item)| item)
    }

    /// Every named value: (VID, value), across the reports whose definition is known.
    pub fn values(&self) -> impl Iterator<Item = (&Id, &Item)> {
        self.reports.iter().flat_map(|r| {
            r.vids
                .iter()
                .flat_map(move |vids| vids.iter().zip(&r.values))
        })
    }
}

/// The report definitions known to the host: those it made (S2F33), and those built into
/// the equipment.
///
/// Built-in reports come in two kinds. Some equipment has fixed reports with RPTIDs unique
/// across the tool ([`predefine`](ReportRegistry::predefine)); some numbers its fixed reports
/// per event, so the same RPTID means different VIDs for different CEIDs
/// ([`predefine_for_event`](ReportRegistry::predefine_for_event)). A report is looked up for
/// its event first, then among the host's definitions, then among the fixed ones.
///
/// ```
/// use secs_gem::{Id, ReportDefinition, ReportRegistry};
///
/// let mut registry = ReportRegistry::default();
/// registry.predefine(&[ReportDefinition::new(1u32, [10u32, 11])]);
/// registry.predefine_for_event(&Id::from(500u32), &[ReportDefinition::new(1u32, [20u32])]);
/// assert_eq!(registry.get(&1u32.into()), Some(&[Id::from(10u32), Id::from(11u32)][..]));
/// assert_eq!(registry.get_for_event(&500u32.into(), &1u32.into()), Some(&[Id::from(20u32)][..]));
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReportRegistry {
    reports: HashMap<Id, Vec<Id>>,
    predefined: HashMap<Id, Vec<Id>>,
    per_event: HashMap<(Id, Id), Vec<Id>>,
}

impl ReportRegistry {
    /// Records definitions, as S2F33 does: a definition with VIDs replaces the report, one
    /// without deletes it.
    pub fn define(&mut self, definitions: &[ReportDefinition]) {
        for d in definitions {
            if d.vids.is_empty() {
                self.reports.remove(&d.rptid);
            } else {
                self.reports.insert(d.rptid.clone(), d.vids.clone());
            }
        }
    }

    /// Forgets every definition the host made, as S2F33 with an empty list does. The
    /// equipment's built-in reports stay.
    pub fn clear(&mut self) {
        self.reports.clear();
    }

    /// Records reports built into the equipment, with RPTIDs unique across the tool.
    pub fn predefine(&mut self, definitions: &[ReportDefinition]) {
        for d in definitions {
            self.predefined.insert(d.rptid.clone(), d.vids.clone());
        }
    }

    /// Records reports built into the equipment for event `ceid`, whose RPTIDs need only be
    /// unique within the event.
    pub fn predefine_for_event(&mut self, ceid: &Id, definitions: &[ReportDefinition]) {
        for d in definitions {
            self.per_event
                .insert((ceid.clone(), d.rptid.clone()), d.vids.clone());
        }
    }

    /// The VIDs of a report the host defined, or else of a built-in one with a unique RPTID.
    pub fn get(&self, rptid: &Id) -> Option<&[Id]> {
        self.reports
            .get(rptid)
            .or_else(|| self.predefined.get(rptid))
            .map(Vec::as_slice)
    }

    /// The VIDs of report `rptid` as sent with event `ceid`: a built-in report of the event
    /// first, then as [`get`](ReportRegistry::get).
    pub fn get_for_event(&self, ceid: &Id, rptid: &Id) -> Option<&[Id]> {
        self.per_event
            .get(&(ceid.clone(), rptid.clone()))
            .map(Vec::as_slice)
            .or_else(|| self.get(rptid))
    }

    /// Names the values of an event report.
    pub fn decode(&self, report: EventReport) -> CollectionEvent {
        let ceid = report.ceid;
        let reports = report
            .reports
            .into_iter()
            .map(|(rptid, values)| {
                let vids = match self.get_for_event(&ceid, &rptid) {
                    Some(vids) if vids.len() == values.len() => Some(vids.to_vec()),
                    Some(vids) => {
                        warn!(
                            %rptid,
                            defined = vids.len(),
                            received = values.len(),
                            "report value count does not match its definition"
                        );
                        None
                    }
                    None => None,
                };
                Report {
                    rptid,
                    values,
                    vids,
                }
            })
            .collect();
        CollectionEvent {
            dataid: report.dataid,
            ceid,
            reports,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(reports: Vec<(Id, Vec<Item>)>) -> EventReport {
        EventReport {
            dataid: 1u8.into(),
            ceid: 1000u32.into(),
            reports,
        }
    }

    #[test]
    fn decode_names_values() {
        let mut registry = ReportRegistry::default();
        registry.define(&[
            ReportDefinition::new(100u32, [1001u32, 1002]),
            ReportDefinition::new(101u32, [2001u32]),
        ]);
        let event = registry.decode(report(vec![
            (100u32.into(), vec![Item::ascii("LOT-1"), Item::f4(72.5)]),
            (101u32.into(), vec![Item::boolean(true)]),
            (999u32.into(), vec![Item::u1(1)]),
        ]));
        assert_eq!(event.value(&1001u32.into()), Some(&Item::ascii("LOT-1")));
        assert_eq!(event.value(&2001u32.into()), Some(&Item::boolean(true)));
        assert_eq!(event.value(&3u32.into()), None);
        assert_eq!(event.reports[2].vids, None, "unknown report");
        assert_eq!(event.values().count(), 3);
    }

    #[test]
    fn mismatched_count_is_not_named() {
        let mut registry = ReportRegistry::default();
        registry.define(&[ReportDefinition::new(100u32, [1u8, 2u8])]);
        let event = registry.decode(report(vec![(100u32.into(), vec![Item::u1(1)])]));
        assert_eq!(event.reports[0].vids, None);
        assert_eq!(event.value(&1u8.into()), None);
    }

    #[test]
    fn define_replace_delete_clear() {
        let mut registry = ReportRegistry::default();
        registry.define(&[ReportDefinition::new(1u8, [10u8])]);
        registry.define(&[ReportDefinition::new(1u8, [11u8, 12u8])]);
        assert_eq!(registry.get(&1u8.into()).unwrap().len(), 2);
        registry.define(&[ReportDefinition::new(1u8, Vec::<u8>::new())]);
        assert_eq!(registry.get(&1u8.into()), None);
        registry.define(&[ReportDefinition::new(2u8, [1u8])]);
        registry.clear();
        assert_eq!(registry, ReportRegistry::default());
    }

    #[test]
    fn built_in_reports() {
        let mut registry = ReportRegistry::default();
        registry.predefine(&[ReportDefinition::new(1u8, [10u8, 11u8])]);
        // RPTID 1 means another report for event 500 (EQS: "unique CEID" reports).
        registry.predefine_for_event(&500u32.into(), &[ReportDefinition::new(1u8, [20u8])]);

        let at = |registry: &ReportRegistry, ceid: u32, values: Vec<Item>| {
            registry.decode(EventReport {
                dataid: 0u8.into(),
                ceid: ceid.into(),
                reports: vec![(1u8.into(), values)],
            })
        };
        let event = at(&registry, 1000, vec![Item::u1(1), Item::u1(2)]);
        assert_eq!(event.value(&11u8.into()), Some(&Item::u1(2)));
        let event = at(&registry, 500, vec![Item::u1(7)]);
        assert_eq!(event.value(&20u8.into()), Some(&Item::u1(7)));
        assert_eq!(event.value(&10u8.into()), None);

        // The host's own definition wins over a built-in one with the same RPTID, and
        // clearing the host's definitions leaves the built-in ones.
        registry.define(&[ReportDefinition::new(1u8, [30u8, 31u8])]);
        assert_eq!(
            at(&registry, 1000, vec![Item::u1(1), Item::u1(2)]).value(&31u8.into()),
            Some(&Item::u1(2))
        );
        registry.clear();
        assert_eq!(registry.get(&1u8.into()).map(<[Id]>::len), Some(2));
        assert_eq!(
            at(&registry, 500, vec![Item::u1(7)]).value(&20u8.into()),
            Some(&Item::u1(7))
        );
    }

    #[test]
    fn ids_of_any_width_match() {
        let mut registry = ReportRegistry::default();
        registry.define(&[ReportDefinition::new(100u32, [7u32])]);
        // The equipment sent RPTID as U2 and the definition was U4: same Id.
        let rptid = Id::from_item(&Item::u2(100)).unwrap();
        let event = registry.decode(report(vec![(rptid, vec![Item::u1(1)])]));
        assert_eq!(event.value(&7u8.into()), Some(&Item::u1(1)));
    }
}
