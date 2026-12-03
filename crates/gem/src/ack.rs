//! Acknowledge codes (SEMI E5 §9 data items), with their meanings.

use std::fmt;

/// Which acknowledge code an [`Ack`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AckKind {
    /// S1F14: establish communications.
    Commack,
    /// S1F16: request offline.
    Oflack,
    /// S1F18: request online.
    Onlack,
    /// S2F16: new equipment constants.
    Eac,
    /// S2F32: date and time set.
    Tiack,
    /// S2F34: define report.
    Drack,
    /// S2F36: link event report.
    Lrack,
    /// S2F38: enable/disable event report.
    Erack,
    /// S2F42: host command.
    Hcack,
    /// S2F42: one host command parameter.
    Cpack,
    /// S5F2, S5F4: alarm.
    Ackc5,
    /// S6F12: event report.
    Ackc6,
    /// S7F4, S7F18: process program.
    Ackc7,
    /// S7F2: process program load grant.
    Ppgnt,
    /// S10F2, S10F4: terminal display.
    Ackc10,
}

impl AckKind {
    /// The data item name.
    pub fn name(self) -> &'static str {
        match self {
            AckKind::Commack => "COMMACK",
            AckKind::Oflack => "OFLACK",
            AckKind::Onlack => "ONLACK",
            AckKind::Eac => "EAC",
            AckKind::Tiack => "TIACK",
            AckKind::Drack => "DRACK",
            AckKind::Lrack => "LRACK",
            AckKind::Erack => "ERACK",
            AckKind::Hcack => "HCACK",
            AckKind::Cpack => "CPACK",
            AckKind::Ackc5 => "ACKC5",
            AckKind::Ackc6 => "ACKC6",
            AckKind::Ackc7 => "ACKC7",
            AckKind::Ppgnt => "PPGNT",
            AckKind::Ackc10 => "ACKC10",
        }
    }

    /// What `code` means for this kind, as E5 defines it.
    pub fn meaning(self, code: u8) -> &'static str {
        use AckKind::*;
        match (self, code) {
            (Cpack, 1) => "parameter name does not exist",
            (Cpack, 2) => "illegal value for the parameter",
            (Cpack, 3) => "illegal format for the parameter",
            (Cpack, _) => "error",
            (_, 0) => "accepted",
            (Commack, 1) => "denied, try again",
            (Onlack, 1) => "online not allowed",
            (Onlack, 2) => "equipment already online",
            (Eac, 1) => "denied: at least one constant does not exist",
            (Eac, 2) => "denied: busy",
            (Eac, 3) => "denied: at least one constant out of range",
            (Tiack, 1) => "not done",
            (Drack, 1) => "denied: insufficient space",
            (Drack, 2) => "denied: invalid format",
            (Drack, 3) => "denied: at least one RPTID already defined",
            (Drack, 4) => "denied: at least one VID does not exist",
            (Lrack, 1) => "denied: insufficient space",
            (Lrack, 2) => "denied: invalid format",
            (Lrack, 3) => "denied: at least one CEID link already defined",
            (Lrack, 4) => "denied: at least one CEID does not exist",
            (Lrack, 5) => "denied: at least one RPTID does not exist",
            (Erack, 1) => "denied: at least one CEID does not exist",
            (Hcack, 1) => "invalid command",
            (Hcack, 2) => "cannot perform now",
            (Hcack, 3) => "at least one parameter is invalid",
            (Hcack, 4) => "acknowledged, will be performed later",
            (Hcack, 5) => "rejected, already in the desired condition",
            (Hcack, 6) => "no such object exists",
            (Ackc7, 1) => "permission not granted",
            (Ackc7, 2) => "length error",
            (Ackc7, 3) => "matrix overflow",
            (Ackc7, 4) => "PPID not found",
            (Ackc7, 5) => "mode unsupported",
            (Ackc7, 6) => "will be performed later",
            (Ppgnt, 1) => "already have",
            (Ppgnt, 2) => "no space",
            (Ppgnt, 3) => "invalid PPID",
            (Ppgnt, 4) => "busy, try later",
            (Ppgnt, 5) => "will not accept",
            (Ackc10, 1) => "message will not be displayed",
            (Ackc10, 2) => "terminal not available",
            _ => "error",
        }
    }
}

/// An acknowledge code from a reply.
///
/// ```
/// use gem::{Ack, AckKind};
/// let ack = Ack { kind: AckKind::Hcack, code: 4 };
/// assert!(!ack.is_ok());
/// assert!(ack.is_accepted());
/// assert_eq!(ack.to_string(), "HCACK 4 (acknowledged, will be performed later)");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Ack {
    /// Which code.
    pub kind: AckKind,
    /// The value.
    pub code: u8,
}

impl Ack {
    /// Whether the code is 0, "accepted" (for CPACK, which has no 0, never).
    pub fn is_ok(self) -> bool {
        self.code == 0 && self.kind != AckKind::Cpack
    }

    /// Whether the request will be carried out: [`is_ok`](Ack::is_ok), or the outcomes that
    /// mean success too — ONLACK 2 (already online), HCACK 4 (will be performed later),
    /// ACKC7 6 (will be performed later).
    pub fn is_accepted(self) -> bool {
        self.is_ok()
            || matches!(
                (self.kind, self.code),
                (AckKind::Onlack, 2) | (AckKind::Hcack, 4) | (AckKind::Ackc7, 6)
            )
    }

    /// What the code means.
    pub fn meaning(self) -> &'static str {
        self.kind.meaning(self.code)
    }
}

impl fmt::Display for Ack {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {} ({})", self.kind.name(), self.code, self.meaning())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meanings() {
        let ack = |kind, code| Ack { kind, code };
        assert_eq!(
            ack(AckKind::Drack, 2).to_string(),
            "DRACK 2 (denied: invalid format)"
        );
        assert_eq!(
            ack(AckKind::Lrack, 5).meaning(),
            "denied: at least one RPTID does not exist"
        );
        assert_eq!(ack(AckKind::Commack, 0).meaning(), "accepted");
        assert_eq!(ack(AckKind::Erack, 9).meaning(), "error");
        assert_eq!(ack(AckKind::Cpack, 0).meaning(), "error");
        assert_eq!(
            ack(AckKind::Cpack, 2).meaning(),
            "illegal value for the parameter"
        );
    }

    #[test]
    fn ok_and_accepted() {
        let ack = |kind, code| Ack { kind, code };
        assert!(ack(AckKind::Ackc6, 0).is_ok());
        assert!(!ack(AckKind::Onlack, 2).is_ok());
        assert!(ack(AckKind::Onlack, 2).is_accepted());
        assert!(ack(AckKind::Ackc7, 6).is_accepted());
        assert!(!ack(AckKind::Hcack, 1).is_accepted());
        assert!(!ack(AckKind::Cpack, 0).is_ok());
    }
}
