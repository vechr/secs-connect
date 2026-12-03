//! Stream 2: equipment control — constants, clock, reports, events, remote commands.

use std::time::Duration;

use secs2::{Item, Message};

use super::{
    ack, ack_reply, body, byte, bytes, expect, id, id_list, list, list_of, malformed, message, text,
};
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
    command_reply(m)
}

/// The body of S2F42 and S2F50.
fn command_reply(m: &Message) -> Result<HostCommandReply, Error> {
    let [hcack, parameters] = list_of(m, body(m)?, 2, "host command reply")? else {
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

/// S2F18 body: the host's TIME, answering the equipment's S2F17 (E30 clock).
pub fn s2f18(time: &str) -> Item {
    Item::ascii(time)
}

/// S2F21 W: remote command, the older form without parameters.
pub fn s2f21(rcmd: impl Into<Item>) -> Message {
    message(2, 21, true, Some(rcmd.into()))
}

/// S2F22: CMDA.
pub fn parse_s2f22(m: &Message) -> Result<Ack, Error> {
    ack_reply(m, 2, 22, AckKind::Cmda)
}

/// A trace (S2F23): sample status variables every `period`, `total_samples` times, and
/// report them `group_size` samples at a time (S6F1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraceRequest {
    /// TRID: names the trace; S6F1 carries it back.
    pub trid: Id,
    /// DSPER: the sample period.
    pub period: Duration,
    /// TOTSMP: how many samples in all. 0 stops the trace.
    pub total_samples: u32,
    /// REPGSZ: samples per S6F1. With more than 1, an S6F1 carries the values of every
    /// sample of the group, one sample after another.
    pub group_size: u32,
    /// The status variables sampled.
    pub svids: Vec<Id>,
}

/// DSPER for `period`: `hhmmss`, or `hhmmsscc` when the period has hundredths of a second.
///
/// ```
/// use std::time::Duration;
/// use secs_gem::messages::s2::dsper;
///
/// assert_eq!(dsper(Duration::from_secs(90)), "000130");
/// assert_eq!(dsper(Duration::from_millis(500)), "00000050");
/// ```
pub fn dsper(period: Duration) -> String {
    let secs = period.as_secs();
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    let cc = period.subsec_millis() / 10;
    if cc == 0 {
        format!("{h:02}{m:02}{s:02}")
    } else {
        format!("{h:02}{m:02}{s:02}{cc:02}")
    }
}

/// S2F23 W: trace initialize. TOTSMP and REPGSZ are sent as `U4`.
pub fn s2f23(trace: &TraceRequest, formats: &IdFormats) -> Result<Message, Error> {
    Ok(message(
        2,
        23,
        true,
        Some(Item::list([
            trace.trid.to_item(formats.trid)?,
            Item::ascii(dsper(trace.period)),
            Item::u4(trace.total_samples),
            Item::u4(trace.group_size),
            id_list(&trace.svids, formats.vid)?,
        ])),
    ))
}

/// S2F24: TIAACK.
pub fn parse_s2f24(m: &Message) -> Result<Ack, Error> {
    ack_reply(m, 2, 24, AckKind::Tiaack)
}

/// S2F25 W: loopback diagnostic; the equipment sends the bytes back.
pub fn s2f25(bytes: &[u8]) -> Message {
    message(2, 25, true, Some(Item::binary(bytes.to_vec())))
}

/// S2F26: the bytes sent back.
pub fn parse_s2f26(m: &Message) -> Result<Vec<u8>, Error> {
    expect(m, 2, 26)?;
    match body(m)? {
        Item::Binary(b) => Ok(b.clone()),
        other => Err(malformed(m, format!("ABS is {}, not B", other.format()))),
    }
}

/// S2F39 W: multi-block inquire, before a stream 2 message of `length` bytes.
/// DATALENGTH is sent as `U4`.
pub fn s2f39(dataid: &Id, length: u32, formats: &IdFormats) -> Result<Message, Error> {
    Ok(message(
        2,
        39,
        true,
        Some(Item::list([
            dataid.to_item(formats.dataid)?,
            Item::u4(length),
        ])),
    ))
}

/// S2F40: GRANT.
pub fn parse_s2f40(m: &Message) -> Result<Ack, Error> {
    ack_reply(m, 2, 40, AckKind::Grant)
}

/// One stream of a reset spooling reply (S2F44) that the equipment objects to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamAck {
    /// STRID.
    pub stream: u8,
    /// STRACK: why.
    pub strack: Ack,
    /// FCNID: the functions concerned.
    pub functions: Vec<u8>,
}

