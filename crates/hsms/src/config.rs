//! Connection settings.

use std::net::SocketAddr;
use std::time::Duration;

use secs2::DecodeLimits;

use crate::Error;
use crate::header::MAX_DEVICE_ID;

/// Who opens the TCP/IP connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Connect to the equipment, and reconnect T5 after every failure or separation. The
    /// usual host setting: the equipment listens.
    Active {
        /// The equipment's address.
        remote: SocketAddr,
    },
    /// Listen and let the equipment connect. One connection at a time; a second one is
    /// closed at once (E37.1 R1-2).
    Passive {
        /// The address to listen on.
        local: SocketAddr,
    },
}

/// The HSMS timers (E37 §10.2), with the E37 defaults.
///
/// E37 gives these ranges for configuration: T3 1–120 s, T5 1–240 s, T6 1–240 s, T7 1–240 s,
/// T8 1–120 s. [`Config::validate`] enforces the upper bounds and refuses zero; below a second
/// is accepted so tests can run fast.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timeouts {
    /// T3, reply timeout: how long a sent primary waits for its reply. Default 45 s.
    pub t3: Duration,
    /// T5, connect separation: the pause between connection attempts in active mode.
    /// Default 10 s.
    pub t5: Duration,
    /// T6, control transaction: how long Select.req and Linktest.req wait for their
    /// response. Default 5 s.
    pub t6: Duration,
    /// T7, not selected: how long a passive connection may stay unselected. Default 10 s.
    pub t7: Duration,
    /// T8, network inter-character: the longest gap between bytes of one message.
    /// Default 5 s.
    pub t8: Duration,
    /// How often to send Linktest.req while selected; `None` disables it. Default 60 s.
    pub linktest: Option<Duration>,
}

impl Default for Timeouts {
    fn default() -> Timeouts {
        Timeouts {
            t3: Duration::from_secs(45),
            t5: Duration::from_secs(10),
            t6: Duration::from_secs(5),
            t7: Duration::from_secs(10),
            t8: Duration::from_secs(5),
            linktest: Some(Duration::from_secs(60)),
        }
    }
}

/// Tolerances for equipment that bends the standard. All off by default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Quirks {
    /// Match a reply to the oldest open transaction of the same stream and function + 1 when
    /// its system bytes match none. For equipment that does not echo system bytes.
    pub match_replies_by_order: bool,
}

/// Everything a connection needs.
///
/// ```
/// use std::time::Duration;
/// use hsms::{Config, Mode};
///
/// let mut config = Config::active("192.168.0.10:5000".parse().unwrap(), 0);
/// config.timeouts.t3 = Duration::from_secs(30);
/// config.timeouts.linktest = None;
/// assert!(config.validate().is_ok());
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// Active or passive, and the address.
    pub mode: Mode,
    /// The device id this host talks to, 0–32767 (the session id of data messages).
    pub device_id: u16,
    /// The timers.
    pub timeouts: Timeouts,
    /// The largest message length accepted (header included). A longer one ends the
    /// connection, as E37.1 requires. Default 32 MiB.
    pub max_message_length: u32,
    /// Bounds for decoding message bodies.
    pub decode_limits: DecodeLimits,
    /// Tolerances for non-conforming equipment.
    pub quirks: Quirks,
}

impl Config {
    /// The default maximum message length: 32 MiB.
    pub const DEFAULT_MAX_MESSAGE_LENGTH: u32 = 32 * 1024 * 1024;

    /// Active mode (connect to the equipment) with defaults.
    pub fn active(remote: SocketAddr, device_id: u16) -> Config {
        Config::new(Mode::Active { remote }, device_id)
    }

    /// Passive mode (wait for the equipment) with defaults.
    pub fn passive(local: SocketAddr, device_id: u16) -> Config {
        Config::new(Mode::Passive { local }, device_id)
    }

    fn new(mode: Mode, device_id: u16) -> Config {
        Config {
            mode,
            device_id,
            timeouts: Timeouts::default(),
            max_message_length: Config::DEFAULT_MAX_MESSAGE_LENGTH,
            decode_limits: DecodeLimits::DEFAULT,
            quirks: Quirks::default(),
        }
    }

    /// Checks the settings.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidConfig`] naming the first bad setting.
    pub fn validate(&self) -> Result<(), Error> {
        if self.device_id > MAX_DEVICE_ID {
            return Err(Error::InvalidConfig(format!(
                "device id {} is above {MAX_DEVICE_ID}",
                self.device_id
            )));
        }
        let t = &self.timeouts;
        let secs = Duration::from_secs;
        for (name, value, max) in [
            ("T3", t.t3, secs(120)),
            ("T5", t.t5, secs(240)),
            ("T6", t.t6, secs(240)),
            ("T7", t.t7, secs(240)),
            ("T8", t.t8, secs(120)),
        ] {
            if value.is_zero() || value > max {
                return Err(Error::InvalidConfig(format!(
                    "{name} is {value:?}; it must be above zero and at most {max:?}"
                )));
            }
        }
        if t.linktest.is_some_and(|d| d.is_zero()) {
            return Err(Error::InvalidConfig(
                "the linktest interval must be above zero; use None to disable it".into(),
            ));
        }
        if self.max_message_length < 10 {
            return Err(Error::InvalidConfig(
                "max_message_length must be at least 10, the header size".into(),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> Config {
        Config::active("127.0.0.1:5000".parse().unwrap(), 1)
    }

    #[test]
    fn defaults_are_valid_and_follow_e37() {
        let c = config();
        assert!(c.validate().is_ok());
        assert_eq!(c.timeouts.t3, Duration::from_secs(45));
        assert_eq!(c.timeouts.t5, Duration::from_secs(10));
        assert_eq!(c.timeouts.t6, Duration::from_secs(5));
        assert_eq!(c.timeouts.t7, Duration::from_secs(10));
        assert_eq!(c.timeouts.t8, Duration::from_secs(5));
        assert!(!c.quirks.match_replies_by_order);
    }

    #[test]
    fn device_id_range() {
        let mut c = config();
        c.device_id = 0x7FFF;
        assert!(c.validate().is_ok());
        c.device_id = 0x8000;
        assert!(matches!(c.validate(), Err(Error::InvalidConfig(m)) if m.contains("device id")));
    }

    #[test]
    fn timer_ranges() {
        let mut c = config();
        c.timeouts.t3 = Duration::ZERO;
        assert!(matches!(c.validate(), Err(Error::InvalidConfig(m)) if m.contains("T3")));
        c.timeouts.t3 = Duration::from_secs(121);
        assert!(c.validate().is_err());
        c.timeouts.t3 = Duration::from_millis(50);
        assert!(c.validate().is_ok());
        c.timeouts.t5 = Duration::from_secs(241);
        assert!(matches!(c.validate(), Err(Error::InvalidConfig(m)) if m.contains("T5")));
        c.timeouts.t5 = Duration::from_secs(240);
        c.timeouts.t8 = Duration::from_secs(121);
        assert!(matches!(c.validate(), Err(Error::InvalidConfig(m)) if m.contains("T8")));
    }

    #[test]
    fn linktest_and_length() {
        let mut c = config();
        c.timeouts.linktest = Some(Duration::ZERO);
        assert!(c.validate().is_err());
        c.timeouts.linktest = None;
        assert!(c.validate().is_ok());
        c.max_message_length = 9;
        assert!(c.validate().is_err());
    }
}
