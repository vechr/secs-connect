//! Stream 1: equipment status.

use secs2::{Item, Message};

use super::{
    ack, ack_reply, body, expect, id, id_list, ids, list, list_of, malformed, message, text,
};
use crate::Error;
use crate::ack::{Ack, AckKind};
use crate::id::{Id, IdFormats};

/// MDLN and SOFTREV: what the equipment says it is.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OnlineData {
    /// Equipment model type.
    pub mdln: String,
    /// Software revision.
    pub softrev: String,
}

/// One entry of a status or data variable namelist (S1F12, S1F22).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VariableName {
    /// SVID or VID.
    pub id: Id,
    /// SVNAME / DVVALNAME.
    pub name: String,
    /// UNITS.
    pub units: String,
}

/// One entry of a collection event namelist (S1F24).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventName {
    /// CEID.
    pub ceid: Id,
    /// CENAME.
    pub name: String,
    /// The VIDs the event can report.
    pub vids: Vec<Id>,
}

/// S1F1 W: are you there.
pub fn s1f1() -> Message {
    message(1, 1, true, None)
}

/// S1F2: MDLN and SOFTREV. An empty list (what a host sends) reads as empty strings.
pub fn parse_s1f2(m: &Message) -> Result<OnlineData, Error> {
    expect(m, 1, 2)?;
    online_data(m, body(m)?)
}

fn online_data(m: &Message, item: &Item) -> Result<OnlineData, Error> {
    match list(m, item, "S1F2 body")? {
        [] => Ok(OnlineData::default()),
        [mdln, softrev] => Ok(OnlineData {
            mdln: text(m, mdln, "MDLN")?,
            softrev: text(m, softrev, "SOFTREV")?,
        }),
        other => Err(malformed(
            m,
            format!("MDLN/SOFTREV list has {} elements", other.len()),
        )),
    }
}

/// S1F3 W: selected status variable values; no SVIDs asks for all of them.
pub fn s1f3(svids: &[Id], formats: &IdFormats) -> Result<Message, Error> {
    Ok(message(1, 3, true, Some(id_list(svids, formats.vid)?)))
}

/// S1F4: the status variable values, in request order.
pub fn parse_s1f4(m: &Message) -> Result<Vec<Item>, Error> {
    expect(m, 1, 4)?;
    Ok(list(m, body(m)?, "SV list")?.to_vec())
}

/// S1F11 W: status variable namelist; no SVIDs asks for all of them.
pub fn s1f11(svids: &[Id], formats: &IdFormats) -> Result<Message, Error> {
    Ok(message(1, 11, true, Some(id_list(svids, formats.vid)?)))
}

/// S1F12: SVID, SVNAME, UNITS for each status variable.
pub fn parse_s1f12(m: &Message) -> Result<Vec<VariableName>, Error> {
    expect(m, 1, 12)?;
    variable_names(m)
}

fn variable_names(m: &Message) -> Result<Vec<VariableName>, Error> {
    list(m, body(m)?, "namelist")?
        .iter()
        .map(|entry| {
            let [id_item, name, units] = list_of(m, entry, 3, "namelist entry")? else {
                unreachable!()
            };
            Ok(VariableName {
                id: id(m, id_item, "VID")?,
                name: text(m, name, "name")?,
                units: text(m, units, "UNITS")?,
            })
        })
        .collect()
}

/// S1F13 W: establish communications, from the host: an empty list.
pub fn s1f13() -> Message {
    message(1, 13, true, Some(Item::empty_list()))
}

/// S1F14: COMMACK and, from equipment, its MDLN/SOFTREV.
pub fn parse_s1f14(m: &Message) -> Result<(Ack, OnlineData), Error> {
    expect(m, 1, 14)?;
    let [commack, data] = list_of(m, body(m)?, 2, "S1F14 body")? else {
        unreachable!()
    };
    Ok((ack(m, commack, AckKind::Commack)?, online_data(m, data)?))
}

/// S1F14 from the host, answering the equipment's S1F13: COMMACK and an empty list.
pub fn s1f14(commack: u8) -> Item {
    Item::list([Item::binary_byte(commack), Item::empty_list()])
}

/// S1F15 W: request offline.
pub fn s1f15() -> Message {
    message(1, 15, true, None)
}

/// S1F16: OFLACK.
pub fn parse_s1f16(m: &Message) -> Result<Ack, Error> {
    ack_reply(m, 1, 16, AckKind::Oflack)
}

/// S1F17 W: request online.
pub fn s1f17() -> Message {
    message(1, 17, true, None)
}

/// S1F18: ONLACK.
pub fn parse_s1f18(m: &Message) -> Result<Ack, Error> {
    ack_reply(m, 1, 18, AckKind::Onlack)
}

/// S1F21 W: data variable namelist; no VIDs asks for all of them.
pub fn s1f21(vids: &[Id], formats: &IdFormats) -> Result<Message, Error> {
    Ok(message(1, 21, true, Some(id_list(vids, formats.vid)?)))
}

/// S1F22: VID, DVVALNAME, UNITS for each data variable.
pub fn parse_s1f22(m: &Message) -> Result<Vec<VariableName>, Error> {
    expect(m, 1, 22)?;
    variable_names(m)
}

/// S1F23 W: collection event namelist; no CEIDs asks for all of them.
pub fn s1f23(ceids: &[Id], formats: &IdFormats) -> Result<Message, Error> {
    Ok(message(1, 23, true, Some(id_list(ceids, formats.ceid)?)))
}

