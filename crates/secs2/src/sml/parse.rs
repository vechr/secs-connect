//! SML text → item/message.

use std::str::FromStr;

use crate::{DecodeLimits, Format, Item, Message, SmlError};

impl Item {
    /// Parses one item from SML, with the default nesting limit (64).
    ///
    /// ```
    /// use secs2::Item;
    /// let item = Item::from_sml(r#"<L [2] <U4 1001> <A "ok">>"#).unwrap();
    /// assert_eq!(item, Item::list([Item::u4(1001), Item::ascii("ok")]));
    /// ```
    ///
    /// The grammar is in the [`sml`](crate::sml) module documentation.
    ///
    /// # Errors
    ///
    /// An [`SmlError`] with the line and column of the problem.
    pub fn from_sml(text: &str) -> Result<Item, SmlError> {
        Item::from_sml_with(text, DecodeLimits::DEFAULT)
    }

    /// As [`from_sml`](Item::from_sml), nesting bounded by `limits.max_depth`.
    ///
    /// The parser recurses once per list level, so keep `max_depth` modest (the default is
    /// 64) when the text comes from outside.
    ///
    /// # Errors
    ///
    /// An [`SmlError`] with the line and column of the problem.
    pub fn from_sml_with(text: &str, limits: DecodeLimits) -> Result<Item, SmlError> {
        let mut parser = Parser::new(text, limits.max_depth)?;
        let item = parser.item(0)?;
        parser.expect_end()?;
        Ok(item)
    }
}

impl FromStr for Item {
    type Err = SmlError;

    fn from_str(text: &str) -> Result<Item, SmlError> {
        Item::from_sml(text)
    }
}

impl Message {
    /// Parses a message from SML: `SxFy`, an optional `W`, an optional item, and an optional
    /// closing `.`.
    ///
    /// ```
    /// use secs2::Message;
    /// let m = Message::from_sml("S1F3 W\n<L [1]\n  <U4 1001>\n>\n.").unwrap();
    /// assert_eq!((m.stream(), m.function(), m.w_bit()), (1, 3, true));
    /// assert_eq!(Message::from_sml("S1F1 W.").unwrap().body(), None);
    /// ```
    ///
    /// # Errors
    ///
    /// An [`SmlError`] with the line and column of the problem.
    pub fn from_sml(text: &str) -> Result<Message, SmlError> {
        Message::from_sml_with(text, DecodeLimits::DEFAULT)
    }

    /// As [`from_sml`](Message::from_sml), nesting bounded by `limits.max_depth`.
    ///
    /// # Errors
    ///
    /// An [`SmlError`] with the line and column of the problem.
    pub fn from_sml_with(text: &str, limits: DecodeLimits) -> Result<Message, SmlError> {
        let mut parser = Parser::new(text, limits.max_depth)?;
        parser.message()
    }
}

impl FromStr for Message {
    type Err = SmlError;

