//! Blocks: what the block transfer protocol moves (SEMI E4 §5–§7.2), and the handshake
//! codes around them.

use std::fmt;

use crate::header::{Header, MAX_BLOCK_NUMBER};

/// "Request to Send" (E4 Table 2).
pub const ENQ: u8 = 0x05;
/// "Ready to Receive".
pub const EOT: u8 = 0x04;
/// "Correct Reception".
pub const ACK: u8 = 0x06;
/// "Incorrect Reception".
pub const NAK: u8 = 0x15;

/// The most data one block carries after its header (E4 §7.2.1).
pub const MAX_BLOCK_DATA: usize = 244;

/// The longest message body: 244 bytes in each of 32,767 blocks (E4 §7.2.1).
pub const MAX_MESSAGE_LENGTH: usize = MAX_BLOCK_DATA * MAX_BLOCK_NUMBER as usize;

/// One block: a header and up to 244 bytes of message data.
///
/// On the line it is sent as a length byte (header plus data, 10–254), the header, the
/// data, and a 16-bit checksum, high byte first (E4 §5.6–5.7):
///
/// ```
/// use secs1::{Block, Header};
///
/// let block = Block { header: Header::new(false, 0, 1, 1, true, 1), data: vec![] };
/// assert_eq!(
///     block.to_bytes(),
///     [10, 0x00, 0x00, 0x81, 0x01, 0x80, 0x01, 0, 0, 0, 1, 0x01, 0x04]
/// );
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    /// The header.
    pub header: Header,
    /// The message data this block carries, at most [`MAX_BLOCK_DATA`] bytes.
    pub data: Vec<u8>,
}

/// Why received bytes are not a block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockError {
    /// The length byte is outside 10–254 (E4 §5.6).
    Length(u8),
    /// The received checksum differs from the computed one (E4 §5.7).
    Checksum {
        /// The checksum the bytes add up to.
        computed: u16,
        /// The checksum that was sent.
        received: u16,
    },
}

impl fmt::Display for BlockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BlockError::Length(n) => write!(f, "block length {n} is outside 10-254"),
            BlockError::Checksum { computed, received } => write!(
                f,
                "checksum {received:#06x} received, {computed:#06x} computed"
            ),
        }
    }
}

impl std::error::Error for BlockError {}

/// The checksum of a block: the sum of its header and data bytes, modulo 2¹⁶ (E4 §5.7).
pub fn checksum(bytes: &[u8]) -> u16 {
    bytes
        .iter()
        .fold(0u16, |sum, &b| sum.wrapping_add(u16::from(b)))
}

/// Whether `n` is a legal length byte: 10 (a header only) to 254.
pub fn valid_length(n: u8) -> bool {
    (Header::LEN as u8..=(Header::LEN + MAX_BLOCK_DATA) as u8).contains(&n)
}

