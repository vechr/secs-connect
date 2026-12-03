//! Stream 5: alarms.

use secs2::{Item, Message};

use super::{ack_reply, body, expect, id, list, list_of, malformed, message, text};
use crate::Error;
use crate::ack::{Ack, AckKind};
use crate::id::{Id, IdFormats};

/// An alarm: S5F1 from the equipment, or an entry of S5F6.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alarm {
    /// ALCD: bit 8 set means the alarm is set (on); bits 1–7 the category.
    pub alcd: u8,
    /// ALID.
    pub alid: Id,
    /// ALTX, the alarm text.
    pub text: String,
}

impl Alarm {
    /// Whether the alarm is set (ALCD bit 8), rather than cleared.
    pub fn is_set(&self) -> bool {
        self.alcd & 0x80 != 0
    }

    /// The category, ALCD bits 1–7: 1 personal safety, 2 equipment safety, 3 parameter
    /// control warning, 4 parameter control error, 5 irrecoverable error, 6 equipment
    /// status warning, 7 attention flags, 8 data integrity (E5 ALCD).
    pub fn category(&self) -> u8 {
        self.alcd & 0x7F
    }
}

fn alarm(m: &Message, item: &Item) -> Result<Alarm, Error> {
    let [alcd, alid, altx] = list_of(m, item, 3, "alarm")? else {
        unreachable!()
    };
    let alcd = alcd
        .as_bytes()
        .filter(|b| b.len() == 1)
        .map(|b| b[0])
        .or_else(|| alcd.to_u64().and_then(|c| u8::try_from(c).ok()))
        .ok_or_else(|| malformed(m, format!("ALCD {alcd} is not one byte")))?;
    Ok(Alarm {
        alcd,
        alid: id(m, alid, "ALID")?,
        text: text(m, altx, "ALTX")?,
    })
}

/// S5F1: an alarm report from the equipment.
pub fn parse_s5f1(m: &Message) -> Result<Alarm, Error> {
    expect(m, 5, 1)?;
    alarm(m, body(m)?)
}

/// S5F2 body: ACKC5.
pub fn s5f2(ackc5: u8) -> Item {
    Item::binary_byte(ackc5)
}

/// S5F3 W: enable (`true`) or disable alarm reporting, for one ALID or, with `None`, all.
pub fn s5f3(enable: bool, alid: Option<&Id>, formats: &IdFormats) -> Result<Message, Error> {
    let alid = match alid {
        Some(alid) => alid.to_item(formats.alid)?,
        None => Item::empty(format_of(formats)),
    };
    Ok(message(
        5,
        3,
        true,
        Some(Item::list([
            Item::binary_byte(if enable { 0x80 } else { 0 }),
            alid,
        ])),
    ))
}

fn format_of(formats: &IdFormats) -> secs2::Format {
    use crate::id::IdFormat::*;
    match formats.alid {
        U1 => secs2::Format::U1,
        U2 => secs2::Format::U2,
        U4 => secs2::Format::U4,
        U8 => secs2::Format::U8,
        I1 => secs2::Format::I1,
        I2 => secs2::Format::I2,
        I4 => secs2::Format::I4,
        I8 => secs2::Format::I8,
        A => secs2::Format::Ascii,
    }
}

/// S5F4: ACKC5.
pub fn parse_s5f4(m: &Message) -> Result<Ack, Error> {
    ack_reply(m, 5, 4, AckKind::Ackc5)
}

/// S5F5 W: list alarms; no ALIDs asks for all of them. The body is one ALID array.
pub fn s5f5(alids: &[Id], formats: &IdFormats) -> Result<Message, Error> {
    let mut items = Vec::with_capacity(alids.len());
    for alid in alids {
        items.push(alid.to_item(formats.alid)?);
    }
    // Numeric ALIDs travel as one array; text ALIDs cannot, so only one can be named.
    let body = match items.as_slice() {
        [] => Item::empty(format_of(formats)),
        [one] => one.clone(),
        _ => merge_arrays(&items).ok_or(Error::Format {
            message: "S5F5".into(),
            detail: "several ALIDs must be numeric of one format".into(),
        })?,
    };
    Ok(message(5, 5, true, Some(body)))
}