    fn from_str(text: &str) -> Result<Message, SmlError> {
        Message::from_sml(text)
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Open,
    Close,
    OpenBracket,
    CloseBracket,
    Word(String),
    Str(Vec<u8>),
    End,
}

impl Tok {
    fn describe(&self) -> String {
        match self {
            Tok::Open => "'<'".into(),
            Tok::Close => "'>'".into(),
            Tok::OpenBracket => "'['".into(),
            Tok::CloseBracket => "']'".into(),
            Tok::Word(w) => format!("'{w}'"),
            Tok::Str(_) => "a string".into(),
            Tok::End => "the end of the text".into(),
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Pos {
    line: usize,
    column: usize,
}

fn err(pos: Pos, message: impl Into<String>) -> SmlError {
    SmlError {
        line: pos.line,
        column: pos.column,
        message: message.into(),
    }
}

/// Splits the text into tokens up front; SML messages are small.
fn tokenize(text: &str) -> Result<Vec<(Tok, Pos)>, SmlError> {
    let mut tokens = Vec::new();
    let mut chars = text.chars().peekable();
    let mut pos = Pos { line: 1, column: 1 };

    // Advances one character, keeping the position current.
    fn bump(chars: &mut std::iter::Peekable<std::str::Chars<'_>>, pos: &mut Pos) -> Option<char> {
        let c = chars.next()?;
        if c == '\n' {
            pos.line += 1;
            pos.column = 1;
        } else {
            pos.column += 1;
        }
        Some(c)
    }

    while let Some(&c) = chars.peek() {
        let start = pos;
        match c {
            c if c.is_whitespace() => {
                bump(&mut chars, &mut pos);
            }
            '<' | '>' | '[' | ']' => {
                bump(&mut chars, &mut pos);
                tokens.push((
                    match c {
                        '<' => Tok::Open,
                        '>' => Tok::Close,
                        '[' => Tok::OpenBracket,
                        _ => Tok::CloseBracket,
                    },
                    start,
                ));
            }
            '/' if {
                let mut ahead = chars.clone();
                ahead.next();
                matches!(ahead.peek(), Some('/' | '*'))
            } =>
            {
                bump(&mut chars, &mut pos);
                if bump(&mut chars, &mut pos) == Some('/') {
                    while let Some(&c) = chars.peek() {
                        if c == '\n' {
                            break;
                        }
                        bump(&mut chars, &mut pos);
                    }
                } else {
                    let mut previous = '\0';
                    loop {
                        match bump(&mut chars, &mut pos) {
                            Some('/') if previous == '*' => break,
                            Some(c) => previous = c,
                            None => return Err(err(start, "unterminated /* comment")),
                        }
                    }
                }
            }
            // Definition-file style: `*` starts a comment running to the end of the line.
            '*' => {
                while let Some(&c) = chars.peek() {
                    if c == '\n' {
                        break;
                    }
                    bump(&mut chars, &mut pos);
                }
            }
            // `{Property="value" ...}`: tool-specific item properties, skipped.
            '{' => {
                bump(&mut chars, &mut pos);
                let mut quote = None;
                loop {
                    match (bump(&mut chars, &mut pos), quote) {
                        (None, _) => return Err(err(start, "unterminated '{' property block")),
                        (Some(c), Some(q)) if c == q => quote = None,
                        (Some(_), Some(_)) => {}
                        (Some('}'), None) => break,
                        (Some(c @ ('"' | '\'')), None) => quote = Some(c),
                        (Some(_), None) => {}
                    }
                }
            }
            '}' => return Err(err(start, "'}' without a matching '{'")),
            '"' | '\'' => {
                let quote = c;
                bump(&mut chars, &mut pos);
                let mut bytes = Vec::new();
                loop {
                    let here = pos;
                    match bump(&mut chars, &mut pos) {
                        None => return Err(err(start, "unterminated string")),
                        Some(c) if c == quote => break,
                        // Single-quoted strings are literal, as definition files write Windows
                        // paths ('Recipes\Line1\...'); only double-quoted strings take escapes.
                        Some('\\') if quote == '"' => match bump(&mut chars, &mut pos) {
                            Some('\\') => bytes.push(b'\\'),
                            Some('"') => bytes.push(b'"'),
                            Some('\'') => bytes.push(b'\''),
                            Some('n') => bytes.push(b'\n'),
                            Some('r') => bytes.push(b'\r'),
                            Some('t') => bytes.push(b'\t'),
                            Some('0') => bytes.push(0),
                            Some('x') => {
                                let hi = bump(&mut chars, &mut pos).and_then(|c| c.to_digit(16));
                                let lo = bump(&mut chars, &mut pos).and_then(|c| c.to_digit(16));
                                match (hi, lo) {
                                    (Some(hi), Some(lo)) => bytes.push((hi * 16 + lo) as u8),
                                    _ => return Err(err(here, "\\x needs two hex digits")),
                                }
                            }
                            Some(other) => {
                                return Err(err(here, format!("unknown escape '\\{other}'")));
                            }
                            None => return Err(err(start, "unterminated string")),
                        },
                        Some(c) => {
                            let mut buf = [0u8; 4];
                            bytes.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                        }
                    }
                }
                tokens.push((Tok::Str(bytes), start));
            }
            _ => {
                let mut word = String::new();
                while let Some(&c) = chars.peek() {
                    if c.is_whitespace()
                        || matches!(c, '<' | '>' | '[' | ']' | '{' | '}' | '"' | '\'')
                    {
                        break;
                    }
                    word.push(c);
                    bump(&mut chars, &mut pos);
                }
                tokens.push((Tok::Word(word), start));
            }
        }
    }
    tokens.push((Tok::End, pos));
    Ok(tokens)
}

/// An element count, `[n]` (min == max) or `[min..max]`, and where it was written.
struct Count {
    min: usize,
    max: usize,
    pos: Pos,
}

struct Parser {
    tokens: Vec<(Tok, Pos)>,
    next: usize,
    max_depth: usize,
}

impl Parser {
    fn new(text: &str, max_depth: usize) -> Result<Parser, SmlError> {
        Ok(Parser {
            tokens: tokenize(text)?,
            next: 0,
            max_depth,
        })
    }

    fn peek(&self) -> &(Tok, Pos) {
        // `tokenize` always ends with `End`, and `advance` never moves past it.
        &self.tokens[self.next.min(self.tokens.len() - 1)]
    }

    fn advance(&mut self) -> (Tok, Pos) {
        let token = self.peek().clone();
        if token.0 != Tok::End {
            self.next += 1;
        }
        token
    }

    fn expect_end(&mut self) -> Result<(), SmlError> {
        match self.advance() {
            (Tok::End, _) => Ok(()),
            (tok, pos) => Err(err(
                pos,
                format!("expected the end of the text, found {}", tok.describe()),
            )),
        }
    }

    fn message(&mut self) -> Result<Message, SmlError> {
        // An optional `NAME:` label, as message definition files write.
        if matches!(&self.peek().0, Tok::Word(w) if w.len() > 1 && w.ends_with(':')) {
            self.advance();
        }
        let (tok, pos) = self.advance();
        let Tok::Word(header) = tok else {
            return Err(err(
                pos,
                format!(
                    "expected a message header like S1F1, found {}",
                    tok.describe()
                ),
            ));
        };
        // "S1F1." and "W." are common in logs: a trailing dot ends the message.
        let (header, mut ended) = strip_dot(&header);
        let (stream, function) = parse_header(header).ok_or_else(|| {
            err(
                pos,
                format!("expected a message header like S1F1, found '{header}'"),
            )
        })?;
        let mut w_bit = false;
        let mut body = None;

        if !ended {
            if let (Tok::Word(w), _) = self.peek() {
                let (w, dot) = strip_dot(w);
                if w.eq_ignore_ascii_case("W") {
                    w_bit = true;
                    ended = dot;
                    self.advance();
                }
            }
        }
        if !ended && self.peek().0 == Tok::Open {
            body = Some(self.item(0)?);
        }
        if !ended && matches!(&self.peek().0, Tok::Word(w) if w == ".") {
            self.advance();
        }
        self.expect_end()?;

        Message::new(stream, function, w_bit, body).map_err(|e| err(pos, e.to_string()))
    }

    fn item(&mut self, depth: usize) -> Result<Item, SmlError> {
        let (tok, open_pos) = self.advance();
        if tok != Tok::Open {
            return Err(err(
                open_pos,
                format!("expected '<', found {}", tok.describe()),
            ));
        }
        let (tok, name_pos) = self.advance();
        let Tok::Word(name) = tok else {
            return Err(err(
                name_pos,
                format!(
                    "expected an item format such as L or U4, found {}",
                    tok.describe()
                ),
            ));
        };
        let format = Format::from_sml_name(&name).ok_or_else(|| {
            if name.eq_ignore_ascii_case("V") {
                err(
                    name_pos,
                    "'V' (any format) is a template placeholder, not a value: \
                     use a concrete format such as U4",
                )
            } else {
                err(name_pos, format!("unknown item format '{name}'"))
            }
        })?;

        let count = self.count()?;

        // An optional data item name, `<U4[1] CEID 1000>`: skipped.
        if let (Tok::Word(w), pos) = self.peek() {
            // One or two hex digits could be a byte; longer words (`EAC`) are names.
            if format == Format::Binary
                && w.len() <= 2
                && w.bytes().all(|b| b.is_ascii_hexdigit())
                && is_name(w, format)
            {
                // Old SML dialects write binary in hex without `0x` (`<B FF>`); taking `FF`
                // as a name would silently drop the value.
                return Err(err(
                    *pos,
                    format!("'{w}' is ambiguous in a B item: write a hex byte as 0x{w}"),
                ));
            }
            if is_name(w, format) {
                self.advance();
            }
        }

        let item = if format == Format::List {
            if depth >= self.max_depth {
                return Err(err(
                    open_pos,
                    format!("lists nested deeper than the limit of {}", self.max_depth),
                ));
            }
            let mut items = Vec::new();
            loop {
                match self.peek().0 {
                    Tok::Close => break,
                    Tok::Open => items.push(self.item(depth + 1)?),
                    ref other => {
                        let other = other.describe();
                        return Err(err(
                            self.peek().1,
                            format!("expected '<' or '>' in a list, found {other}"),
                        ));
                    }
                }
            }
            Item::List(items)
        } else {
            self.values(format)?
        };

        let (tok, close_pos) = self.advance();
        if tok != Tok::Close {
            return Err(err(
                close_pos,
                format!("expected '>', found {}", tok.describe()),
            ));
        }
        if let Some(Count { min, max, pos }) = count {
            let len = item.len();
            if min == max && len != min {
                return Err(err(
                    pos,
                    format!("[{min}] does not match the {len} element(s) present"),
                ));
            }
            if !(min..=max).contains(&len) {
                return Err(err(
                    pos,
                    format!("[{min}..{max}] does not allow the {len} element(s) present"),
                ));
            }
        }
        Ok(item)
    }

    /// An optional element count: `[n]`, or a range `[min..max]`.
    fn count(&mut self) -> Result<Option<Count>, SmlError> {
        if self.peek().0 != Tok::OpenBracket {
            return Ok(None);
        }
        let (_, pos) = self.advance();
        let (tok, word_pos) = self.advance();
        let (min, max) = match &tok {
            Tok::Word(w) => match w.split_once("..") {
                Some((min, max)) => match (min.parse::<usize>(), max.parse::<usize>()) {
                    (Ok(min), Ok(max)) if min <= max => Some((min, max)),
                    _ => None,
                },
                None => w.parse::<usize>().ok().map(|n| (n, n)),
            },
            _ => None,
        }
        .ok_or_else(|| {
            err(
                word_pos,
                format!(
                    "expected an element count `n` or `min..max`, found {}",
                    tok.describe()
                ),
            )
        })?;
        let (tok, close_pos) = self.advance();
        if tok != Tok::CloseBracket {
            return Err(err(
                close_pos,
                format!("expected ']', found {}", tok.describe()),
            ));
        }
        Ok(Some(Count { min, max, pos }))
    }

    /// The values of a non-list item, up to (not including) its `>`.
    fn values(&mut self, format: Format) -> Result<Item, SmlError> {
        let mut words: Vec<(Tok, Pos)> = Vec::new();
        while !matches!(self.peek().0, Tok::Close | Tok::End | Tok::Open) {
            words.push(self.advance());
        }

        if format.is_text() {
            let mut values = words.into_iter();
            let encoding = if format == Format::Localized {
                match values.next() {
                    Some((Tok::Word(w), pos)) => integer::<u16>(&w, pos, "a C2 encoding code")?,
                    Some((tok, pos)) => {
                        return Err(err(
                            pos,
                            format!("expected a C2 encoding code, found {}", tok.describe()),
                        ));
                    }
                    None => 0,
                }
            } else {
                0
            };
            let mut bytes = Vec::new();
            for (tok, pos) in values {
                match tok {
                    Tok::Str(s) => bytes.extend(s),
                    Tok::Word(w) => bytes.push(integer::<u8>(&w, pos, "a character code (0-255)")?),
                    other => {
                        return Err(err(
                            pos,
                            format!("unexpected {} in a string item", other.describe()),
                        ));
                    }
                }
            }
            return Ok(match format {
                Format::Ascii => Item::Ascii(bytes),
                Format::Jis8 => Item::Jis8(bytes),
                _ => Item::Localized {
                    encoding,
                    text: bytes,
                },
            });
        }

        let mut texts = Vec::with_capacity(words.len());
        for (tok, pos) in words {
            match tok {
                Tok::Word(w) => texts.push((w, pos)),
                other => {
                    return Err(err(
                        pos,
                        format!("unexpected {} in a {format} item", other.describe()),
                    ));
                }
            }
        }

        fn all<T>(
            texts: &[(String, Pos)],
            parse: impl Fn(&str, Pos) -> Result<T, SmlError>,
        ) -> Result<Vec<T>, SmlError> {
            texts.iter().map(|(w, pos)| parse(w, *pos)).collect()
        }

        Ok(match format {
            Format::Binary => Item::Binary(all(&texts, binary_byte)?),
            Format::Boolean => Item::Boolean(all(&texts, boolean)?),
            Format::I1 => Item::I1(all(&texts, |w, p| integer(w, p, "an I1 (-128 to 127)"))?),
            Format::I2 => Item::I2(all(&texts, |w, p| {
                integer(w, p, "an I2 (-32768 to 32767)")
            })?),
            Format::I4 => Item::I4(all(&texts, |w, p| integer(w, p, "an I4"))?),
            Format::I8 => Item::I8(all(&texts, |w, p| integer(w, p, "an I8"))?),
            Format::U1 => Item::U1(all(&texts, |w, p| integer(w, p, "a U1 (0-255)"))?),
            Format::U2 => Item::U2(all(&texts, |w, p| integer(w, p, "a U2 (0-65535)"))?),
            Format::U4 => Item::U4(all(&texts, |w, p| integer(w, p, "a U4"))?),
            Format::U8 => Item::U8(all(&texts, |w, p| integer(w, p, "a U8"))?),
            Format::F4 => Item::F4(all(&texts, |w, p| float(w, p, "an F4"))?),
            Format::F8 => Item::F8(all(&texts, |w, p| float(w, p, "an F8"))?),
            Format::List | Format::Ascii | Format::Jis8 | Format::Localized => {
                unreachable!("handled above")
            }
        })
    }
}

/// Whether `word`, right after an item's format and count, is a data item name rather than
/// a value: it starts like an identifier and is not a value of `format`.
fn is_name(word: &str, format: Format) -> bool {
    let Some(first) = word.chars().next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_' || first == '$') {
        return false;
    }
    match format {
        Format::Boolean => !["TRUE", "FALSE", "T", "F"]
            .iter()
            .any(|value| word.eq_ignore_ascii_case(value)),
        Format::F4 | Format::F8 => word.parse::<f64>().is_err(),
        _ => true,
    }
}

fn strip_dot(word: &str) -> (&str, bool) {
    match word.strip_suffix('.') {
        Some(rest) if !rest.is_empty() => (rest, true),
        _ => (word, false),
    }
}

/// `S<stream>F<function>`, case-insensitive.
fn parse_header(header: &str) -> Option<(u8, u8)> {
    let rest = header.strip_prefix(['S', 's'])?;
    let f = rest.find(['F', 'f'])?;
    let (stream, function) = (&rest[..f], &rest[f + 1..]);
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(stream) || !digits(function) {
        return None;
    }
    Some((stream.parse().ok()?, function.parse().ok()?))
}

/// A decimal or `0x` hexadecimal integer with an optional sign, range-checked into `T`.
fn integer<T: TryFrom<i128>>(word: &str, pos: Pos, what: &str) -> Result<T, SmlError> {
    let invalid = || err(pos, format!("'{word}' is not {what}"));
    let (negative, digits) = match word.as_bytes().first() {
        Some(b'-') => (true, &word[1..]),
        Some(b'+') => (false, &word[1..]),
        _ => (false, word),
    };
    let magnitude = match digits
        .strip_prefix("0x")
        .or_else(|| digits.strip_prefix("0X"))
    {
        Some(hex) if !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit()) => {
            i128::from_str_radix(hex, 16).ok()
        }
        Some(_) => None,
        None if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) => {
            digits.parse::<i128>().ok()
        }
        None => None,
    }
    .ok_or_else(invalid)?;
    let value = if negative { -magnitude } else { magnitude };
    T::try_from(value).map_err(|_| invalid())
}

fn float<T: FromStr>(word: &str, pos: Pos, what: &str) -> Result<T, SmlError> {
    word.parse::<T>()
        .map_err(|_| err(pos, format!("'{word}' is not {what}")))
}

/// A `B` value: decimal or `0x` hex. Bare hex (`FF`, as old dialects write it) is refused
/// with a hint rather than read as decimal.
fn binary_byte(word: &str, pos: Pos) -> Result<u8, SmlError> {
    integer(word, pos, "a byte (0-255)").map_err(|e| {
        let bare_hex = word.bytes().all(|b| b.is_ascii_hexdigit());
        if bare_hex && !word.bytes().all(|b| b.is_ascii_digit()) {
            err(
                pos,
                format!("'{word}' is not a byte: write a hex byte as 0x{word}"),
            )
        } else {
            e
        }
    })
}

fn boolean(word: &str, pos: Pos) -> Result<bool, SmlError> {
    if word.eq_ignore_ascii_case("TRUE") || word.eq_ignore_ascii_case("T") {
        return Ok(true);
    }
    if word.eq_ignore_ascii_case("FALSE") || word.eq_ignore_ascii_case("F") {
        return Ok(false);
    }
    integer::<u8>(word, pos, "a boolean (TRUE, FALSE or a byte)").map(|b| b != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Item {
        Item::from_sml(text).unwrap_or_else(|e| panic!("{text}: {e}"))
    }

    fn error(text: &str) -> SmlError {
        Item::from_sml(text).unwrap_err()
    }

    #[test]
    fn every_format() {
        assert_eq!(parse("<L>"), Item::empty_list());
        assert_eq!(parse("<L [0]>"), Item::empty_list());
        assert_eq!(parse("<B 0x01 255 0>"), Item::binary(vec![1, 255, 0]));
        assert_eq!(
            parse("<BOOLEAN TRUE false T f 1 0 0xFF>"),
            Item::Boolean(vec![true, false, true, false, true, false, true])
        );
        assert_eq!(parse("<BOOL TRUE>"), Item::boolean(true));
        assert_eq!(parse(r#"<A "ABC">"#), Item::ascii("ABC"));
        assert_eq!(parse(r#"<A>"#), Item::ascii(""));
        assert_eq!(parse(r#"<J 'x'>"#), Item::jis8("x"));
        assert_eq!(parse(r#"<C2 2 "é">"#), Item::utf8("é"));
        assert_eq!(parse(r#"<C2>"#), Item::localized(0, ""));
        assert_eq!(parse("<I1 -128 127>"), Item::I1(vec![-128, 127]));
        assert_eq!(parse("<I2 -32768>"), Item::i2(-32768));
        assert_eq!(parse("<I4 -0x10>"), Item::i4(-16));
        assert_eq!(parse("<I8 -9223372036854775808>"), Item::i8(i64::MIN));
        assert_eq!(parse("<U1 +7>"), Item::u1(7));
        assert_eq!(parse("<U2 0xFFFF>"), Item::u2(0xFFFF));
        assert_eq!(parse("<U4>"), Item::U4(vec![]));
        assert_eq!(parse("<U8 18446744073709551615>"), Item::u8(u64::MAX));
        assert_eq!(parse("<F4 1.5 -2 1e3>"), Item::F4(vec![1.5, -2.0, 1000.0]));
        assert_eq!(
            parse("<F8 NaN inf -inf -0.0>"),
            Item::F8(vec![f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.0])
        );
    }

    #[test]
    fn case_and_whitespace_are_free() {
        assert_eq!(
            parse("  <l[2]\n\t<u4 1><a 'x'>\r\n>  "),
            Item::list([Item::u4(1), Item::ascii("x")])
        );
    }

    #[test]
    fn strings_concatenate_with_character_codes() {
        assert_eq!(parse(r#"<A "AB" 0x0D 10 "C">"#), Item::ascii("AB\r\nC"));
        assert_eq!(
            parse(r#"<A "a\"b\\c\n\r\t\0\x7f'">"#),
            Item::Ascii(b"a\"b\\c\n\r\t\0\x7f'".to_vec())
        );
        assert_eq!(parse(r#"<A 'it''s'>"#), Item::ascii("its"));
        assert_eq!(parse(r#"<A 'say "hi"'>"#), Item::ascii("say \"hi\""));
    }

    #[test]
    fn comments() {
        assert_eq!(
            parse("<L [1] // the SVIDs\n /* first */ <U4 1>>"),
            Item::list([Item::u4(1)])
        );
    }

    #[test]
    fn counts_are_checked() {
        assert_eq!(parse("<U4 [2] 1 2>"), Item::U4(vec![1, 2]));
        assert_eq!(parse(r#"<A [3] "abc">"#), Item::ascii("abc"));
        let e = error("<L [2] <U1 1>>");
        assert_eq!((e.line, e.column), (1, 4));
        assert!(e.message.contains("[2]"), "{e}");
        assert!(Item::from_sml("<U4 [1] 1 2>").is_err());
    }

    #[test]
    fn out_of_range_values() {
        for text in [
            "<U1 256>",
            "<U1 -1>",
            "<I1 128>",
            "<I1 -129>",
            "<U2 65536>",
            "<I2 32768>",
            "<U4 4294967296>",
            "<I4 2147483648>",
            "<U8 18446744073709551616>",
            "<I8 9223372036854775808>",
            "<B 256>",
            "<BOOLEAN 2x>",
            "<C2 65536 \"\">",
            "<U4 1.5>",
            "<U4 0x>",
            "<U4 0xG>",
            "<U4 ->",
            "<F4 one two>",
            "<U4 NAME 1 OTHER>",
            "<A 300>",
            "<U4 999999999999999999999999999999999999999999999>",
        ] {
            assert!(Item::from_sml(text).is_err(), "{text} should fail");
        }
    }

    #[test]
    fn error_positions() {
        let e = error("<L [1]\n  <U9 1>\n>");
        assert_eq!((e.line, e.column), (2, 4));
        assert!(e.message.contains("U9"));

        let e = error("<U4 1");
        assert!(e.message.contains("'>'"), "{e}");

        let e = error("<A \"abc");
        assert_eq!((e.line, e.column), (1, 4));
        assert!(e.message.contains("unterminated"));

        let e = error(r#"<A "\q">"#);
        assert!(e.message.contains("escape"));

        let e = error(r#"<A "\x4">"#);
        assert!(e.message.contains("hex"));

        assert!(error("/* never closed").message.contains("comment"));
        assert!(error("").message.contains("'<'"));
        assert!(error("<U4 1> <U4 2>").message.contains("end of the text"));
        assert!(error("<L <U4 1> x>").message.contains("in a list"));
        assert!(error("<U4 <U4 1>>").message.contains("'>'"));
        assert!(error("<U4 \"1\">").message.contains("string"));
        assert!(error("<C2 \"x\">").message.contains("encoding"));
        assert!(error("<>").message.contains("format"));
        assert!(error("<L [x]>").message.contains("count"));
        assert!(error("<L [1 <U1 1>>").message.contains("']'"));
    }

    #[test]
    fn depth_limit() {
        let nested = |n: usize| format!("{}{}", "<L ".repeat(n), ">".repeat(n));
        let limits = DecodeLimits {
            max_depth: 3,
            ..DecodeLimits::DEFAULT
        };
        assert!(Item::from_sml_with(&nested(3), limits).is_ok());
        let e = Item::from_sml_with(&nested(4), limits).unwrap_err();
        assert!(e.message.contains("deeper"), "{e}");
        assert!(Item::from_sml(&nested(64)).is_ok());
        assert!(Item::from_sml(&nested(65)).is_err());
    }

    #[test]
    fn messages() {
        let m = Message::from_sml("S1F3 W <L [1] <U4 1>> .").unwrap();
        assert_eq!((m.stream(), m.function(), m.w_bit()), (1, 3, true));
        assert_eq!(m.body(), Some(&Item::list([Item::u4(1)])));

        for text in ["S1F1 W .", "S1F1 W.", "s1f1 w", "S1F1 W\n."] {
            let m = Message::from_sml(text).unwrap_or_else(|e| panic!("{text}: {e}"));
            assert_eq!(
                (m.stream(), m.function(), m.w_bit(), m.body()),
                (1, 1, true, None),
                "{text}"
            );
        }
        for text in ["S6F12 <B 0>.", "S6F12 <B 0>", "S6F12\n<B 0>\n."] {
            let m = Message::from_sml(text).unwrap_or_else(|e| panic!("{text}: {e}"));
            assert_eq!(
                (m.w_bit(), m.body()),
                (false, Some(&Item::binary_byte(0))),
                "{text}"
            );
        }
        assert_eq!(Message::from_sml("S2F17.").unwrap().function(), 17);
        assert_eq!(Message::from_sml("S127F255").unwrap().function(), 255);
    }

    #[test]
    fn bad_messages() {
        for text in [
            "",
            "S1",
            "SxF1",
            "S1F",
            "F1",
            "S1F1 X",
            "S1F1 W W",
            "S128F1",
            "S1F256",
            "S1F1 . .",
            "S1F1. <U1 1>",
            "S1F1 W. <U1 1>",
            "S1F1 <U1 1> <U1 2>",
            "S-1F1",
            "S1F+1",
        ] {
            assert!(Message::from_sml(text).is_err(), "{text:?} should fail");
        }
        let e = Message::from_sml("S128F1").unwrap_err();
        assert!(e.message.contains("128"), "{e}");
    }

    #[test]
    fn named_definition_dialect() {
        // As message definition files write messages: a label, `*` comments, item names,
        // property blocks.
        let text = r#"EVENT_LOT_STARTED: S6F11 W  * Event report send
<L[3] L3
  <U4[1] DATAID  10> * Data ID
  <U4[1] CEID {Alias="CEID" Note='a } in quotes'} 1000> * Collection event ID
  <L[1] eventreports
    <L[2] EventReport
      <U4[1] RPTID  100> * Report ID
      <L[3] V
        <A[8] $LOTID 'LOT-0001'>
        <BL[1] ENABLED TRUE>
        <F4 TEMP inf>
      >
    >
  >
>
."#;
        let m = Message::from_sml(text).unwrap();
        assert_eq!((m.stream(), m.function(), m.w_bit()), (6, 11, true));
        assert_eq!(
            m.body().unwrap().to_string(),
            r#"<L [3] <U4 10> <U4 1000> <L [1] <L [2] <U4 100> <L [3] <A "LOT-0001"> <BOOLEAN TRUE> <F4 inf>>>>>"#
        );
    }

    #[test]
    fn names_are_told_apart_from_values() {
        assert_eq!(parse("<A MDLN>"), Item::ascii(""));
        assert_eq!(parse("<A MDLN 'X'>"), Item::ascii("X"));
        assert_eq!(parse("<B ACKC6 0>"), Item::binary_byte(0));
        assert_eq!(parse("<B 0x00>"), Item::binary_byte(0));
        assert_eq!(parse("<U4 _ID 7>"), Item::u4(7));
        // Boolean and float value words are values, not names.
        assert_eq!(parse("<BOOLEAN T>"), Item::boolean(true));
        assert_eq!(parse("<BOOLEAN F>"), Item::boolean(false));
        assert_eq!(parse("<BOOLEAN FLAG F>"), Item::boolean(false));
        assert_eq!(parse("<F8 NaN>"), Item::f8(f64::NAN));
        assert_eq!(parse("<F8 inf>"), Item::f8(f64::INFINITY));
        // Only one name.
        assert!(Item::from_sml("<U4 A B 1>").is_err());
    }

    #[test]
    fn template_items_are_refused() {
        let e = error("<V[0] SVID >");
        assert!(e.message.contains("template"), "{e}");
        // A count with no values is a template too: it does not match.
        assert!(error("<B[1] SFCD >").message.contains("[1]"));
        assert!(error("<U4 {never closed>").message.contains("property"));
        assert!(error("<U4 1 }>").message.contains("'}'"));
    }

    #[test]
    fn single_quotes_are_literal() {
        // A recipe path: the count proves the backslashes are characters.
        assert_eq!(
            parse(r"<A[23] $PPID 'Recipes\Line1\Etch-02_A'>"),
            Item::ascii(r"Recipes\Line1\Etch-02_A")
        );
        assert_eq!(parse(r"<A 'C:\new\temp'>"), Item::ascii(r"C:\new\temp"));
        assert_eq!(parse(r#"<A "C:\\new">"#), Item::ascii(r"C:\new"));
        assert_eq!(parse(r#"<A 'a"b'>"#), Item::ascii("a\"b"));
    }

    #[test]
    fn count_ranges() {
        assert_eq!(parse("<A [1..8] 'MYSTRING'>"), Item::ascii("MYSTRING"));
        assert_eq!(parse("<U4 [0..2]>"), Item::U4(vec![]));
        assert!(
            error("<A [1..7] 'MYSTRING'>")
                .message
                .contains("does not allow")
        );
        assert!(error("<A [1..8] ''>").message.contains("does not allow"));
        assert!(error("<A [8..1] 'x'>").message.contains("count"));
        assert!(error("<A [1..] 'x'>").message.contains("count"));
        assert!(error("<A [..1] 'x'>").message.contains("count"));
    }

    #[test]
    fn binary_without_0x_is_decimal() {
        // Definition files write ACK codes such as 128 and 255 in decimal; hex needs 0x.
        assert_eq!(parse("<B 10 0x10 255>"), Item::binary(vec![10, 16, 255]));
        // Old dialects' bare hex is refused, never misread as a name or a decimal.
        assert!(error("<B FF>").message.contains("0xFF"));
        assert!(error("<B[1] ACKC6 AB>").message.contains("0xAB"));
        assert!(Item::from_sml("<B 1F>").is_err());
        assert_eq!(parse("<B ACKC6 0>"), Item::binary_byte(0));
        // EAC (a real E5 data item) is all hex letters, but too long to be one byte.
        assert_eq!(parse("<B[1] EAC 0>"), Item::binary_byte(0));
    }

    #[test]
    fn labels() {
        assert_eq!(Message::from_sml("R: S1F1 W").unwrap().function(), 1);
        assert!(Message::from_sml(": S1F1 W").is_err());
        assert!(Message::from_sml("A: B: S1F1").is_err());
    }

    #[test]
    fn from_str() {
        let item: Item = "<U1 1>".parse().unwrap();
        assert_eq!(item, Item::u1(1));
        let message: Message = "S1F1 W".parse().unwrap();
        assert!(message.w_bit());
    }
}
