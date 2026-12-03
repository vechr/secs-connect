//! Stream 6: data collection — event reports, annotated reports, individual reports,
//! trace data, spooled data.

use secs2::{Item, Message};

use super::{ack_reply, body, expect, id, list, list_of, message, text};
use crate::Error;
use crate::ack::{Ack, AckKind};
use crate::id::{Id, IdFormats};
use crate::reports::{CollectionEvent, Report};

/// An event report as it arrives (S6F11, S6F16): the reports carry values only, in the order
/// of each report's definition. [`CollectionEvent`] adds the VIDs.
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

/// The samples of a trace, as S6F1 delivers them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraceData {
    /// TRID: the trace, as named in S2F23.
    pub trid: Id,
    /// SMPLN: the number of the (last) sample, from 1.
    pub sample: u64,
    /// STIME: when it was taken, as the equipment writes the time.
    pub time: String,
    /// The values: for each sample of the group, one per SVID of the trace, in order.
    pub values: Vec<Item>,
}

/// S6F1: trace data from the equipment.
pub fn parse_s6f1(m: &Message) -> Result<TraceData, Error> {
    expect(m, 6, 1)?;
    let [trid, smpln, stime, values] = list_of(m, body(m)?, 4, "trace data")? else {
        unreachable!()
    };
    Ok(TraceData {
        trid: id(m, trid, "TRID")?,
        sample: smpln
            .to_u64()
            .ok_or_else(|| super::malformed(m, format!("SMPLN {smpln} is not a number")))?,
        time: text(m, stime, "STIME")?,
        values: list(m, values, "SV list")?.to_vec(),
    })
}

/// S6F2 body: ACKC6.
pub fn s6f2(ackc6: u8) -> Item {
    Item::binary_byte(ackc6)
}

/// S6F5: the equipment asks to send a multi-block message: DATAID and DATALENGTH.
pub fn parse_s6f5(m: &Message) -> Result<(Id, u64), Error> {
    expect(m, 6, 5)?;
    let [dataid, length] = list_of(m, body(m)?, 2, "S6F5 body")? else {
        unreachable!()
    };
    let length = length
        .to_u64()
        .ok_or_else(|| super::malformed(m, format!("DATALENGTH {length} is not a number")))?;
    Ok((id(m, dataid, "DATAID")?, length))
}

/// S6F6 body: GRANT6.
pub fn s6f6(grant6: u8) -> Item {
    Item::binary_byte(grant6)
}

/// An annotated event report (S6F13, S6F18): every value comes with its VID.
fn annotated_report(m: &Message) -> Result<CollectionEvent, Error> {
    let [dataid, ceid, reports] = list_of(m, body(m)?, 3, "event report")? else {
        unreachable!()
    };
    let reports = list(m, reports, "report list")?
        .iter()
        .map(|r| {
            let [rptid, variables] = list_of(m, r, 2, "report")? else {
                unreachable!()
            };
            let (vids, values) = annotated_values(m, variables)?;
            Ok(Report {
                rptid: id(m, rptid, "RPTID")?,
                values,
                vids: Some(vids),
            })
        })
        .collect::<Result<_, Error>>()?;
    Ok(CollectionEvent {
        dataid: id(m, dataid, "DATAID")?,
        ceid: id(m, ceid, "CEID")?,
        reports,
    })
}

/// `<L <L [2] VID V>…>`, split into VIDs and values.
fn annotated_values(m: &Message, item: &Item) -> Result<(Vec<Id>, Vec<Item>), Error> {
    list(m, item, "variable list")?
        .iter()
        .map(|v| {
            let [vid, value] = list_of(m, v, 2, "variable")? else {
                unreachable!()
            };
            Ok((id(m, vid, "VID")?, value.clone()))
        })
        .collect::<Result<Vec<_>, Error>>()
        .map(|pairs| pairs.into_iter().unzip())
}

/// S6F13: an annotated event report from the equipment, its values named by the VIDs it
/// carries.
pub fn parse_s6f13(m: &Message) -> Result<CollectionEvent, Error> {
    expect(m, 6, 13)?;
    annotated_report(m)
}

/// S6F14 body: ACKC6.
pub fn s6f14(ackc6: u8) -> Item {
    Item::binary_byte(ackc6)
}

/// S6F17 W: ask for the annotated report of one event.
pub fn s6f17(ceid: &Id, formats: &IdFormats) -> Result<Message, Error> {
    Ok(message(6, 17, true, Some(ceid.to_item(formats.ceid)?)))
}

/// S6F18: the annotated event report.
pub fn parse_s6f18(m: &Message) -> Result<CollectionEvent, Error> {
    expect(m, 6, 18)?;
    annotated_report(m)
}

/// S6F19 W: ask for the current values of one report.
pub fn s6f19(rptid: &Id, formats: &IdFormats) -> Result<Message, Error> {
    Ok(message(6, 19, true, Some(rptid.to_item(formats.rptid)?)))
}