/// The reply to a reset spooling request (S2F44).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpoolResetReply {
    /// RSPACK.
    pub rspack: Ack,
    /// The streams objected to, when RSPACK is 1.
    pub streams: Vec<StreamAck>,
}

/// S2F43 W: reset spooling: spool exactly these streams, and in each the functions listed
/// (none: every function of the stream). No streams turns spooling off. STRID and FCNID
/// are `U1`.
pub fn s2f43(streams: &[(u8, Vec<u8>)]) -> Message {
    let streams = streams
        .iter()
        .map(|(stream, functions)| {
            Item::list([
                Item::u1(*stream),
                Item::List(functions.iter().map(|&f| Item::u1(f)).collect()),
            ])
        })
        .collect();
    message(2, 43, true, Some(Item::List(streams)))
}

/// S2F44: RSPACK and the streams objected to.
pub fn parse_s2f44(m: &Message) -> Result<SpoolResetReply, Error> {
    expect(m, 2, 44)?;
    let [rspack, streams] = list_of(m, body(m)?, 2, "S2F44 body")? else {
        unreachable!()
    };
    let streams = list(m, streams, "STRACK list")?
        .iter()
        .map(|s| {
            let [stream, strack, functions] = list_of(m, s, 3, "STRACK entry")? else {
                unreachable!()
            };
            Ok(StreamAck {
                stream: byte(m, stream, "STRID")?,
                strack: ack(m, strack, AckKind::Strack)?,
                functions: bytes(m, functions, "FCNID list")?,
            })
        })
        .collect::<Result<_, Error>>()?;
    Ok(SpoolResetReply {
        rspack: ack(m, rspack, AckKind::Rspack)?,
        streams,
    })
}

/// One limit of a variable to define (S2F45).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LimitDefinition {
    /// LIMITID.
    pub limitid: u8,
    /// UPPERDB and LOWERDB, the deadband, in the variable's format; `None` deletes the
    /// limit.
    pub deadband: Option<(Item, Item)>,
}

/// The limits of one variable to define (S2F45). No limits deletes all of the variable's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VariableLimits {
    /// VID.
    pub vid: Id,
    /// Its limits.
    pub limits: Vec<LimitDefinition>,
}

/// One variable of a limit attribute reply (S2F46) that the equipment objects to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VariableLimitAck {
    /// VID.
    pub vid: Id,
    /// LVACK: why.
    pub lvack: Ack,
    /// LIMITID and LIMITACK, when the objection is about one limit.
    pub limit: Option<(u8, Ack)>,
}

/// The reply to a limit attribute definition (S2F46).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VariableLimitsReply {
    /// VLAACK.
    pub vlaack: Ack,
    /// The variables objected to.
    pub variables: Vec<VariableLimitAck>,
}

/// S2F45 W: define variable limit attributes. LIMITID is `B`.
pub fn s2f45(
    dataid: &Id,
    variables: &[VariableLimits],
    formats: &IdFormats,
) -> Result<Message, Error> {
    let variables = variables
        .iter()
        .map(|v| {
            let limits = v
                .limits
                .iter()
                .map(|l| {
                    let deadband = match &l.deadband {
                        Some((upper, lower)) => Item::list([upper.clone(), lower.clone()]),
                        None => Item::empty_list(),
                    };
                    Item::list([Item::binary_byte(l.limitid), deadband])
                })
                .collect();
            Ok(Item::list([
                v.vid.to_item(formats.vid)?,
                Item::List(limits),
            ]))
        })
        .collect::<Result<Vec<_>, Error>>()?;
    Ok(message(
        2,
        45,
        true,
        Some(Item::list([
            dataid.to_item(formats.dataid)?,
            Item::List(variables),
        ])),
    ))
}

