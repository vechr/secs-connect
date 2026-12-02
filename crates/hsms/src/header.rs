//! The 10-byte HSMS message header (SEMI E37 §8.2) and the codes carried in it.

use std::fmt;

/// The session id control messages carry: all one bits (E37.1 §8.1).
pub const CONTROL_SESSION_ID: u16 = 0xFFFF;

/// The highest device id: the session id of a data message has 15 bits (E37.1 §8.1).
pub const MAX_DEVICE_ID: u16 = 0x7FFF;

/// The presentation type for SECS-II encoded bodies, the only one HSMS-SS allows.
pub const PTYPE_SECS2: u8 = 0;

/// The session type: what kind of HSMS message a header belongs to (E37 Table 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SType {
    /// 0: a SECS-II data message.
    Data,
    /// 1: Select.req.
    SelectReq,
    /// 2: Select.rsp.
    SelectRsp,
    /// 3: Deselect.req (not used in HSMS-SS).
    DeselectReq,
    /// 4: Deselect.rsp (not used in HSMS-SS).
    DeselectRsp,
    /// 5: Linktest.req.
    LinktestReq,
    /// 6: Linktest.rsp.
    LinktestRsp,
    /// 7: Reject.req.
    RejectReq,
    /// 9: Separate.req.
    SeparateReq,
    /// Any other value: reserved or user-defined, not permitted in HSMS-SS.
    Other(u8),
}

impl SType {
    /// The wire value.
    pub fn code(self) -> u8 {
        match self {
            SType::Data => 0,
            SType::SelectReq => 1,
            SType::SelectRsp => 2,
            SType::DeselectReq => 3,
            SType::DeselectRsp => 4,
            SType::LinktestReq => 5,
            SType::LinktestRsp => 6,
            SType::RejectReq => 7,
            SType::SeparateReq => 9,
            SType::Other(code) => code,
        }
    }

    /// The SType for a wire value.
    pub fn from_code(code: u8) -> SType {
        match code {
            0 => SType::Data,
            1 => SType::SelectReq,
            2 => SType::SelectRsp,
            3 => SType::DeselectReq,
            4 => SType::DeselectRsp,
            5 => SType::LinktestReq,
            6 => SType::LinktestRsp,
            7 => SType::RejectReq,
            9 => SType::SeparateReq,
            other => SType::Other(other),
        }
    }

    /// Whether this is a response to a control request (Select/Deselect/Linktest .rsp).
    pub fn is_control_response(self) -> bool {
        matches!(
            self,
            SType::SelectRsp | SType::DeselectRsp | SType::LinktestRsp
        )
    }
}

impl fmt::Display for SType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SType::Data => f.write_str("Data"),
            SType::SelectReq => f.write_str("Select.req"),
            SType::SelectRsp => f.write_str("Select.rsp"),
            SType::DeselectReq => f.write_str("Deselect.req"),
            SType::DeselectRsp => f.write_str("Deselect.rsp"),
            SType::LinktestReq => f.write_str("Linktest.req"),
            SType::LinktestRsp => f.write_str("Linktest.rsp"),
            SType::RejectReq => f.write_str("Reject.req"),
            SType::SeparateReq => f.write_str("Separate.req"),
            SType::Other(code) => write!(f, "SType {code}"),
        }
    }
}

/// The SelectStatus of a Select.rsp, header byte 3 (E37 Table 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SelectStatus {
    /// 0: communication established.
    Ok,
    /// 1: communication already active.
    AlreadyActive,
    /// 2: connection not ready.
    NotReady,
    /// 3: connect exhaust: the entity accepts no more connections.
    Exhausted,
    /// Any other value (4–127 reserved, 128–255 entity-specific).
    Other(u8),
}

impl SelectStatus {
    /// The wire value.
    pub fn code(self) -> u8 {
        match self {
            SelectStatus::Ok => 0,
            SelectStatus::AlreadyActive => 1,
            SelectStatus::NotReady => 2,
            SelectStatus::Exhausted => 3,
            SelectStatus::Other(code) => code,
        }
    }

    /// The status for a wire value.
    pub fn from_code(code: u8) -> SelectStatus {
        match code {
            0 => SelectStatus::Ok,
            1 => SelectStatus::AlreadyActive,
            2 => SelectStatus::NotReady,
            3 => SelectStatus::Exhausted,
            other => SelectStatus::Other(other),
        }
    }
}

impl fmt::Display for SelectStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SelectStatus::Ok => f.write_str("0 (communication established)"),
            SelectStatus::AlreadyActive => f.write_str("1 (communication already active)"),
            SelectStatus::NotReady => f.write_str("2 (connection not ready)"),
            SelectStatus::Exhausted => f.write_str("3 (connect exhaust)"),
            SelectStatus::Other(code) => write!(f, "{code}"),
        }
    }
}