/// S1F24: CEID, CENAME and the VIDs of each collection event.
pub fn parse_s1f24(m: &Message) -> Result<Vec<EventName>, Error> {
    expect(m, 1, 24)?;
    list(m, body(m)?, "event namelist")?
        .iter()
        .map(|entry| {
            let [ceid, name, vids] = list_of(m, entry, 3, "event namelist entry")? else {
                unreachable!()
            };
            Ok(EventName {
                ceid: id(m, ceid, "CEID")?,
                name: text(m, name, "CENAME")?,
                vids: ids(m, vids, "VID list")?,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::id::IdFormat;
    use crate::messages::sml;

    #[test]
    fn builders() {
        let f = IdFormats::default();
        assert_eq!(s1f1().to_string(), "S1F1 W .");
        assert_eq!(
            s1f3(&[1001u32.into(), 1002u32.into()], &f)
                .unwrap()
                .to_string(),
            "S1F3 W <L [2] <U4 1001> <U4 1002>> ."
        );
        assert_eq!(s1f3(&[], &f).unwrap().to_string(), "S1F3 W <L [0]> .");
        assert_eq!(
            s1f11(&[5u8.into()], &IdFormats::all(IdFormat::U2))
                .unwrap()
                .to_string(),
            "S1F11 W <L [1] <U2 5>> ."
        );
        assert_eq!(s1f13().to_string(), "S1F13 W <L [0]> .");
        assert_eq!(s1f15().to_string(), "S1F15 W .");
        assert_eq!(s1f17().to_string(), "S1F17 W .");
        assert_eq!(s1f21(&[], &f).unwrap().to_string(), "S1F21 W <L [0]> .");
        assert_eq!(
            s1f23(&["LOT_END".into()], &IdFormats::all(IdFormat::A))
                .unwrap()
                .to_string(),
            r#"S1F23 W <L [1] <A "LOT_END">> ."#
        );
        assert_eq!(s1f14(0).to_string(), "<L [2] <B 0x00> <L [0]>>");
        assert!(s1f3(&[(-1i32).into()], &f).is_err());
    }

    #[test]
    fn parse_online_data() {
        assert_eq!(
            parse_s1f2(&sml(r#"S1F2 <L [2] <A "M"> <A "1">>"#)).unwrap(),
            OnlineData {
                mdln: "M".into(),
                softrev: "1".into()
            }
        );
        assert_eq!(
            parse_s1f2(&sml("S1F2 <L [0]>")).unwrap(),
            OnlineData::default()
        );
        assert!(parse_s1f2(&sml(r#"S1F2 <L [1] <A "M">>"#)).is_err());
        assert!(parse_s1f2(&sml("S1F2")).is_err());
        assert!(matches!(
            parse_s1f2(&sml("S1F0")),
            Err(Error::Aborted { .. })
        ));
    }

    #[test]
    fn parse_status_and_names() {
        assert_eq!(
            parse_s1f4(&sml(r#"S1F4 <L [2] <U4 7> <A "IDLE">>"#)).unwrap(),
            vec![Item::u4(7), Item::ascii("IDLE")]
        );
        let names = parse_s1f12(&sml(
            r#"S1F12 <L [1] <L [3] <U2 1001> <A "Clock"> <A "">>>"#,
        ))
        .unwrap();
        assert_eq!(
            names,
            vec![VariableName {
                id: 1001u32.into(),
                name: "Clock".into(),
                units: "".into()
            }]
        );
        assert!(parse_s1f12(&sml(r#"S1F12 <L [1] <L [2] <U2 1> <A "x">>>"#)).is_err());
        let dvs = parse_s1f22(&sml(
            r#"S1F22 <L [1] <L [3] <U4 2001> <A "Temp"> <A "C">>>"#,
        ))
        .unwrap();
        assert_eq!(dvs[0].units, "C");
        let events = parse_s1f24(&sml(
            r#"S1F24 <L [1] <L [3] <U4 100> <A "LotStart"> <L [2] <U4 1> <U4 2>>>>"#,
        ))
        .unwrap();
        assert_eq!(events[0].vids, vec![Id::from(1u8), Id::from(2u8)]);
        assert!(parse_s1f24(&sml(r#"S1F24 <L [1] <L [3] <U4 100> <A "x"> <U4 1>>>"#)).is_err());
    }

    #[test]
    fn parse_acks() {
        let (commack, data) =
            parse_s1f14(&sml(r#"S1F14 <L [2] <B 0x00> <L [2] <A "M"> <A "R">>>"#)).unwrap();
        assert!(commack.is_ok());
        assert_eq!(data.mdln, "M");
        assert_eq!(
            parse_s1f14(&sml("S1F14 <L [2] <B 1> <L [0]>>"))
                .unwrap()
                .0
                .code,
            1
        );
        assert_eq!(
            parse_s1f16(&sml("S1F16 <B 0>")).unwrap().kind,
            AckKind::Oflack
        );
        assert_eq!(parse_s1f18(&sml("S1F18 <B 2>")).unwrap().code, 2);
        assert_eq!(parse_s1f18(&sml("S1F18 <U1 2>")).unwrap().code, 2);
        assert!(parse_s1f18(&sml("S1F18 <A \"x\">")).is_err());
    }
}
