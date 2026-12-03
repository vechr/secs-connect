//! Stream 9: system errors the equipment reports about messages it received.

use std::fmt;

use hsms::Header;
use secs2::{Item, Message};

use super::{body, expect, list_of, malformed, text};
use crate::Error;

/// A stream 9 error message from the equipment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum S9Message {
    /// S9F1: unrecognized device id. Carries the refused message's header.
    UnrecognizedDeviceId(Header),
    /// S9F3: unrecognized stream.
    UnrecognizedStream(Header),
    /// S9F5: unrecognized function.
    UnrecognizedFunction(Header),
    /// S9F7: illegal data.
    IllegalData(Header),
    /// S9F9: transaction timer timeout: the host did not answer the equipment's primary in
    /// time. Carries that primary's header (SHEAD).
    TransactionTimeout(Header),
    /// S9F11: data too long.
    DataTooLong(Header),
    /// S9F13: conversation timeout: an expected message (MEXP, e.g. `S7F3`) did not arrive
    /// (EDID identifies the data).
    ConversationTimeout {
        /// MEXP.
        expected: String,
        /// EDID.
        edid: Item,
    },
}

impl fmt::Display for S9Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            S9Message::UnrecognizedDeviceId(h) => write!(f, "S9F1 unrecognized device id: {h}"),
            S9Message::UnrecognizedStream(h) => write!(f, "S9F3 unrecognized stream: {h}"),
            S9Message::UnrecognizedFunction(h) => write!(f, "S9F5 unrecognized function: {h}"),
            S9Message::IllegalData(h) => write!(f, "S9F7 illegal data: {h}"),
            S9Message::TransactionTimeout(h) => write!(f, "S9F9 transaction timer timeout: {h}"),
            S9Message::DataTooLong(h) => write!(f, "S9F11 data too long: {h}"),
            S9Message::ConversationTimeout { expected, edid } => {
                write!(
                    f,
                    "S9F13 conversation timeout waiting for {expected} ({edid})"
                )
            }
        }
    }
}

/// Parses an S9 error message.
pub fn parse_s9(m: &Message) -> Result<S9Message, Error> {
    if m.stream() != 9 {
        return Err(Error::UnexpectedReply {
            expected: "S9".into(),
            got: m.name(),
        });
    }
    if m.function() == 13 {
        expect(m, 9, 13)?;
        let [mexp, edid] = list_of(m, body(m)?, 2, "S9F13 body")? else {
            unreachable!()
        };
        return Ok(S9Message::ConversationTimeout {
            expected: text(m, mexp, "MEXP")?,
            edid: edid.clone(),
        });
    }
    let header = || -> Result<Header, Error> {
        let bytes = body(m)?
            .as_bytes()
            .filter(|_| matches!(m.body(), Some(Item::Binary(_))))
            .and_then(|b| <[u8; Header::LEN]>::try_from(b).ok())
            .ok_or_else(|| malformed(m, "the header must be 10 binary bytes"))?;
        Ok(Header::from_bytes(bytes))
    };
    Ok(match m.function() {
        1 => S9Message::UnrecognizedDeviceId(header()?),
        3 => S9Message::UnrecognizedStream(header()?),
        5 => S9Message::UnrecognizedFunction(header()?),
        7 => S9Message::IllegalData(header()?),
        9 => S9Message::TransactionTimeout(header()?),
        11 => S9Message::DataTooLong(header()?),
        _ => return Err(malformed(m, "not an S9 error message")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::messages::sml;

    fn with_header(function: u8, h: &Header) -> Message {
        Message::new(
            9,
            function,
            false,
            Some(Item::binary(h.to_bytes().to_vec())),
        )
        .unwrap()
    }

    #[test]
    fn every_s9() {
        let h = Header::data(0, 1, 21, true, 5);
        assert_eq!(
            parse_s9(&with_header(1, &h)).unwrap(),
            S9Message::UnrecognizedDeviceId(h)
        );
        assert_eq!(
            parse_s9(&with_header(3, &h)).unwrap(),
            S9Message::UnrecognizedStream(h)
        );
        assert_eq!(
            parse_s9(&with_header(5, &h)).unwrap(),
            S9Message::UnrecognizedFunction(h)
        );
        assert_eq!(
            parse_s9(&with_header(7, &h)).unwrap(),
            S9Message::IllegalData(h)
        );
        assert_eq!(
            parse_s9(&with_header(9, &h)).unwrap(),
            S9Message::TransactionTimeout(h)
        );
        assert_eq!(
            parse_s9(&with_header(11, &h)).unwrap(),
            S9Message::DataTooLong(h)
        );
        assert_eq!(
            parse_s9(&with_header(5, &h)).unwrap().to_string(),
            "S9F5 unrecognized function: S1F21 W device 0 system 0x00000005"
        );
        let t = parse_s9(&sml(r#"S9F13 <L [2] <A "S7F3"> <A "R1">>"#)).unwrap();
        assert_eq!(
            t,
            S9Message::ConversationTimeout {
                expected: "S7F3".into(),
                edid: Item::ascii("R1")
            }
        );
    }

    #[test]
    fn malformed_s9() {
        assert!(parse_s9(&sml("S9F5 <B 0x00>")).is_err());
        assert!(parse_s9(&sml("S9F5 <U1 0 0 0 0 0 0 0 0 0 0>")).is_err());
        assert!(parse_s9(&sml("S9F5")).is_err());
        assert!(parse_s9(&sml("S9F2 <B 0 0 0 0 0 0 0 0 0 0>")).is_err());
        assert!(parse_s9(&sml("S1F1 W")).is_err());
    }
}