/// S2F46: VLAACK and the variables objected to.
pub fn parse_s2f46(m: &Message) -> Result<VariableLimitsReply, Error> {
    expect(m, 2, 46)?;
    let [vlaack, variables] = list_of(m, body(m)?, 2, "S2F46 body")? else {
        unreachable!()
    };
    let variables = list(m, variables, "LVACK list")?
        .iter()
        .map(|v| {
            let [vid, lvack, limit] = list_of(m, v, 3, "LVACK entry")? else {
                unreachable!()
            };
            let limit = match list(m, limit, "LIMITACK")? {
                [] => None,
                [limitid, limitack] => Some((
                    byte(m, limitid, "LIMITID")?,
                    ack(m, limitack, AckKind::Limitack)?,
                )),
                other => {
                    return Err(malformed(
                        m,
                        format!("LIMITACK has {} elements, not 0 or 2", other.len()),
                    ));
                }
            };
            Ok(VariableLimitAck {
                vid: id(m, vid, "VID")?,
                lvack: ack(m, lvack, AckKind::Lvack)?,
                limit,
            })
        })
        .collect::<Result<_, Error>>()?;
    Ok(VariableLimitsReply {
        vlaack: ack(m, vlaack, AckKind::Vlaack)?,
        variables,
    })
}

/// A limit as the equipment reports it (S2F48).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limit {
    /// LIMITID.
    pub limitid: u8,
    /// UPPERDB.
    pub upper: Item,
    /// LOWERDB.
    pub lower: Item,
}

/// The limit attributes of a variable that has limits (S2F48).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LimitAttributes {
    /// UNITS.
    pub units: String,
    /// LIMITMIN: the lowest a deadband may go.
    pub min: Item,
    /// LIMITMAX: the highest a deadband may go.
    pub max: Item,
    /// The limits defined.
    pub limits: Vec<Limit>,
}

/// S2F47 W: variable limit attribute request; no VIDs asks for every variable with limits.
pub fn s2f47(vids: &[Id], formats: &IdFormats) -> Result<Message, Error> {
    Ok(message(2, 47, true, Some(id_list(vids, formats.vid)?)))
}

/// S2F48: each variable with its limit attributes, `None` for one without limits.
pub fn parse_s2f48(m: &Message) -> Result<Vec<(Id, Option<LimitAttributes>)>, Error> {
    expect(m, 2, 48)?;
    list(m, body(m)?, "variable list")?
        .iter()
        .map(|v| {
            let [vid, attributes] = list_of(m, v, 2, "variable")? else {
                unreachable!()
            };
            let attributes = match list(m, attributes, "limit attributes")? {
                [] => None,
                [units, min, max, limits] => {
                    let limits = list(m, limits, "limit list")?
                        .iter()
                        .map(|l| {
                            let [limitid, upper, lower] = list_of(m, l, 3, "limit")? else {
                                unreachable!()
                            };
                            Ok(Limit {
                                limitid: byte(m, limitid, "LIMITID")?,
                                upper: upper.clone(),
                                lower: lower.clone(),
                            })
                        })
                        .collect::<Result<_, Error>>()?;
                    Some(LimitAttributes {
                        units: text(m, units, "UNITS")?,
                        min: min.clone(),
                        max: max.clone(),
                        limits,
                    })
                }
                other => {
                    return Err(malformed(
                        m,
                        format!("limit attributes have {} elements, not 0 or 4", other.len()),
                    ));
                }
            };
            Ok((id(m, vid, "VID")?, attributes))
        })
        .collect()
}