impl Block {
    /// The bytes sent after EOT: length, header, data, checksum.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(1 + Header::LEN + self.data.len() + 2);
        out.push((Header::LEN + self.data.len()) as u8);
        out.extend_from_slice(&self.header.to_bytes());
        out.extend_from_slice(&self.data);
        let sum = checksum(&out[1..]);
        out.extend_from_slice(&sum.to_be_bytes());
        out
    }

    /// Reads the bytes that follow a length byte: header, data and the two checksum bytes.
    ///
    /// ```
    /// use secs1::Block;
    ///
    /// let wire = [10, 0x00, 0x00, 0x81, 0x01, 0x80, 0x01, 0, 0, 0, 1, 0x01, 0x04];
    /// let block = Block::from_bytes(&wire[1..]).unwrap();
    /// assert_eq!((block.header.stream, block.header.function), (1, 1));
    /// ```
    ///
    /// # Errors
    ///
    /// [`BlockError::Length`] when the header and data are not 10–254 bytes,
    /// [`BlockError::Checksum`] when the checksum does not match.
    pub fn from_bytes(bytes: &[u8]) -> Result<Block, BlockError> {
        let n = bytes.len().saturating_sub(2);
        let length = u8::try_from(n).unwrap_or(u8::MAX);
        if bytes.len() < 2 || !valid_length(length) || usize::from(length) != n {
            return Err(BlockError::Length(length));
        }
        let (content, sum) = bytes.split_at(n);
        let received = u16::from_be_bytes([sum[0], sum[1]]);
        let computed = checksum(content);
        if received != computed {
            return Err(BlockError::Checksum { computed, received });
        }
        let (header, data) = content.split_at(Header::LEN);
        Ok(Block {
            header: Header::from_bytes(header.try_into().expect("ten bytes")),
            data: data.to_vec(),
        })
    }

    /// Divides a message body into blocks (E4 §7.2.2): every block but the last full, block
    /// numbers from 1, the E-bit on the last. An empty body is one header-only block.
    ///
    /// `header` gives every field but the block number and E-bit.
    ///
    /// ```
    /// use secs1::{Block, Header};
    ///
    /// let blocks = Block::split(Header::new(false, 0, 6, 11, true, 9), &[0u8; 500]);
    /// let shape: Vec<_> = blocks.iter()
    ///     .map(|b| (b.header.block_number, b.header.e_bit, b.data.len()))
    ///     .collect();
    /// assert_eq!(shape, [(1, false, 244), (2, false, 244), (3, true, 12)]);
    /// ```
    ///
    /// # Panics
    ///
    /// When `body` is longer than [`MAX_MESSAGE_LENGTH`].
    pub fn split(header: Header, body: &[u8]) -> Vec<Block> {
        assert!(
            body.len() <= MAX_MESSAGE_LENGTH,
            "a SECS-I message body is at most {MAX_MESSAGE_LENGTH} bytes"
        );
        if body.is_empty() {
            return vec![Block {
                header: Header {
                    block_number: 1,
                    e_bit: true,
                    ..header
                },
                data: Vec::new(),
            }];
        }
        let count = body.len().div_ceil(MAX_BLOCK_DATA);
        body.chunks(MAX_BLOCK_DATA)
            .enumerate()
            .map(|(i, chunk)| Block {
                header: Header {
                    block_number: (i + 1) as u16,
                    e_bit: i + 1 == count,
                    ..header
                },
                data: chunk.to_vec(),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn handshake_codes_are_the_ascii_ones() {
        assert_eq!((ENQ, EOT, ACK, NAK), (0x05, 0x04, 0x06, 0x15));
    }

    #[test]
    fn s1f1_to_device_7_as_in_the_docs() {
        // docs/reference/secs1.md, "The block".
        let block = Block {
            header: Header::new(false, 7, 1, 1, true, 1),
            data: Vec::new(),
        };
        assert_eq!(
            block.to_bytes(),
            [
                0x0A, 0x00, 0x07, 0x81, 0x01, 0x80, 0x01, 0, 0, 0, 1, 0x01, 0x0B
            ]
        );
    }

    #[test]
    fn checksum_wraps_at_16_bits() {
        assert_eq!(checksum(&[0xFF; 257]), 0xFFu16.wrapping_mul(257));
        assert_eq!(checksum(&[]), 0);
    }

    #[test]
    fn lengths() {
        assert!(!valid_length(9));
        assert!(valid_length(10));
        assert!(valid_length(254));
        assert!(!valid_length(255));
    }

    #[test]
    fn bad_bytes_are_refused() {
        let good = Block {
            header: Header::new(true, 3, 1, 2, false, 5),
            data: vec![1, 2, 3],
        }
        .to_bytes();
        assert!(Block::from_bytes(&good[1..]).is_ok());

        let mut corrupt = good.clone();
        corrupt[5] ^= 0x01;
        assert!(matches!(
            Block::from_bytes(&corrupt[1..]),
            Err(BlockError::Checksum { .. })
        ));
        assert_eq!(Block::from_bytes(&[0; 5]), Err(BlockError::Length(3)));
        assert_eq!(Block::from_bytes(&[0; 300]), Err(BlockError::Length(255)));
    }

    #[test]
    fn empty_body_is_one_header_only_block() {
        let blocks = Block::split(Header::new(false, 1, 1, 1, true, 1), &[]);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].to_bytes()[0], 10);
        assert!(blocks[0].header.e_bit);
    }

    #[test]
    fn exactly_full_blocks() {
        let blocks = Block::split(Header::new(false, 1, 7, 3, true, 1), &[7; 488]);
        assert_eq!(blocks.len(), 2);
        assert!(blocks.iter().all(|b| b.data.len() == 244));
        assert!(!blocks[0].header.e_bit && blocks[1].header.e_bit);
        assert_eq!(blocks[1].to_bytes()[0], 254);
    }

    proptest! {
        #[test]
        fn split_and_reassemble(body in proptest::collection::vec(any::<u8>(), 0..2000)) {
            let blocks = Block::split(Header::new(true, 9, 6, 11, true, 42), &body);
            let mut joined = Vec::new();
            for (i, block) in blocks.iter().enumerate() {
                let wire = block.to_bytes();
                let parsed = Block::from_bytes(&wire[1..]).unwrap();
                prop_assert_eq!(&parsed, block);
                prop_assert_eq!(usize::from(parsed.header.block_number), i + 1);
                prop_assert_eq!(parsed.header.e_bit, i + 1 == blocks.len());
                joined.extend_from_slice(&parsed.data);
            }
            prop_assert_eq!(joined, body);
        }
    }
}