/// S6F20: the values, in report order.
pub fn parse_s6f20(m: &Message) -> Result<Vec<Item>, Error> {
    expect(m, 6, 20)?;
    Ok(list(m, body(m)?, "value list")?.to_vec())
}

/// S6F21 W: ask for the current values of one report, with their VIDs.
pub fn s6f21(rptid: &Id, formats: &IdFormats) -> Result<Message, Error> {
    Ok(message(6, 21, true, Some(rptid.to_item(formats.rptid)?)))
}

/// S6F22: VID and value pairs.
pub fn parse_s6f22(m: &Message) -> Result<Vec<(Id, Item)>, Error> {
    expect(m, 6, 22)?;
    let (vids, values) = annotated_values(m, body(m)?)?;
    Ok(vids.into_iter().zip(values).collect())
}

/// S6F23 W: request spooled data: transmit it (`purge` false; it then arrives as the
/// spooled primaries, S6F11 and the like) or throw it away (`purge` true). RSDC is `U1`.
pub fn s6f23(purge: bool) -> Message {
    message(6, 23, true, Some(Item::u1(u8::from(purge))))
}

/// S6F24: RSDA.
pub fn parse_s6f24(m: &Message) -> Result<Ack, Error> {
    ack_reply(m, 6, 24, AckKind::Rsda)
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

    #[test]
    fn trace_data() {
        let t = parse_s6f1(&sml(
            r#"S6F1 W <L [4] <U4 5> <U4 3> <A "261203101500"> <L [2] <F4 245.5> <U2 7>>>"#,
        ))
        .unwrap();
        assert_eq!(
            (t.trid, t.sample, t.time.as_str()),
            (Id::from(5u8), 3, "261203101500")
        );
        assert_eq!(t.values, [Item::f4(245.5), Item::u2(7)]);
        assert!(parse_s6f1(&sml(r#"S6F1 W <L [4] <U4 5> <A "x"> <A "t"> <L [0]>>"#)).is_err());
        assert_eq!(s6f2(0).to_string(), "<B 0x00>");
    }

    #[test]
    fn multi_block_inquire() {
        assert_eq!(
            parse_s6f5(&sml("S6F5 W <L [2] <U4 1> <U4 5000>>")).unwrap(),
            (Id::from(1u8), 5000)
        );
        assert_eq!(s6f6(0).to_string(), "<B 0x00>");
    }

    #[test]
    fn annotated_reports() {
        let e = parse_s6f13(&sml(
            r#"S6F13 W <L [3] <U4 1> <U4 2001> <L [1] <L [2] <U4 100> <L [2] <L [2] <U4 1001> <A "LOT-1">> <L [2] <U4 1002> <F4 72.5>>>>>>"#,
        ))
        .unwrap();
        assert_eq!(e.ceid, Id::from(2001u32));
        assert_eq!(e.value(&1002u32.into()), Some(&Item::f4(72.5)));
        assert_eq!(e.reports[0].vids.as_ref().unwrap().len(), 2);
        assert!(
            parse_s6f13(&sml(
                "S6F13 W <L [3] <U4 1> <U4 2> <L [1] <L [2] <U4 1> <L [1] <L [1] <U4 1>>>>>>"
            ))
            .is_err()
        );
        assert_eq!(
            s6f17(&2001u32.into(), &IdFormats::default())
                .unwrap()
                .to_string(),
            "S6F17 W <U4 2001> ."
        );
        assert!(parse_s6f18(&sml("S6F18 <L [3] <U4 0> <U4 2001> <L [0]>>")).is_ok());
    }

    #[test]
    fn individual_reports_and_spooling() {
        assert_eq!(
            s6f19(&100u32.into(), &IdFormats::default())
                .unwrap()
                .to_string(),
            "S6F19 W <U4 100> ."
        );
        assert_eq!(
            parse_s6f20(&sml("S6F20 <L [1] <U1 3>>")).unwrap(),
            [Item::u1(3)]
        );
        assert_eq!(
            s6f21(&100u32.into(), &IdFormats::default())
                .unwrap()
                .to_string(),
            "S6F21 W <U4 100> ."
        );
        assert_eq!(
            parse_s6f22(&sml(r#"S6F22 <L [1] <L [2] <U4 1001> <A "X">>>"#)).unwrap(),
            [(Id::from(1001u32), Item::ascii("X"))]
        );
        assert_eq!(s6f23(false).to_string(), "S6F23 W <U1 0> .");
        assert_eq!(s6f23(true).to_string(), "S6F23 W <U1 1> .");
        assert_eq!(
            parse_s6f24(&sml("S6F24 <B 2>")).unwrap().meaning(),
            "denied: spooled data does not exist"
        );
    }
}
