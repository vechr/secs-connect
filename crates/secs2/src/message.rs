//! [`Message`]: a stream/function pair, the W-bit and an optional body.

use crate::{DecodeLimits, EncodeError, Error, Item, StreamOutOfRange};

/// A SECS-II message, `SxFy`: what the transport (HSMS, SECS-I) carries, without the
/// transport's own header fields (session/device id, system bytes).
///
/// - **Stream** 0–127 groups related messages (S1 equipment status, S2 equipment control,
///   S5 alarms, S6 data collection, …). It shares its header byte with the W-bit, hence 7 bits.
/// - **Function** 0–255 is the message within the stream. Odd functions are primaries,
///   even functions their replies (`SxF(y+1)`), and function 0 aborts a transaction.
/// - **W-bit** set on a primary means "a reply is expected".
/// - **Body** is one [`Item`], or nothing (S1F1 has no body).
///
/// ```
/// use secs2::{Item, Message};
///
/// let s1f3 = Message::new(1, 3, true, Some(Item::list([Item::u4(1001)]))).unwrap();
/// assert_eq!(s1f3.to_string(), "S1F3 W <L [1] <U4 1001>> .");
/// assert!(s1f3.is_primary());
/// assert_eq!(s1f3.reply_function(), Some(4));
///
/// let bytes = s1f3.encode_body().unwrap();
/// let back = Message::decode_body(1, 3, true, &bytes).unwrap();
/// assert_eq!(back, s1f3);
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    stream: u8,
    function: u8,
    w_bit: bool,
    body: Option<Item>,
}

impl Message {
    /// The highest stream number: the stream has 7 bits.
    pub const MAX_STREAM: u8 = 127;

    /// A message.
    ///
    /// # Errors
    ///
    /// [`StreamOutOfRange`] when `stream` is above 127.
    pub fn new(
        stream: u8,
        function: u8,
        w_bit: bool,
        body: Option<Item>,
    ) -> Result<Message, StreamOutOfRange> {
        if stream > Message::MAX_STREAM {
            return Err(StreamOutOfRange(stream));
        }
        Ok(Message {
            stream,
            function,
            w_bit,
            body,
        })
    }

    /// The reply to this message, `SxF(y+1)` with the W-bit clear.
    ///
    /// Returns `None` when this is not a primary (function even, including 0) or when the
    /// function is 255, whose reply number does not exist.
    ///
    /// ```
    /// use secs2::{Item, Message};
    /// let s1f1 = Message::new(1, 1, true, None).unwrap();
    /// let s1f2 = s1f1.reply(Some(Item::empty_list())).unwrap();
    /// assert_eq!(s1f2.to_string(), "S1F2 <L [0]> .");
    /// ```
    pub fn reply(&self, body: Option<Item>) -> Option<Message> {
        Some(Message {
            stream: self.stream,
            function: self.reply_function()?,
            w_bit: false,
            body,
        })
    }

    /// The abort message for this message's stream, `SxF0`, with no body.
    pub fn abort(&self) -> Message {
        Message {
            stream: self.stream,
            function: 0,
            w_bit: false,
            body: None,
        }
    }

    /// The stream, 0–127.
    pub fn stream(&self) -> u8 {
        self.stream
    }

    /// The function, 0–255.
    pub fn function(&self) -> u8 {
        self.function
    }

    /// Whether a reply is expected.
    pub fn w_bit(&self) -> bool {
        self.w_bit
    }

    /// Sets or clears the W-bit.
    pub fn set_w_bit(&mut self, w_bit: bool) {
        self.w_bit = w_bit;
    }

    /// The body, if any.
    pub fn body(&self) -> Option<&Item> {
        self.body.as_ref()
    }

    /// The body, mutably.
    pub fn body_mut(&mut self) -> Option<&mut Item> {
        self.body.as_mut()
    }

    /// Replaces the body and returns the old one.
    pub fn set_body(&mut self, body: Option<Item>) -> Option<Item> {
        std::mem::replace(&mut self.body, body)
    }

    /// Takes the body out of the message.
    pub fn into_body(self) -> Option<Item> {
        self.body
    }

    /// Whether this is a primary message: an odd function.
    pub fn is_primary(&self) -> bool {
        self.function % 2 == 1
    }

    /// Whether this is a reply: an even function other than 0.
    pub fn is_reply(&self) -> bool {
        self.function != 0 && self.function % 2 == 0
    }

