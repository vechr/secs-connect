//! Stream 10: terminal services (operator text).

use secs2::{Item, Message};

use super::{ack_reply, body, expect, list_of, malformed, message, text};
use crate::Error;
use crate::ack::{Ack, AckKind};

/// Text from the equipment's operator terminal (S10F1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalText {
    /// TID: the terminal number, 0 for the main terminal.
    pub tid: u8,
    /// TEXT.
    pub text: String,
}

/// S10F1: terminal request from the equipment.
pub fn parse_s10f1(m: &Message) -> Result<TerminalText, Error> {
    expect(m, 10, 1)?;
    let [tid, line] = list_of(m, body(m)?, 2, "S10F1 body")? else {
        unreachable!()
    };
    let tid = tid
        .to_u64()
        .and_then(|t| u8::try_from(t).ok())
        .ok_or_else(|| malformed(m, format!("TID {tid} is not one byte")))?;
    Ok(TerminalText {
        tid,
        text: text(m, line, "TEXT")?,
    })
}

/// S10F2 body: ACKC10.
pub fn s10f2(ackc10: u8) -> Item {
    Item::binary_byte(ackc10)
}

/// S10F3 W: show one line on the equipment's terminal `tid`.
pub fn s10f3(tid: u8, line: &str) -> Message {
    message(
        10,
        3,
        true,
        Some(Item::list([Item::binary_byte(tid), Item::ascii(line)])),
    )
}

/// S10F4: ACKC10.
pub fn parse_s10f4(m: &Message) -> Result<Ack, Error> {
    ack_reply(m, 10, 4, AckKind::Ackc10)
}

/// S10F5 W: show several lines on the equipment's terminal `tid`.
pub fn s10f5(tid: u8, lines: &[&str]) -> Message {
    let lines = lines.iter().map(|l| Item::ascii(*l)).collect();
    message(
        10,
        5,
        true,
        Some(Item::list([Item::binary_byte(tid), Item::List(lines)])),
    )
}

/// S10F6: ACKC10.
pub fn parse_s10f6(m: &Message) -> Result<Ack, Error> {
    ack_reply(m, 10, 6, AckKind::Ackc10)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::messages::sml;

    #[test]
    fn terminal() {
        let t = parse_s10f1(&sml(r#"S10F1 W <L [2] <B 0> <A "door open">>"#)).unwrap();
        assert_eq!(
            t,
            TerminalText {
                tid: 0,
                text: "door open".into()
            }
        );
        assert!(parse_s10f1(&sml(r#"S10F1 W <L [2] <B 0 1> <A "x">>"#)).is_err());
        assert_eq!(s10f2(0).to_string(), "<B 0x00>");
        assert_eq!(
            s10f3(1, "Run lot 7").to_string(),
            r#"S10F3 W <L [2] <B 0x01> <A "Run lot 7">> ."#
        );
        assert_eq!(
            parse_s10f4(&sml("S10F4 <B 2>")).unwrap().meaning(),
            "terminal not available"
        );
    }

    #[test]
    fn multi_line() {
        assert_eq!(
            s10f5(1, &["a", "b"]).to_string(),
            r#"S10F5 W <L [2] <B 0x01> <L [2] <A "a"> <A "b">>> ."#
        );
        assert_eq!(parse_s10f6(&sml("S10F6 <B 0>")).unwrap().code, 0);
    }
}