/// The reason code of a Reject.req, header byte 3 (E37 Table 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RejectReason {
    /// 1: the SType of the rejected message is not supported.
    STypeNotSupported,
    /// 2: the PType of the rejected message is not supported.
    PTypeNotSupported,
    /// 3: a response arrived for a transaction that is not open.
    TransactionNotOpen,
    /// 4: a data message arrived while not selected.
    EntityNotSelected,
    /// Any other value (5–127 reserved, 128–255 entity-specific).
    Other(u8),
}

impl RejectReason {
    /// The wire value.
    pub fn code(self) -> u8 {
        match self {
            RejectReason::STypeNotSupported => 1,
            RejectReason::PTypeNotSupported => 2,
            RejectReason::TransactionNotOpen => 3,
            RejectReason::EntityNotSelected => 4,
            RejectReason::Other(code) => code,
        }
    }

    /// The reason for a wire value.
    pub fn from_code(code: u8) -> RejectReason {
        match code {
            1 => RejectReason::STypeNotSupported,
            2 => RejectReason::PTypeNotSupported,
            3 => RejectReason::TransactionNotOpen,
            4 => RejectReason::EntityNotSelected,
            other => RejectReason::Other(other),
        }
    }
}

impl fmt::Display for RejectReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RejectReason::STypeNotSupported => f.write_str("1 (SType not supported)"),
            RejectReason::PTypeNotSupported => f.write_str("2 (PType not supported)"),
            RejectReason::TransactionNotOpen => f.write_str("3 (transaction not open)"),
            RejectReason::EntityNotSelected => f.write_str("4 (entity not selected)"),
            RejectReason::Other(code) => write!(f, "{code}"),
        }
    }
}

/// The 10-byte HSMS message header.
///
/// | Bytes | Data message                  | Control message                         |
/// | ----- | ----------------------------- | --------------------------------------- |
/// | 0–1   | session id = device id        | `0xFFFF`                                |
/// | 2     | W-bit (high bit) + stream     | 0, or the rejected SType/PType (Reject) |
/// | 3     | function                      | 0, SelectStatus, or the reject reason   |
/// | 4     | PType (0 = SECS-II)           | PType                                   |
/// | 5     | SType (0 = data)              | SType                                   |
/// | 6–9   | system bytes                  | system bytes                            |
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Header {
    /// Bytes 0–1.
    pub session_id: u16,
    /// Byte 2.
    pub byte2: u8,
    /// Byte 3.
    pub byte3: u8,
    /// Byte 4.
    pub ptype: u8,
    /// Byte 5.
    pub stype: SType,
    /// Bytes 6–9: identify the transaction; a reply echoes its primary's.
    pub system_bytes: u32,
}

impl Header {
    /// The header length.
    pub const LEN: usize = 10;

    /// A data message header.
    pub fn data(
        device_id: u16,
        stream: u8,
        function: u8,
        w_bit: bool,
        system_bytes: u32,
    ) -> Header {
        Header {
            session_id: device_id,
            byte2: (stream & 0x7F) | if w_bit { 0x80 } else { 0 },
            byte3: function,
            ptype: PTYPE_SECS2,
            stype: SType::Data,
            system_bytes,
        }
    }

    /// A control message header with bytes 2 and 3 zero.
    pub fn control(stype: SType, system_bytes: u32) -> Header {
        Header {
            session_id: CONTROL_SESSION_ID,
            byte2: 0,
            byte3: 0,
            ptype: PTYPE_SECS2,
            stype,
            system_bytes,
        }
    }

    /// A Select.rsp answering a Select.req's system bytes.
    pub fn select_rsp(status: SelectStatus, system_bytes: u32) -> Header {
        Header {
            byte3: status.code(),
            ..Header::control(SType::SelectRsp, system_bytes)
        }
    }

    /// A Reject.req for the message with header `rejected`.
    ///
    /// Byte 2 carries the rejected message's PType when the reason is a PType, otherwise
    /// its SType.
    pub fn reject(rejected: &Header, reason: RejectReason) -> Header {
        Header {
            session_id: rejected.session_id,
            byte2: if reason == RejectReason::PTypeNotSupported {
                rejected.ptype
            } else {
                rejected.stype.code()
            },
            byte3: reason.code(),
            ..Header::control(SType::RejectReq, rejected.system_bytes)
        }
    }

    /// The device id of a data message: the low 15 bits of the session id.
    pub fn device_id(&self) -> u16 {
        self.session_id & MAX_DEVICE_ID
    }

    /// A data message's stream: byte 2 without the W-bit.
    pub fn stream(&self) -> u8 {
        self.byte2 & 0x7F
    }

