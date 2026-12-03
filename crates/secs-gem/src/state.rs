//! The E30 state models as the host sees them.

use std::fmt;

use secs2::Item;

/// The host's side of the E30 communication state model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CommState {
    /// No S1F13/S1F14 exchange has succeeded on the current connection.
    NotCommunicating,
    /// An S1F13/S1F14 exchange succeeded (either side's), so GEM messages may flow.
    Communicating,
}

/// The equipment's E30 control state, read from its ControlState status variable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ControlState {
    /// 1: off-line / equipment off-line.
    EquipmentOffline,
    /// 2: off-line / attempt on-line.
    AttemptOnline,
    /// 3: off-line / host off-line.
    HostOffline,
    /// 4: on-line / local: the operator controls the equipment.
    OnlineLocal,
    /// 5: on-line / remote: the host may control the equipment (S2F41 is honoured).
    OnlineRemote,
    /// Any other value the equipment reports.
    Other(u8),
}

impl ControlState {
    /// The state for an E30 ControlState value.
    pub fn from_code(code: u8) -> ControlState {
        match code {
            1 => ControlState::EquipmentOffline,
            2 => ControlState::AttemptOnline,
            3 => ControlState::HostOffline,
            4 => ControlState::OnlineLocal,
            5 => ControlState::OnlineRemote,
            other => ControlState::Other(other),
        }
    }

    /// The state a status variable value stands for: any single integer or binary byte.
    pub fn from_item(item: &Item) -> Option<ControlState> {
        item.to_u64()
            .and_then(|c| u8::try_from(c).ok())
            .map(ControlState::from_code)
    }

    /// Whether the equipment is on-line (local or remote).
    pub fn is_online(self) -> bool {
        matches!(self, ControlState::OnlineLocal | ControlState::OnlineRemote)
    }
}

impl fmt::Display for ControlState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ControlState::EquipmentOffline => f.write_str("off-line/equipment off-line"),
            ControlState::AttemptOnline => f.write_str("off-line/attempt on-line"),
            ControlState::HostOffline => f.write_str("off-line/host off-line"),
            ControlState::OnlineLocal => f.write_str("on-line/local"),
            ControlState::OnlineRemote => f.write_str("on-line/remote"),
            ControlState::Other(code) => write!(f, "control state {code}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_states() {
        assert_eq!(
            ControlState::from_item(&Item::binary_byte(5)),
            Some(ControlState::OnlineRemote)
        );
        assert_eq!(
            ControlState::from_item(&Item::u1(4)),
            Some(ControlState::OnlineLocal)
        );
        assert_eq!(
            ControlState::from_item(&Item::u4(9)),
            Some(ControlState::Other(9))
        );
        assert_eq!(ControlState::from_item(&Item::ascii("5")), None);
        assert!(ControlState::OnlineLocal.is_online());
        assert!(!ControlState::HostOffline.is_online());
        assert_eq!(
            ControlState::AttemptOnline.to_string(),
            "off-line/attempt on-line"
        );
    }
}
