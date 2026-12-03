//! Stream 2: equipment control — constants, clock, reports, events, remote commands.

use secs2::{Item, Message};

use super::{ack, ack_reply, body, expect, id, id_list, list, list_of, message, text};
use crate::Error;
use crate::ack::{Ack, AckKind};
use crate::id::{Id, IdFormats};
use crate::reports::{EventLink, ReportDefinition};

/// One entry of the equipment constant namelist (S2F30).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConstantName {
    /// ECID.
    pub ecid: Id,
    /// ECNAME.
    pub name: String,
    /// ECMIN, in the constant's own format.
    pub min: Item,
    /// ECMAX.
    pub max: Item,
    /// ECDEF, the default.
    pub default: Item,
    /// UNITS.
    pub units: String,
}

/// The reply to a host command (S2F42).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostCommandReply {
    /// HCACK. HCACK 3 comes with the parameters that were wrong.
    pub hcack: Ack,
    /// CPNAME and CPACK for each parameter the equipment objects to.
    pub parameters: Vec<(Item, Ack)>,
}

/// S2F13 W: equipment constant values; no ECIDs asks for all of them.
pub fn s2f13(ecids: &[Id], formats: &IdFormats) -> Result<Message, Error> {
    Ok(message(2, 13, true, Some(id_list(ecids, formats.ecid)?)))
}

/// S2F14: the constant values, in request order.
pub fn parse_s2f14(m: &Message) -> Result<Vec<Item>, Error> {
    expect(m, 2, 14)?;
    Ok(list(m, body(m)?, "ECV list")?.to_vec())
}

/// S2F15 W: new equipment constant values.
pub fn s2f15(values: &[(Id, Item)], formats: &IdFormats) -> Result<Message, Error> {
    let pairs = values
        .iter()
        .map(|(ecid, value)| Ok(Item::list([ecid.to_item(formats.ecid)?, value.clone()])))
        .collect::<Result<Vec<_>, Error>>()?;
    Ok(message(2, 15, true, Some(Item::List(pairs))))
}

/// S2F16: EAC.
pub fn parse_s2f16(m: &Message) -> Result<Ack, Error> {
    ack_reply(m, 2, 16, AckKind::Eac)
}

/// S2F17 W: date and time request.
pub fn s2f17() -> Message {
    message(2, 17, true, None)
}

/// S2F18: TIME, `YYMMDDhhmmss` or `YYYYMMDDhhmmsscc` depending on the equipment's
/// TimeFormat constant.
pub fn parse_s2f18(m: &Message) -> Result<String, Error> {
    expect(m, 2, 18)?;
    text(m, body(m)?, "TIME")
}

/// S2F29 W: equipment constant namelist; no ECIDs asks for all of them.
pub fn s2f29(ecids: &[Id], formats: &IdFormats) -> Result<Message, Error> {
    Ok(message(2, 29, true, Some(id_list(ecids, formats.ecid)?)))
}

/// S2F30: ECID, ECNAME, ECMIN, ECMAX, ECDEF, UNITS for each constant.
pub fn parse_s2f30(m: &Message) -> Result<Vec<ConstantName>, Error> {
    expect(m, 2, 30)?;
    list(m, body(m)?, "EC namelist")?
        .iter()
        .map(|entry| {
            let [ecid, name, min, max, default, units] = list_of(m, entry, 6, "EC namelist entry")?
            else {
                unreachable!()
            };
            Ok(ConstantName {
                ecid: id(m, ecid, "ECID")?,
                name: text(m, name, "ECNAME")?,
                min: min.clone(),
                max: max.clone(),
                default: default.clone(),
                units: text(m, units, "UNITS")?,
            })
        })
        .collect()
}

/// S2F31 W: set the equipment's date and time.
pub fn s2f31(time: &str) -> Message {
    message(2, 31, true, Some(Item::ascii(time)))
}

/// S2F32: TIACK.
pub fn parse_s2f32(m: &Message) -> Result<Ack, Error> {
    ack_reply(m, 2, 32, AckKind::Tiack)
}