    /// A data message's function: byte 3.
    pub fn function(&self) -> u8 {
        self.byte3
    }

    /// A data message's W-bit: the high bit of byte 2.
    pub fn w_bit(&self) -> bool {
        self.byte2 & 0x80 != 0
    }

    /// The header bytes.
    pub fn to_bytes(&self) -> [u8; Header::LEN] {
        let s = self.session_id.to_be_bytes();
        let b = self.system_bytes.to_be_bytes();
        [
            s[0],
            s[1],
            self.byte2,
            self.byte3,
            self.ptype,
            self.stype.code(),
            b[0],
            b[1],
            b[2],
            b[3],
        ]
    }

    /// A header from its bytes.
    pub fn from_bytes(bytes: [u8; Header::LEN]) -> Header {
        Header {
            session_id: u16::from_be_bytes([bytes[0], bytes[1]]),
            byte2: bytes[2],
            byte3: bytes[3],
            ptype: bytes[4],
            stype: SType::from_code(bytes[5]),
            system_bytes: u32::from_be_bytes([bytes[6], bytes[7], bytes[8], bytes[9]]),
        }
    }
}

impl fmt::Display for Header {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.stype == SType::Data {
            write!(
                f,
                "S{}F{}{} device {} system {:#010x}",
                self.stream(),
                self.function(),
                if self.w_bit() { " W" } else { "" },
                self.session_id,
                self.system_bytes
            )
        } else {
            write!(f, "{} system {:#010x}", self.stype, self.system_bytes)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stype_codes_round_trip() {
        for code in 0..=255u8 {
            assert_eq!(SType::from_code(code).code(), code);
        }
        assert_eq!(SType::from_code(8), SType::Other(8));
        assert!(SType::LinktestRsp.is_control_response());
        assert!(!SType::LinktestReq.is_control_response());
    }

    #[test]
    fn status_and_reason_codes_round_trip() {
        for code in 0..=255u8 {
            assert_eq!(SelectStatus::from_code(code).code(), code);
            assert_eq!(RejectReason::from_code(code).code(), code);
        }
    }

    #[test]
    fn data_header_bytes() {
        // S1F13 W, device 1, system bytes 0x00000002.
        let h = Header::data(1, 1, 13, true, 2);
        assert_eq!(h.to_bytes(), [0x00, 0x01, 0x81, 0x0D, 0, 0, 0, 0, 0, 2]);
        assert_eq!(Header::from_bytes(h.to_bytes()), h);
        assert_eq!(
            (h.stream(), h.function(), h.w_bit(), h.device_id()),
            (1, 13, true, 1)
        );
        assert_eq!(h.to_string(), "S1F13 W device 1 system 0x00000002");
    }

    #[test]
    fn stream_is_masked_to_seven_bits() {
        let h = Header::data(0, 0xFF, 1, false, 0);
        assert_eq!(h.byte2, 0x7F);
        assert!(!h.w_bit());
    }

    #[test]
    fn control_headers() {
        assert_eq!(
            Header::control(SType::SelectReq, 0x01020304).to_bytes(),
            [0xFF, 0xFF, 0, 0, 0, 1, 1, 2, 3, 4]
        );
        assert_eq!(
            Header::select_rsp(SelectStatus::AlreadyActive, 7).to_bytes(),
            [0xFF, 0xFF, 0, 1, 0, 2, 0, 0, 0, 7]
        );
        assert_eq!(
            Header::control(SType::SeparateReq, 9).to_bytes(),
            [0xFF, 0xFF, 0, 0, 0, 9, 0, 0, 0, 9]
        );
        assert_eq!(
            Header::control(SType::LinktestReq, 1).to_string(),
            "Linktest.req system 0x00000001"
        );
    }

    #[test]
    fn reject_carries_the_rejected_stype_or_ptype() {
        let odd = Header {
            stype: SType::Other(8),
            ..Header::control(SType::Data, 5)
        };
        let r = Header::reject(&odd, RejectReason::STypeNotSupported);
        assert_eq!(
            (r.stype, r.byte2, r.byte3, r.system_bytes),
            (SType::RejectReq, 8, 1, 5)
        );

        let ptype = Header {
            ptype: 3,
            ..Header::data(0, 1, 1, true, 6)
        };
        let r = Header::reject(&ptype, RejectReason::PTypeNotSupported);
        assert_eq!((r.byte2, r.byte3, r.system_bytes), (3, 2, 6));
    }

    #[test]
    fn device_id_ignores_the_high_bit() {
        let h = Header {
            session_id: 0x8005,
            ..Header::data(0, 1, 2, false, 0)
        };
        assert_eq!(h.device_id(), 5);
    }
}