fn merge_arrays(items: &[Item]) -> Option<Item> {
    macro_rules! merge {
        ($variant:ident) => {{
            let mut all = Vec::new();
            for item in items {
                match item {
                    Item::$variant(v) => all.extend_from_slice(v),
                    _ => return None,
                }
            }
            Some(Item::$variant(all))
        }};
    }
    match items.first()? {
        Item::U1(_) => merge!(U1),
        Item::U2(_) => merge!(U2),
        Item::U4(_) => merge!(U4),
        Item::U8(_) => merge!(U8),
        Item::I1(_) => merge!(I1),
        Item::I2(_) => merge!(I2),
        Item::I4(_) => merge!(I4),
        Item::I8(_) => merge!(I8),
        _ => None,
    }
}

/// S5F6: the alarms.
pub fn parse_s5f6(m: &Message) -> Result<Vec<Alarm>, Error> {
    expect(m, 5, 6)?;
    alarm_list(m)
}

fn alarm_list(m: &Message) -> Result<Vec<Alarm>, Error> {
    list(m, body(m)?, "alarm list")?
        .iter()
        .map(|a| alarm(m, a))
        .collect()
}

/// S5F7 W: list the enabled alarms.
pub fn s5f7() -> Message {
    message(5, 7, true, None)
}

/// S5F8: the enabled alarms.
pub fn parse_s5f8(m: &Message) -> Result<Vec<Alarm>, Error> {
    expect(m, 5, 8)?;
    alarm_list(m)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::id::IdFormat;
    use crate::messages::sml;

    #[test]
    fn alarm_report() {
        let a = parse_s5f1(&sml(r#"S5F1 W <L [3] <B 0x84> <U4 17> <A "T1 HIGH">>"#)).unwrap();
        assert_eq!(
            (a.is_set(), a.category(), a.alid.clone(), a.text.as_str()),
            (true, 4, Id::from(17u8), "T1 HIGH")
        );
        let cleared = parse_s5f1(&sml(r#"S5F1 W <L [3] <B 0x04> <U4 17> <A "T1 HIGH">>"#)).unwrap();
        assert!(!cleared.is_set());
        // ALCD as U1, ALID as U2: lenient.
        assert_eq!(
            parse_s5f1(&sml(r#"S5F1 <L [3] <U1 128> <U2 5> <A "">>"#))
                .unwrap()
                .alcd,
            128
        );
        assert!(parse_s5f1(&sml(r#"S5F1 <L [3] <B 1 2> <U2 5> <A "">>"#)).is_err());
        assert!(parse_s5f1(&sml(r#"S5F1 <L [2] <B 1> <U2 5>>"#)).is_err());
        assert_eq!(s5f2(0).to_string(), "<B 0x00>");
    }

    #[test]
    fn enable_and_list() {
        let f = IdFormats::default();
        assert_eq!(
            s5f3(true, None, &f).unwrap().to_string(),
            "S5F3 W <L [2] <B 0x80> <U4>> ."
        );
        assert_eq!(
            s5f3(false, Some(&5u8.into()), &f).unwrap().to_string(),
            "S5F3 W <L [2] <B 0x00> <U4 5>> ."
        );
        assert!(parse_s5f4(&sml("S5F4 <B 0>")).unwrap().is_ok());
        assert_eq!(s5f5(&[], &f).unwrap().to_string(), "S5F5 W <U4> .");
        assert_eq!(
            s5f5(&[1u8.into(), 2u8.into()], &f).unwrap().to_string(),
            "S5F5 W <U4 1 2> ."
        );
        let a = IdFormats::all(IdFormat::A);
        assert_eq!(
            s5f5(&["X".into()], &a).unwrap().to_string(),
            r#"S5F5 W <A "X"> ."#
        );
        assert!(s5f5(&["X".into(), "Y".into()], &a).is_err());
        let alarms = parse_s5f6(&sml(
            r#"S5F6 <L [2] <L [3] <B 0x80> <U4 1> <A "a">> <L [3] <B 0> <U4 2> <A "b">>>"#,
        ))
        .unwrap();
        assert_eq!(alarms.len(), 2);
        assert!(alarms[0].is_set() && !alarms[1].is_set());
    }

    #[test]
    fn enabled_alarms() {
        assert_eq!(s5f7().to_string(), "S5F7 W .");
        let alarms =
            parse_s5f8(&sml(r#"S5F8 <L [1] <L [3] <B 0x04> <U4 7> <A "door">>>"#)).unwrap();
        assert_eq!(
            (alarms[0].alid.clone(), alarms[0].is_set()),
            (Id::from(7u8), false)
        );
    }
}