/// S2F49 W: enhanced remote command, addressed to OBJSPEC (empty: the equipment itself).
/// Parameter values may be lists, for nested parameters.
pub fn s2f49(
    dataid: &Id,
    objspec: &str,
    rcmd: impl Into<Item>,
    parameters: &[(Item, Item)],
    formats: &IdFormats,
) -> Result<Message, Error> {
    let parameters = parameters
        .iter()
        .map(|(name, value)| Item::list([name.clone(), value.clone()]))
        .collect();
    Ok(message(
        2,
        49,
        true,
        Some(Item::list([
            dataid.to_item(formats.dataid)?,
            Item::ascii(objspec),
            rcmd.into(),
            Item::List(parameters),
        ])),
    ))
}

/// S2F50: HCACK and the objections to parameters.
pub fn parse_s2f50(m: &Message) -> Result<HostCommandReply, Error> {
    expect(m, 2, 50)?;
    command_reply(m)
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

    #[test]
    fn remote_commands() {
        assert_eq!(
            s2f21(Item::ascii("START")).to_string(),
            r#"S2F21 W <A "START"> ."#
        );
        assert_eq!(
            parse_s2f22(&sml("S2F22 <B 2>")).unwrap().meaning(),
            "cannot perform now"
        );
        let m = s2f49(
            &1u32.into(),
            "PM1",
            Item::ascii("PP-SELECT"),
            &[(Item::ascii("PPID"), Item::ascii("R1"))],
            &f(),
        )
        .unwrap();
        assert_eq!(
            m.to_string(),
            r#"S2F49 W <L [4] <U4 1> <A "PM1"> <A "PP-SELECT"> <L [1] <L [2] <A "PPID"> <A "R1">>>> ."#
        );
        let r = parse_s2f50(&sml(
            r#"S2F50 <L [2] <B 3> <L [1] <L [2] <A "PPID"> <B 2>>>>"#,
        ))
        .unwrap();
        assert_eq!(r.hcack.code, 3);
        assert_eq!(
            r.parameters[0].1.meaning(),
            "illegal value for the parameter"
        );
        assert!(matches!(
            parse_s2f50(&sml("S2F42 <L [2] <B 0> <L [0]>>")),
            Err(Error::UnexpectedReply { .. })
        ));
    }

    #[test]
    fn traces() {
        assert_eq!(dsper(Duration::from_secs(3 * 3600 + 25 * 60 + 7)), "032507");
        assert_eq!(dsper(Duration::from_millis(1250)), "00000125");
        assert_eq!(dsper(Duration::ZERO), "000000");
        let trace = TraceRequest {
            trid: 5u32.into(),
            period: Duration::from_secs(2),
            total_samples: 10,
            group_size: 2,
            svids: vec![1001u32.into(), 1002u32.into()],
        };
        let formats = IdFormats {
            trid: IdFormat::A,
            ..f()
        };
        assert_eq!(
            s2f23(&trace, &formats).unwrap().to_string(),
            r#"S2F23 W <L [5] <A "5"> <A "000002"> <U4 10> <U4 2> <L [2] <U4 1001> <U4 1002>>> ."#
        );
        assert_eq!(
            parse_s2f24(&sml("S2F24 <B 4>")).unwrap().meaning(),
            "unknown SVID"
        );
    }

    #[test]
    fn loopback_and_multi_block_inquire() {
        assert_eq!(s2f25(&[0, 255]).to_string(), "S2F25 W <B 0x00 0xFF> .");
        assert_eq!(parse_s2f26(&sml("S2F26 <B 1 2>")).unwrap(), [1, 2]);
        assert!(parse_s2f26(&sml(r#"S2F26 <A "x">"#)).is_err());
        assert_eq!(
            s2f39(&7u32.into(), 1000, &f()).unwrap().to_string(),
            "S2F39 W <L [2] <U4 7> <U4 1000>> ."
        );
        assert_eq!(
            parse_s2f40(&sml("S2F40 <B 1>")).unwrap().meaning(),
            "busy, try again"
        );
    }

    #[test]
    fn spooling() {
        assert_eq!(
            s2f43(&[(5, vec![]), (6, vec![11, 13])]).to_string(),
            "S2F43 W <L [2] <L [2] <U1 5> <L [0]>> <L [2] <U1 6> <L [2] <U1 11> <U1 13>>>> ."
        );
        assert_eq!(s2f43(&[]).to_string(), "S2F43 W <L [0]> .");
        let ok = parse_s2f44(&sml("S2F44 <L [2] <B 0> <L [0]>>")).unwrap();
        assert!(ok.rspack.is_ok() && ok.streams.is_empty());
        let refused = parse_s2f44(&sml(
            "S2F44 <L [2] <B 1> <L [1] <L [3] <U1 1> <B 1> <U1 1 3>>>>",
        ))
        .unwrap();
        assert_eq!(
            refused.streams,
            [StreamAck {
                stream: 1,
                strack: Ack {
                    kind: AckKind::Strack,
                    code: 1
                },
                functions: vec![1, 3],
            }]
        );
        assert!(parse_s2f44(&sml("S2F44 <L [2] <B 1> <L [1] <L [2] <U1 1> <B 1>>>>")).is_err());
    }

    #[test]
    fn variable_limits() {
        let define = s2f45(
            &1u32.into(),
            &[
                VariableLimits {
                    vid: 9u32.into(),
                    limits: vec![
                        LimitDefinition {
                            limitid: 1,
                            deadband: Some((Item::f4(80.0), Item::f4(75.0))),
                        },
                        LimitDefinition {
                            limitid: 2,
                            deadband: None,
                        },
                    ],
                },
                VariableLimits {
                    vid: 10u32.into(),
                    limits: vec![],
                },
            ],
            &f(),
        )
        .unwrap();
        assert_eq!(
            define.to_string(),
            "S2F45 W <L [2] <U4 1> <L [2] <L [2] <U4 9> <L [2] <L [2] <B 0x01> <L [2] <F4 80.0> <F4 75.0>>> <L [2] <B 0x02> <L [0]>>>> <L [2] <U4 10> <L [0]>>>> ."
        );
        let reply = parse_s2f46(&sml(
            "S2F46 <L [2] <B 1> <L [2] <L [3] <U4 9> <B 4> <L [2] <B 1> <B 5>>> <L [3] <U4 10> <B 1> <L [0]>>>>",
        ))
        .unwrap();
        assert_eq!(reply.vlaack.meaning(), "limit attribute definition error");
        assert_eq!(
            reply.variables[0].limit.unwrap().1.meaning(),
            "UPPERDB below LOWERDB"
        );
        assert_eq!(
            reply.variables[1].lvack.meaning(),
            "variable does not exist"
        );
        assert_eq!(reply.variables[1].limit, None);
        assert!(
            parse_s2f46(&sml(
                "S2F46 <L [2] <B 1> <L [1] <L [3] <U4 9> <B 4> <L [1] <B 1>>>>>"
            ))
            .is_err()
        );

        assert_eq!(s2f47(&[], &f()).unwrap().to_string(), "S2F47 W <L [0]> .");
        let attributes = parse_s2f48(&sml(
            r#"S2F48 <L [2] <L [2] <U4 9> <L [4] <A "C"> <F4 0> <F4 300> <L [1] <L [3] <B 1> <F4 80> <F4 75>>>>> <L [2] <U4 10> <L [0]>>>"#,
        ))
        .unwrap();
        let (vid, Some(a)) = &attributes[0] else {
            panic!("limits")
        };
        assert_eq!(
            (vid, a.units.as_str(), &a.max),
            (&Id::from(9u32), "C", &Item::f4(300.0))
        );
        assert_eq!(
            a.limits[0],
            Limit {
                limitid: 1,
                upper: Item::f4(80.0),
                lower: Item::f4(75.0)
            }
        );
        assert_eq!(attributes[1], (Id::from(10u32), None));
        assert!(parse_s2f48(&sml("S2F48 <L [1] <L [2] <U4 9> <L [1] <A \"C\">>>>")).is_err());
    }

    #[test]
    fn host_time() {
        assert_eq!(
            s2f18("2026120310190653").to_string(),
            r#"<A "2026120310190653">"#
        );
    }
}