    /// Whether this is an abort, `SxF0`.
    pub fn is_abort(&self) -> bool {
        self.function == 0
    }

    /// The function number of this primary's reply, or `None` (see [`reply`](Message::reply)).
    pub fn reply_function(&self) -> Option<u8> {
        if self.is_primary() {
            self.function.checked_add(1)
        } else {
            None
        }
    }

    /// The `SxFy` name, without the W-bit.
    pub fn name(&self) -> String {
        format!("S{}F{}", self.stream, self.function)
    }

    /// The encoded body: the item's bytes, or nothing when there is no body.
    ///
    /// # Errors
    ///
    /// As [`Item::to_bytes`].
    pub fn encode_body(&self) -> Result<Vec<u8>, EncodeError> {
        match &self.body {
            Some(item) => item.to_bytes(),
            None => Ok(Vec::new()),
        }
    }

    /// A message from its header fields and encoded body, with [`DecodeLimits::DEFAULT`].
    /// An empty `body` means no body.
    ///
    /// # Errors
    ///
    /// [`Error::StreamOutOfRange`] or [`Error::Decode`].
    pub fn decode_body(
        stream: u8,
        function: u8,
        w_bit: bool,
        body: &[u8],
    ) -> Result<Message, Error> {
        Message::decode_body_with(stream, function, w_bit, body, DecodeLimits::DEFAULT)
    }

    /// As [`decode_body`](Message::decode_body), with explicit limits.
    ///
    /// # Errors
    ///
    /// [`Error::StreamOutOfRange`] or [`Error::Decode`].
    pub fn decode_body_with(
        stream: u8,
        function: u8,
        w_bit: bool,
        body: &[u8],
        limits: DecodeLimits,
    ) -> Result<Message, Error> {
        let item = if body.is_empty() {
            None
        } else {
            Some(Item::decode_with(body, limits)?)
        };
        Ok(Message::new(stream, function, w_bit, item)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_range() {
        assert!(Message::new(127, 0, false, None).is_ok());
        assert_eq!(
            Message::new(128, 1, false, None),
            Err(StreamOutOfRange(128))
        );
        assert_eq!(
            Message::decode_body(200, 1, false, &[]),
            Err(Error::StreamOutOfRange(StreamOutOfRange(200)))
        );
    }

    #[test]
    fn primary_reply_abort() {
        let m = |f| Message::new(6, f, false, None).unwrap();
        assert!(m(11).is_primary() && !m(11).is_reply() && !m(11).is_abort());
        assert!(m(12).is_reply() && !m(12).is_primary());
        assert!(m(0).is_abort() && !m(0).is_reply() && !m(0).is_primary());
        assert_eq!(m(11).reply_function(), Some(12));
        assert_eq!(m(12).reply_function(), None);
        assert_eq!(m(0).reply_function(), None);
        assert_eq!(m(255).reply_function(), None);
        assert_eq!(m(255).reply(None), None);
        assert_eq!(m(11).abort().name(), "S6F0");
    }

    #[test]
    fn reply_clears_w_bit() {
        let primary = Message::new(1, 13, true, Some(Item::empty_list())).unwrap();
        let reply = primary.reply(None).unwrap();
        assert_eq!(
            (reply.stream(), reply.function(), reply.w_bit()),
            (1, 14, false)
        );
        assert_eq!(reply.body(), None);
    }

    #[test]
    fn empty_body_round_trip() {
        let m = Message::new(1, 1, true, None).unwrap();
        assert_eq!(m.encode_body().unwrap(), Vec::<u8>::new());
        assert_eq!(Message::decode_body(1, 1, true, &[]).unwrap(), m);
    }

    #[test]
    fn body_accessors() {
        let mut m = Message::new(2, 41, true, None).unwrap();
        assert_eq!(m.set_body(Some(Item::u1(1))), None);
        if let Some(Item::U1(v)) = m.body_mut() {
            v.push(2);
        }
        assert_eq!(m.body(), Some(&Item::U1(vec![1, 2])));
        m.set_w_bit(false);
        assert!(!m.w_bit());
        assert_eq!(m.into_body(), Some(Item::U1(vec![1, 2])));
    }

    #[test]
    fn decode_errors_surface() {
        assert!(matches!(
            Message::decode_body(1, 4, false, &[0x01]),
            Err(Error::Decode(_))
        ));
    }
}
