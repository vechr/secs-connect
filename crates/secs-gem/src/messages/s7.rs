//! Stream 7: process program (recipe) management.

use secs2::{Item, Message};

use super::{ack_reply, body, expect, list, message, text};
use crate::Error;
use crate::ack::{Ack, AckKind};

/// A process program: its PPID and body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessProgram {
    /// PPID.
    pub ppid: String,
    /// PPBODY, as the equipment sends it: usually `B` (binary), sometimes `A`.
    pub body: Item,
}

/// S7F1 W: process program load inquire: may the host send a program of `length` bytes?
pub fn s7f1(ppid: &str, length: u32) -> Message {
    message(
        7,
        1,
        true,
        Some(Item::list([Item::ascii(ppid), Item::u4(length)])),
    )
}

/// S7F2: PPGNT.
pub fn parse_s7f2(m: &Message) -> Result<Ack, Error> {
    ack_reply(m, 7, 2, AckKind::Ppgnt)
}

/// S7F3 W: process program send.
pub fn s7f3(program: &ProcessProgram) -> Message {
    message(
        7,
        3,
        true,
        Some(Item::list([
            Item::ascii(program.ppid.as_str()),
            program.body.clone(),
        ])),
    )
}

/// S7F4: ACKC7.
pub fn parse_s7f4(m: &Message) -> Result<Ack, Error> {
    ack_reply(m, 7, 4, AckKind::Ackc7)
}

/// S7F5 W: process program request.
pub fn s7f5(ppid: &str) -> Message {
    message(7, 5, true, Some(Item::ascii(ppid)))
}

/// S7F6: the program, or `None` when the equipment denies the request (an empty list).
pub fn parse_s7f6(m: &Message) -> Result<Option<ProcessProgram>, Error> {
    expect(m, 7, 6)?;
    match list(m, body(m)?, "S7F6 body")? {
        [] => Ok(None),
        [ppid, program] => Ok(Some(ProcessProgram {
            ppid: text(m, ppid, "PPID")?,
            body: program.clone(),
        })),
        other => Err(super::malformed(
            m,
            format!("S7F6 list has {} elements", other.len()),
        )),
    }
}

/// S7F17 W: delete process programs; none deletes all of them.
pub fn s7f17(ppids: &[&str]) -> Message {
    message(
        7,
        17,
        true,
        Some(Item::list(ppids.iter().map(|p| Item::ascii(*p)))),
    )
}

/// S7F18: ACKC7.
pub fn parse_s7f18(m: &Message) -> Result<Ack, Error> {
    ack_reply(m, 7, 18, AckKind::Ackc7)
}

/// S7F19 W: current process program directory.
pub fn s7f19() -> Message {
    message(7, 19, true, None)
}

/// S7F20: the PPIDs the equipment holds.
pub fn parse_s7f20(m: &Message) -> Result<Vec<String>, Error> {
    expect(m, 7, 20)?;
    list(m, body(m)?, "PPID list")?
        .iter()
        .map(|p| text(m, p, "PPID"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::messages::sml;

    #[test]
    fn process_programs() {
        assert_eq!(
            s7f1("ETCH-A", 1024).to_string(),
            r#"S7F1 W <L [2] <A "ETCH-A"> <U4 1024>> ."#
        );
        assert_eq!(
            parse_s7f2(&sml("S7F2 <B 4>")).unwrap().meaning(),
            "busy, try later"
        );
        let pp = ProcessProgram {
            ppid: "R1".into(),
            body: Item::binary(vec![1, 2]),
        };
        assert_eq!(
            s7f3(&pp).to_string(),
            r#"S7F3 W <L [2] <A "R1"> <B 0x01 0x02>> ."#
        );
        assert!(parse_s7f4(&sml("S7F4 <B 0>")).unwrap().is_ok());
        assert_eq!(s7f5("R1").to_string(), r#"S7F5 W <A "R1"> ."#);
        assert_eq!(
            parse_s7f6(&sml(r#"S7F6 <L [2] <A "R1"> <B 0x01 0x02>>"#)).unwrap(),
            Some(pp)
        );
        assert_eq!(parse_s7f6(&sml("S7F6 <L [0]>")).unwrap(), None);
        assert!(parse_s7f6(&sml(r#"S7F6 <L [1] <A "R1">>"#)).is_err());
        assert_eq!(
            s7f17(&["A", "B"]).to_string(),
            r#"S7F17 W <L [2] <A "A"> <A "B">> ."#
        );
        assert_eq!(s7f17(&[]).to_string(), "S7F17 W <L [0]> .");
        assert_eq!(
            parse_s7f18(&sml("S7F18 <B 4>")).unwrap().meaning(),
            "PPID not found"
        );
        assert_eq!(s7f19().to_string(), "S7F19 W .");
        assert_eq!(
            parse_s7f20(&sml(r#"S7F20 <L [2] <A "A"> <A "B">>"#)).unwrap(),
            vec!["A", "B"]
        );
    }
}
