//! Item/message → SML text.

use std::fmt::{self, Write};

use crate::{Format, Item, Message};

/// `{}` writes one line; `{:#}` writes one item per line, indented by two spaces.
///
/// ```
/// use secs2::Item;
/// let item = Item::list([Item::u4(1), Item::ascii("A\"B")]);
/// assert_eq!(item.to_string(), r#"<L [2] <U4 1> <A "A\"B">>"#);
/// assert_eq!(format!("{item:#}"), "<L [2]\n  <U4 1>\n  <A \"A\\\"B\">\n>");
/// ```
impl fmt::Display for Item {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let pretty = f.alternate();
        write_item(f, self, pretty, 0)
    }
}

/// `{}` writes `S1F3 W <…> .` on one line; `{:#}` puts the header, each item and the closing
/// `.` on their own lines.
impl fmt::Display for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let pretty = f.alternate();
        let separator = if pretty { '\n' } else { ' ' };
        write!(f, "S{}F{}", self.stream(), self.function())?;
        if self.w_bit() {
            f.write_str(" W")?;
        }
        if let Some(body) = self.body() {
            f.write_char(separator)?;
            write_item(f, body, pretty, 0)?;
        }
        f.write_char(separator)?;
        f.write_char('.')
    }
}

fn write_item(f: &mut fmt::Formatter<'_>, item: &Item, pretty: bool, depth: usize) -> fmt::Result {
    let name = item.format().sml_name();
    match item {
        Item::List(items) => {
            write!(f, "<L [{}]", items.len())?;
            for child in items {
                if pretty {
                    f.write_char('\n')?;
                    indent(f, depth + 1)?;
                } else {
                    f.write_char(' ')?;
                }
                write_item(f, child, pretty, depth + 1)?;
            }
            if pretty && !items.is_empty() {
                f.write_char('\n')?;
                indent(f, depth)?;
            }
            f.write_char('>')
        }
        Item::Ascii(bytes) | Item::Jis8(bytes) => {
            write!(f, "<{name} ")?;
            write_byte_string(f, bytes)?;
            f.write_char('>')
        }
        Item::Localized { encoding, text } => {
            write!(f, "<{name} {encoding} ")?;
            write_byte_string(f, text)?;
            f.write_char('>')
        }
        Item::Binary(v) => write_values(f, name, v, |f, b| write!(f, "0x{b:02X}")),
        Item::Boolean(v) => write_values(f, name, v, |f, b| {
            f.write_str(if *b { "TRUE" } else { "FALSE" })
        }),
        Item::I1(v) => write_values(f, name, v, |f, x| write!(f, "{x}")),
        Item::I2(v) => write_values(f, name, v, |f, x| write!(f, "{x}")),
        Item::I4(v) => write_values(f, name, v, |f, x| write!(f, "{x}")),
        Item::I8(v) => write_values(f, name, v, |f, x| write!(f, "{x}")),
        Item::U1(v) => write_values(f, name, v, |f, x| write!(f, "{x}")),
        Item::U2(v) => write_values(f, name, v, |f, x| write!(f, "{x}")),
        Item::U4(v) => write_values(f, name, v, |f, x| write!(f, "{x}")),
        Item::U8(v) => write_values(f, name, v, |f, x| write!(f, "{x}")),
        // `Debug` is the shortest text that parses back to the same value, and switches to
        // exponent notation for very large or small magnitudes.
        Item::F4(v) => write_values(f, name, v, |f, x| write!(f, "{x:?}")),
        Item::F8(v) => write_values(f, name, v, |f, x| write!(f, "{x:?}")),
    }
}

fn write_values<T>(
    f: &mut fmt::Formatter<'_>,
    name: &str,
    values: &[T],
    write_one: impl Fn(&mut fmt::Formatter<'_>, &T) -> fmt::Result,
) -> fmt::Result {
    write!(f, "<{name}")?;
    for value in values {
        f.write_char(' ')?;
        write_one(f, value)?;
    }
    f.write_char('>')
}

/// A quoted string: printable ASCII as itself, `"` and `\` escaped, every other byte `\xHH`.
/// Exactly reversible by the parser, whatever the bytes are.
fn write_byte_string(f: &mut fmt::Formatter<'_>, bytes: &[u8]) -> fmt::Result {
    f.write_char('"')?;
    for &b in bytes {
        match b {
            b'"' => f.write_str("\\\"")?,
            b'\\' => f.write_str("\\\\")?,
            0x20..=0x7E => f.write_char(char::from(b))?,
            _ => write!(f, "\\x{b:02X}")?,
        }
    }
    f.write_char('"')
}

fn indent(f: &mut fmt::Formatter<'_>, depth: usize) -> fmt::Result {
    for _ in 0..depth {
        f.write_str("  ")?;
    }
    Ok(())
}

impl Format {
    /// Whether SML writes this format's values as a quoted string.
    pub(crate) fn is_text(self) -> bool {
        matches!(self, Format::Ascii | Format::Jis8 | Format::Localized)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_format() {
        let cases = [
            (Item::empty_list(), "<L [0]>"),
            (Item::binary(vec![0x00, 0xAB]), "<B 0x00 0xAB>"),
            (Item::Boolean(vec![true, false]), "<BOOLEAN TRUE FALSE>"),
            (Item::ascii(""), "<A \"\">"),
            (Item::ascii("Hi"), "<A \"Hi\">"),
            (Item::jis8("x"), "<J \"x\">"),
            (Item::utf8("é"), "<C2 2 \"\\xC3\\xA9\">"),
            (Item::I1(vec![-128, 127]), "<I1 -128 127>"),
            (Item::i2(-1), "<I2 -1>"),
            (Item::i4(i32::MIN), "<I4 -2147483648>"),
            (Item::i8(i64::MAX), "<I8 9223372036854775807>"),
            (Item::u1(255), "<U1 255>"),
            (Item::u2(65535), "<U2 65535>"),
            (Item::U4(vec![]), "<U4>"),
            (Item::u8(u64::MAX), "<U8 18446744073709551615>"),
            (Item::f4(1.5), "<F4 1.5>"),
            (Item::f8(1.0), "<F8 1.0>"),
            (Item::f8(1e300), "<F8 1e300>"),
            (
                Item::F8(vec![f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.0]),
                "<F8 NaN inf -inf -0.0>",
            ),
        ];
        for (item, sml) in cases {
            assert_eq!(item.to_string(), sml);
        }
    }

    #[test]
    fn control_and_high_bytes_are_escaped() {
        assert_eq!(
            Item::Ascii(vec![b'a', 0x00, b'\n', 0x7F, 0xFF, b'\\']).to_string(),
            r#"<A "a\x00\x0A\x7F\xFF\\">"#
        );
    }

    #[test]
    fn pretty_nesting() {
        let item = Item::list([Item::list([Item::u1(1)]), Item::empty_list()]);
        assert_eq!(
            format!("{item:#}"),
            "<L [2]\n  <L [1]\n    <U1 1>\n  >\n  <L [0]>\n>"
        );
    }

    #[test]
    fn messages() {
        let s1f1 = Message::new(1, 1, true, None).unwrap();
        assert_eq!(s1f1.to_string(), "S1F1 W .");
        assert_eq!(format!("{s1f1:#}"), "S1F1 W\n.");
        let s6f12 = Message::new(6, 12, false, Some(Item::binary_byte(0))).unwrap();
        assert_eq!(s6f12.to_string(), "S6F12 <B 0x00> .");
        assert_eq!(format!("{s6f12:#}"), "S6F12\n<B 0x00>\n.");
    }
}