/// S2F33 W: define reports. No definitions deletes every report and its links; a definition
/// with no VIDs deletes that report.
pub fn s2f33(
    dataid: &Id,
    reports: &[ReportDefinition],
    formats: &IdFormats,
) -> Result<Message, Error> {
    let reports = reports
        .iter()
        .map(|r| {
            Ok(Item::list([
                r.rptid.to_item(formats.rptid)?,
                id_list(&r.vids, formats.vid)?,
            ]))
        })
        .collect::<Result<Vec<_>, Error>>()?;
    Ok(message(
        2,
        33,
        true,
        Some(Item::list([
            dataid.to_item(formats.dataid)?,
            Item::List(reports),
        ])),
    ))
}

/// S2F34: DRACK.
pub fn parse_s2f34(m: &Message) -> Result<Ack, Error> {
    ack_reply(m, 2, 34, AckKind::Drack)
}

/// S2F35 W: link reports to collection events. A link with no RPTIDs unlinks the event.
pub fn s2f35(dataid: &Id, links: &[EventLink], formats: &IdFormats) -> Result<Message, Error> {
    let links = links
        .iter()
        .map(|l| {
            Ok(Item::list([
                l.ceid.to_item(formats.ceid)?,
                id_list(&l.rptids, formats.rptid)?,
            ]))
        })
        .collect::<Result<Vec<_>, Error>>()?;
    Ok(message(
        2,
        35,
        true,
        Some(Item::list([
            dataid.to_item(formats.dataid)?,
            Item::List(links),
        ])),
    ))
}

/// S2F36: LRACK.
pub fn parse_s2f36(m: &Message) -> Result<Ack, Error> {
    ack_reply(m, 2, 36, AckKind::Lrack)
}

/// S2F37 W: enable or disable event reports. No CEIDs means every event.
pub fn s2f37(enable: bool, ceids: &[Id], formats: &IdFormats) -> Result<Message, Error> {
    Ok(message(
        2,
        37,
        true,
        Some(Item::list([
            Item::boolean(enable),
            id_list(ceids, formats.ceid)?,
        ])),
    ))
}

/// S2F38: ERACK.
pub fn parse_s2f38(m: &Message) -> Result<Ack, Error> {
    ack_reply(m, 2, 38, AckKind::Erack)
}

/// S2F41 W: host command `RCMD` with named parameters.
///
/// RCMD and CPNAME are usually `A`; pass another item for equipment that numbers them.
pub fn s2f41(rcmd: impl Into<Item>, parameters: &[(Item, Item)]) -> Message {
    let parameters = parameters
        .iter()
        .map(|(name, value)| Item::list([name.clone(), value.clone()]))
        .collect();
    message(
        2,
        41,
        true,
        Some(Item::list([rcmd.into(), Item::List(parameters)])),
    )
}

