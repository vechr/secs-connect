//! Stream 6: data collection — event reports.

use secs2::{Item, Message};

use super::{body, expect, id, list, list_of, message};
use crate::Error;
use crate::id::{Id, IdFormats};

/// An event report as it arrives (S6F11, S6F16): the reports carry values only, in the order
/// of each report's definition. [`CollectionEvent`](crate::CollectionEvent) adds the VIDs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventReport {
    /// DATAID.
    pub dataid: Id,
    /// CEID: which event happened.
    pub ceid: Id,
    /// RPTID and the values of each linked report.
    pub reports: Vec<(Id, Vec<Item>)>,
}

fn event_report(m: &Message) -> Result<EventReport, Error> {
    let [dataid, ceid, reports] = list_of(m, body(m)?, 3, "event report")? else {
        unreachable!()
    };
    let reports = list(m, reports, "report list")?
        .iter()
        .map(|r| {
            let [rptid, values] = list_of(m, r, 2, "report")? else {
                unreachable!()
            };
            Ok((
                id(m, rptid, "RPTID")?,
                list(m, values, "report values")?.to_vec(),
            ))
        })
        .collect::<Result<_, Error>>()?;
    Ok(EventReport {
        dataid: id(m, dataid, "DATAID")?,
        ceid: id(m, ceid, "CEID")?,
        reports,
    })
}

/// S6F11: an event report from the equipment.
pub fn parse_s6f11(m: &Message) -> Result<EventReport, Error> {
    expect(m, 6, 11)?;
    event_report(m)
}

/// S6F12 body: ACKC6.
pub fn s6f12(ackc6: u8) -> Item {
    Item::binary_byte(ackc6)
}

/// S6F15 W: ask for the report of one event, as if it had just happened.
pub fn s6f15(ceid: &Id, formats: &IdFormats) -> Result<Message, Error> {
    Ok(message(6, 15, true, Some(ceid.to_item(formats.ceid)?)))
}

/// S6F16: the event report.
pub fn parse_s6f16(m: &Message) -> Result<EventReport, Error> {
    expect(m, 6, 16)?;
    event_report(m)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::messages::sml;

    #[test]
    fn event_reports() {
        let r = parse_s6f11(&sml(
            r#"S6F11 W <L [3] <U4 1> <U4 1000> <L [2] <L [2] <U4 100> <L [2] <A "LOT-1"> <F4 72.5>>> <L [2] <U4 101> <L [0]>>>>"#,
        ))
        .unwrap();
        assert_eq!(
            (r.dataid.clone(), r.ceid.clone()),
            (Id::from(1u8), Id::from(1000u32))
        );
        assert_eq!(r.reports.len(), 2);
        assert_eq!(
            r.reports[0],
            (Id::from(100u8), vec![Item::ascii("LOT-1"), Item::f4(72.5)])
        );
        // An event with no linked reports.
        assert!(
            parse_s6f11(&sml("S6F11 W <L [3] <U4 1> <U4 7> <L [0]>>"))
                .unwrap()
                .reports
                .is_empty()
        );
        assert!(parse_s6f11(&sml("S6F11 W <L [2] <U4 1> <U4 7>>")).is_err());
        assert!(parse_s6f11(&sml("S6F11 W <L [3] <U4 1> <U4 7> <L [1] <L [1] <U4 1>>>>")).is_err());
        assert!(parse_s6f11(&sml("S6F11 W <L [3] <U4 1> <F4 7> <L [0]>>")).is_err());
        assert_eq!(s6f12(0).to_string(), "<B 0x00>");
    }

    #[test]
    fn request() {
        assert_eq!(
            s6f15(&1000u32.into(), &IdFormats::default())
                .unwrap()
                .to_string(),
            "S6F15 W <U4 1000> ."
        );
        assert!(parse_s6f16(&sml("S6F16 <L [3] <U4 0> <U4 1000> <L [0]>>")).is_ok());
        assert!(matches!(
            parse_s6f16(&sml("S6F0")),
            Err(Error::Aborted { stream: 6 })
        ));
    }
}
