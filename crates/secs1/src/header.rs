//! The 10-byte SECS-I block header (SEMI E4 §6).

use std::fmt;

/// The highest device id: the field has 15 bits (E4 §6.3).
pub const MAX_DEVICE_ID: u16 = 0x7FFF;

/// The highest block number: the field has 15 bits (E4 §6.7).
pub const MAX_BLOCK_NUMBER: u16 = 0x7FFF;

/// The header every block starts with (E4 Figure 3):
///
/// ```text
/// byte 0  R | device id, upper 7 bits
/// byte 1      device id, lower 8 bits
/// byte 2  W | stream (upper message id)
/// byte 3      function (lower message id)
/// byte 4  E | block number, upper 7 bits
/// byte 5      block number, lower 8 bits
/// byte 6-9    system bytes
/// ```
///
/// ```
/// use secs1::Header;
///
/// let h = Header::new(false, 1, 1, 3, true, 0x0000_0007);
/// assert_eq!(h.to_bytes(), [0x00, 0x01, 0x81, 0x03, 0x80, 0x01, 0, 0, 0, 7]);
/// assert_eq!(Header::from_bytes(h.to_bytes()), h);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Header {
    /// R-bit: 0 for a message to the equipment, 1 for a message to the host (E4 §6.2).
    pub r_bit: bool,
    /// The equipment's device id, 0–32767: the destination when R is 0, the source when R
    /// is 1 (E4 §6.3).
    pub device_id: u16,
    /// W-bit: the sender of a primary expects a reply (E4 §6.4).
    pub w_bit: bool,
    /// The upper message id, which SECS-II calls the stream (0–127).
    pub stream: u8,
    /// The lower message id, which SECS-II calls the function. Odd: primary; even:
    /// secondary (E4 §6.5).
    pub function: u8,
    /// E-bit: this is the last block of its message (E4 §6.6).
    pub e_bit: bool,
    /// The block number: 1 for the first block, 0 or 1 for a single-block message (E4 §6.7).
    pub block_number: u16,
    /// The system bytes, the same in every block of a message and in its reply (E4 §6.8).
    pub system_bytes: u32,
}

impl Header {
    /// The header length.
    pub const LEN: usize = 10;

    /// The header of a single-block message: block 1, E-bit set.
    pub fn new(
        r_bit: bool,
        device_id: u16,
        stream: u8,
        function: u8,
        w_bit: bool,
        system_bytes: u32,
    ) -> Header {
        Header {
            r_bit,
            device_id,
            w_bit,
            stream,
            function,
            e_bit: true,
            block_number: 1,
            system_bytes,
        }
    }

    /// The wire bytes. Values above a field's width are truncated to it.
    pub fn to_bytes(&self) -> [u8; Header::LEN] {
        let [dev_hi, dev_lo] = (self.device_id & MAX_DEVICE_ID).to_be_bytes();
        let [blk_hi, blk_lo] = (self.block_number & MAX_BLOCK_NUMBER).to_be_bytes();
        let [s0, s1, s2, s3] = self.system_bytes.to_be_bytes();
        [
            u8::from(self.r_bit) << 7 | dev_hi,
            dev_lo,
            u8::from(self.w_bit) << 7 | (self.stream & 0x7F),
            self.function,
            u8::from(self.e_bit) << 7 | blk_hi,
            blk_lo,
            s0,
            s1,
            s2,
            s3,
        ]
    }

    /// Reads a header.
    pub fn from_bytes(b: [u8; Header::LEN]) -> Header {
        Header {
            r_bit: b[0] & 0x80 != 0,
            device_id: u16::from_be_bytes([b[0] & 0x7F, b[1]]),
            w_bit: b[2] & 0x80 != 0,
            stream: b[2] & 0x7F,
            function: b[3],
            e_bit: b[4] & 0x80 != 0,
            block_number: u16::from_be_bytes([b[4] & 0x7F, b[5]]),
            system_bytes: u32::from_be_bytes([b[6], b[7], b[8], b[9]]),
        }
    }

    /// Whether the block belongs to a primary message (odd function).
    pub fn is_primary(&self) -> bool {
        self.function % 2 == 1
    }

    /// Whether this can be the first block of a message: block number 0 or 1.
    pub fn is_first_block(&self) -> bool {
        self.block_number <= 1
    }
}

impl fmt::Display for Header {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "S{}F{}{} R={} device {} block {}{} system {:#010x}",
            self.stream,
            self.function,
            if self.w_bit { " W" } else { "" },
            u8::from(self.r_bit),
            self.device_id,
            self.block_number,
            if self.e_bit { " E" } else { "" },
            self.system_bytes,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn layout_follows_e4_figure_3() {
        let h = Header {
            r_bit: true,
            device_id: 0x1234,
            w_bit: true,
            stream: 6,
            function: 11,
            e_bit: false,
            block_number: 0x0203,
            system_bytes: 0xAABB_CCDD,
        };
        assert_eq!(
            h.to_bytes(),
            [0x92, 0x34, 0x86, 0x0B, 0x02, 0x03, 0xAA, 0xBB, 0xCC, 0xDD]
        );
        assert!(h.is_primary());
        assert!(!h.is_first_block());
        assert!(!Header { function: 12, ..h }.is_primary());
    }

    #[test]
    fn display_names_every_field() {
        let h = Header::new(false, 1, 1, 3, true, 7);
        assert_eq!(
            h.to_string(),
            "S1F3 W R=0 device 1 block 1 E system 0x00000007"
        );
    }

    proptest! {
        #[test]
        fn bytes_round_trip(bytes in any::<[u8; 10]>()) {
            prop_assert_eq!(Header::from_bytes(bytes).to_bytes(), bytes);
        }
    }
}
