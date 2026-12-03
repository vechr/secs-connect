//! Typed SECS-II messages for a GEM host (SEMI E5 §10), stream by stream.
//!
//! Each message has a **builder** returning the [`Message`] to send and, for replies and
//! equipment-initiated primaries, a **parser** turning the received message into Rust values.
//! [`GemHost`](crate::GemHost) uses them; they are public for applications that drive
//! [`hsms`] directly.
//!
//! Parsers are lenient where equipment legitimately differ — an ID may be any integer width
//! or text, an acknowledge code `B` or `U1`, a name `A` or `J` — and strict about structure:
//! a list of the wrong length is an [`Error::Format`].
//!
//! ```
//! use secs_gem::messages::s1;
//! use secs2::Message;
//!
//! let reply = Message::from_sml(r#"S1F2 <L [2] <A "ETCH-01"> <A "4.2.0">>"#).unwrap();
//! let online = s1::parse_s1f2(&reply).unwrap();
//! assert_eq!((online.mdln.as_str(), online.softrev.as_str()), ("ETCH-01", "4.2.0"));
//! ```

pub mod s1;
pub mod s10;
pub mod s2;
pub mod s5;
pub mod s6;
pub mod s7;
pub mod s9;

use secs2::{Item, Message};

use crate::Error;
use crate::ack::{Ack, AckKind};
use crate::id::{Id, IdFormat};

/// A message, `S{stream}F{function}` with the W-bit as given.
pub(crate) fn message(stream: u8, function: u8, w_bit: bool, body: Option<Item>) -> Message {
    Message::new(stream, function, w_bit, body).expect("streams used here are below 128")
}

/// Checks that `reply` is `S{stream}F{function}`: an abort becomes [`Error::Aborted`], any
/// other message [`Error::UnexpectedReply`].
pub fn expect(reply: &Message, stream: u8, function: u8) -> Result<(), Error> {
    if reply.stream() == stream && reply.function() == function {
        return Ok(());
    }
    if reply.is_abort() && reply.stream() == stream {
        return Err(Error::Aborted { stream });
    }
    Err(Error::UnexpectedReply {
        expected: format!("S{stream}F{function}"),
        got: reply.name(),
    })
}

pub(crate) fn malformed(m: &Message, detail: impl Into<String>) -> Error {
    Error::Format {
        message: m.name(),
        detail: detail.into(),
    }
}

/// The body, which must be present.
pub(crate) fn body(m: &Message) -> Result<&Item, Error> {
    m.body().ok_or_else(|| malformed(m, "no body"))
}

/// A list item's elements.
pub(crate) fn list<'a>(m: &Message, item: &'a Item, what: &str) -> Result<&'a [Item], Error> {
    item.as_list()
        .ok_or_else(|| malformed(m, format!("{what} is {}, not a list", item.format())))
}

/// A list of exactly `n` elements.
pub(crate) fn list_of<'a>(
    m: &Message,
    item: &'a Item,
    n: usize,
    what: &str,
) -> Result<&'a [Item], Error> {
    let elements = list(m, item, what)?;
    if elements.len() != n {
        return Err(malformed(
            m,
            format!("{what} has {} elements, not {n}", elements.len()),
        ));
    }
    Ok(elements)
}

/// An ID: any single integer, or a text.
pub(crate) fn id(m: &Message, item: &Item, what: &str) -> Result<Id, Error> {
    Id::from_item(item).ok_or_else(|| malformed(m, format!("{what} {item} is not an ID")))
}

/// A text (`A`, `J`, `C2`); bytes that are not UTF-8 are converted lossily.
pub(crate) fn text(m: &Message, item: &Item, what: &str) -> Result<String, Error> {
    if let Some(s) = item.as_str() {
        return Ok(s.to_string());
    }
    match item {
        Item::Ascii(b) | Item::Jis8(b) | Item::Localized { text: b, .. } => {
            Ok(String::from_utf8_lossy(b).into_owned())
        }
        other => Err(malformed(
            m,
            format!("{what} is {}, not a text", other.format()),
        )),
    }
}

/// An acknowledge code: one `B` byte or a small integer.
pub(crate) fn ack(m: &Message, item: &Item, kind: AckKind) -> Result<Ack, Error> {
    item.to_u64()
        .and_then(|c| u8::try_from(c).ok())
        .map(|code| Ack { kind, code })
        .ok_or_else(|| malformed(m, format!("{} {item} is not a code", kind.name())))
}

/// A one-byte value: a single `B` byte or a small integer (TID, LIMITID, STRID, …).
pub(crate) fn byte(m: &Message, item: &Item, what: &str) -> Result<u8, Error> {
    item.to_u64()
        .and_then(|v| u8::try_from(v).ok())
        .ok_or_else(|| malformed(m, format!("{what} {item} is not one byte")))
}

/// One-byte values: a `B` or `U1` vector, or a list of single values.
pub(crate) fn bytes(m: &Message, item: &Item, what: &str) -> Result<Vec<u8>, Error> {
    if let Item::Binary(v) | Item::U1(v) = item {
        return Ok(v.clone());
    }
    list(m, item, what)?
        .iter()
        .map(|i| byte(m, i, what))
        .collect()
}

/// The acknowledge code that is a reply's whole body.
pub(crate) fn ack_reply(
    m: &Message,
    stream: u8,
    function: u8,
    kind: AckKind,
) -> Result<Ack, Error> {
    expect(m, stream, function)?;
    ack(m, body(m)?, kind)
}

/// A list of IDs in `format`.
pub(crate) fn id_list(ids: &[Id], format: IdFormat) -> Result<Item, Error> {
    ids.iter()
        .map(|id| id.to_item(format))
        .collect::<Result<Vec<_>, _>>()
        .map(Item::List)
}

/// A list of IDs.
pub(crate) fn ids(m: &Message, item: &Item, what: &str) -> Result<Vec<Id>, Error> {
    list(m, item, what)?
        .iter()
        .map(|i| id(m, i, what))
        .collect()
}

#[cfg(test)]
pub(crate) fn sml(text: &str) -> Message {
    Message::from_sml(text).unwrap_or_else(|e| panic!("{text}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expect_tells_abort_from_wrong_reply() {
        assert!(expect(&sml("S1F4 <L [0]>"), 1, 4).is_ok());
        assert!(matches!(
            expect(&sml("S1F0"), 1, 4),
            Err(Error::Aborted { stream: 1 })
        ));
        assert!(matches!(
            expect(&sml("S2F0"), 1, 4),
            Err(Error::UnexpectedReply { expected, got }) if expected == "S1F4" && got == "S2F0"
        ));
    }

    #[test]
    fn helpers_report_what_is_wrong() {
        let m = sml("S1F4 <U4 1>");
        let e = list(&m, m.body().unwrap(), "SV list").unwrap_err();
        assert_eq!(e.to_string(), "malformed S1F4: SV list is U4, not a list");
        let e = list_of(&m, &Item::empty_list(), 2, "pair").unwrap_err();
        assert!(e.to_string().contains("0 elements, not 2"));
        assert!(text(&m, &Item::u4(1), "name").is_err());
        assert_eq!(
            text(&m, &Item::Ascii(vec![b'a', 0xFF]), "name").unwrap(),
            "a\u{FFFD}"
        );
        assert!(ack(&m, &Item::u4(300), AckKind::Ackc6).is_err());
        assert_eq!(ack(&m, &Item::u1(2), AckKind::Ackc6).unwrap().code, 2);
        assert!(body(&sml("S1F4")).is_err());
    }
}