/// S2F42: HCACK and the objections to parameters.
pub fn parse_s2f42(m: &Message) -> Result<HostCommandReply, Error> {
    expect(m, 2, 42)?;
    let [hcack, parameters] = list_of(m, body(m)?, 2, "S2F42 body")? else {
        unreachable!()
    };
    let parameters = list(m, parameters, "CPACK list")?
        .iter()
        .map(|p| {
            let [name, code] = list_of(m, p, 2, "CPACK entry")? else {
                unreachable!()
            };
            Ok((name.clone(), ack(m, code, AckKind::Cpack)?))
        })
        .collect::<Result<_, Error>>()?;
    Ok(HostCommandReply {
        hcack: ack(m, hcack, AckKind::Hcack)?,
        parameters,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::id::IdFormat;
    use crate::messages::sml;

    fn f() -> IdFormats {
        IdFormats::default()
    }

    #[test]
    fn constants() {
        assert_eq!(
            s2f13(&[1u8.into()], &f()).unwrap().to_string(),
            "S2F13 W <L [1] <U4 1>> ."
        );
        assert_eq!(
            parse_s2f14(&sml("S2F14 <L [1] <F4 1.5>>")).unwrap(),
            vec![Item::f4(1.5)]
        );
        let set = s2f15(&[(10u8.into(), Item::u2(5))], &f()).unwrap();
        assert_eq!(set.to_string(), "S2F15 W <L [1] <L [2] <U4 10> <U2 5>>> .");
        assert_eq!(
            parse_s2f16(&sml("S2F16 <B 3>")).unwrap().meaning(),
            "denied: at least one constant out of range"
        );
        let names = parse_s2f30(&sml(
            r#"S2F30 <L [1] <L [6] <U1 1> <A "Timeout"> <I8 10> <I8 120> <I8 10> <A "sec">>>"#,
        ))
        .unwrap();
        assert_eq!(names[0].max, Item::i8(120));
        assert_eq!(names[0].units, "sec");
        assert!(
            parse_s2f30(&sml(
                r#"S2F30 <L [1] <L [5] <U1 1> <A "x"> <I8 1> <I8 1> <I8 1>>>"#
            ))
            .is_err()
        );
    }

    #[test]
    fn clock() {
        assert_eq!(s2f17().to_string(), "S2F17 W .");
        assert_eq!(
            parse_s2f18(&sml(r#"S2F18 <A "2026120215304500">"#)).unwrap(),
            "2026120215304500"
        );
        assert_eq!(
            s2f31("261202153045").to_string(),
            r#"S2F31 W <A "261202153045"> ."#
        );
        assert!(parse_s2f32(&sml("S2F32 <B 0>")).unwrap().is_ok());
    }

    #[test]
    fn define_report_bytes_match_the_standard_shape() {
        let reports = [ReportDefinition::new(100u32, [1001u32, 1002u32])];
        let m = s2f33(&1u32.into(), &reports, &f()).unwrap();
        assert_eq!(
            m.to_string(),
            "S2F33 W <L [2] <U4 1> <L [1] <L [2] <U4 100> <L [2] <U4 1001> <U4 1002>>>>> ."
        );
        let delete_all = s2f33(&0u32.into(), &[], &f()).unwrap();
        assert_eq!(delete_all.to_string(), "S2F33 W <L [2] <U4 0> <L [0]>> .");
        let u2 = IdFormats {
            rptid: IdFormat::U2,
            vid: IdFormat::A,
            ..f()
        };
        let m = s2f33(&1u32.into(), &[ReportDefinition::new(5u32, ["Temp"])], &u2).unwrap();
        assert_eq!(
            m.to_string(),
            r#"S2F33 W <L [2] <U4 1> <L [1] <L [2] <U2 5> <L [1] <A "Temp">>>>> ."#
        );
        assert_eq!(parse_s2f34(&sml("S2F34 <B 4>")).unwrap().code, 4);
    }

    #[test]
    fn link_and_enable() {
        let m = s2f35(&1u32.into(), &[EventLink::new(1000u32, [100u32])], &f()).unwrap();
        assert_eq!(
            m.to_string(),
            "S2F35 W <L [2] <U4 1> <L [1] <L [2] <U4 1000> <L [1] <U4 100>>>>> ."
        );
        assert_eq!(
            parse_s2f36(&sml("S2F36 <B 0>")).unwrap().kind,
            AckKind::Lrack
        );
        assert_eq!(
            s2f37(false, &[], &f()).unwrap().to_string(),
            "S2F37 W <L [2] <BOOLEAN FALSE> <L [0]>> ."
        );
        assert_eq!(
            s2f37(true, &[1000u32.into()], &f()).unwrap().to_string(),
            "S2F37 W <L [2] <BOOLEAN TRUE> <L [1] <U4 1000>>> ."
        );
        assert_eq!(
            parse_s2f38(&sml("S2F38 <B 1>")).unwrap().meaning(),
            "denied: at least one CEID does not exist"
        );
    }

    #[test]
    fn host_command() {
        let m = s2f41("START", &[(Item::ascii("LOTID"), Item::ascii("LOT-1"))]);
        assert_eq!(
            m.to_string(),
            r#"S2F41 W <L [2] <A "START"> <L [1] <L [2] <A "LOTID"> <A "LOT-1">>>> ."#
        );
        let r = parse_s2f42(&sml("S2F42 <L [2] <B 0> <L [0]>>")).unwrap();
        assert!(r.hcack.is_ok() && r.parameters.is_empty());
        let r = parse_s2f42(&sml(
            r#"S2F42 <L [2] <B 3> <L [1] <L [2] <A "LOTID"> <B 2>>>>"#,
        ))
        .unwrap();
        assert_eq!(r.hcack.code, 3);
        assert_eq!(
            r.parameters,
            vec![(
                Item::ascii("LOTID"),
                Ack {
                    kind: AckKind::Cpack,
                    code: 2
                }
            )]
        );
        assert!(parse_s2f42(&sml("S2F42 <B 0>")).is_err());
        assert!(parse_s2f42(&sml(r#"S2F42 <L [2] <B 3> <L [1] <A "x">>>"#)).is_err());
    }
}
