//! Line settings: the E4 protocol parameters (Table 4) and how the line is reached.

use std::fmt;
use std::net::SocketAddr;
use std::time::Duration;

use secs2::DecodeLimits;

use crate::Error;
use crate::block::MAX_MESSAGE_LENGTH;
use crate::header::MAX_DEVICE_ID;

/// How the SECS-I line is reached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    /// Connect to a TCP/IP terminal server (serial-to-network converter) that carries the
    /// RS-232 line byte for byte, and reconnect after every failure.
    TcpClient {
        /// The terminal server's address.
        remote: SocketAddr,
    },
    /// Listen and let a terminal server connect. One connection at a time; a second one is
    /// closed at once.
    TcpServer {
        /// The address to listen on.
        local: SocketAddr,
    },
    /// An RS-232 port, 8 data bits, no parity, 1 stop bit (E4 §4.1). Needs the `serial`
    /// feature.
    #[cfg(feature = "serial")]
    Serial {
        /// The port: `COM1` on Windows, `/dev/ttyS0` or `/dev/ttyUSB0` on Linux.
        port: String,
        /// The baud rate. E4 §3.3 requires 9600, 4800, 2400, 1200 and 300, and allows
        /// 19200 and 150; equipment often supports faster.
        baud: u32,
    },
}

impl fmt::Display for Link {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Link::TcpClient { remote } => write!(f, "tcp://{remote}"),
            Link::TcpServer { local } => write!(f, "tcp listen {local}"),
            #[cfg(feature = "serial")]
            Link::Serial { port, baud } => write!(f, "{port} {baud} baud"),
        }
    }
}

/// Which end of the line this is (E4 §5.5, §6.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// The host: the slave in contention, sends with R-bit 0. The usual setting.
    Host,
    /// The equipment: the master in contention, sends with R-bit 1. For simulators and
    /// tests.
    Equipment,
}

impl Role {
    /// The R-bit of the blocks this end sends.
    pub fn r_bit(self) -> bool {
        self == Role::Equipment
    }

    /// Whether this end wins contention.
    pub fn is_master(self) -> bool {
        self == Role::Equipment
    }
}

/// The SECS-I timers (E4 §5.3, §7.3.2, §7.4.3), with the typical values of E4 Table 4.
///
/// E4 requires at least these ranges to be settable: T1 0.1–10 s, T2 0.2–25 s, T3 1–120 s,
/// T4 1–120 s. [`Config::validate`] enforces the upper bounds and refuses zero; lower values
/// are accepted so tests can run fast.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timeouts {
    /// T1, inter-character: the longest gap between characters of a block being received.
    /// Default 0.5 s.
    pub t1: Duration,
    /// T2, protocol: how long to wait for EOT after ENQ, for the length byte after EOT, and
    /// for ACK after a block. Default 10 s.
    pub t2: Duration,
    /// T3, reply: how long a sent primary waits for the first block of its reply.
    /// Default 45 s.
    pub t3: Duration,
    /// T4, inter-block: the longest gap between blocks of a multi-block message being
    /// received. Default 45 s.
    pub t4: Duration,
}

impl Default for Timeouts {
    fn default() -> Timeouts {
        Timeouts {
            t1: Duration::from_millis(500),
            t2: Duration::from_secs(10),
            t3: Duration::from_secs(45),
            t4: Duration::from_secs(45),
        }
    }
}

/// Everything a line needs.
///
/// ```
/// use std::time::Duration;
/// use secs1::{Config, Link};
///
/// let link = Link::TcpClient { remote: "192.168.0.20:4001".parse().unwrap() };
/// let mut config = Config::host(link, 1);
/// config.timeouts.t2 = Duration::from_secs(5);
/// config.retry_limit = 5;
/// assert!(config.validate().is_ok());
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// How the line is reached. Not used by [`Secs1::attach`](crate::Secs1::attach).
    pub link: Link,
    /// Host (slave) or equipment (master).
    pub role: Role,
    /// The equipment's device id, 0–32767 (E4 §6.3).
    pub device_id: u16,
    /// The timers.
    pub timeouts: Timeouts,
    /// RTY: how many times a block is retried before the send fails, 0–31 (E4 §5.4).
    /// Default 3.
    pub retry_limit: u8,
    /// Discard a block whose header equals the previous accepted block's (E4 §7.4.2).
    /// Default on; turn it off for 1980-era equipment that does not make headers unique.
    pub duplicate_detection: bool,
    /// The upper 16 bits of the system bytes of every primary sent: the source id of E4
    /// R1-5. The lower 16 bits count transactions. Default 0.
    pub source_id: u16,
    /// The pause before reconnecting (TCP) or reopening the port (serial) after the line
    /// fails. Default 10 s.
    pub reconnect: Duration,
    /// The largest message body accepted. A longer message is discarded. Default the E4
    /// maximum, 244 × 32,767 bytes.
    pub max_message_length: usize,
    /// Bounds for decoding message bodies.
    pub decode_limits: DecodeLimits,
}

impl Config {
    /// A host on `link` talking to `device_id`, with defaults.
    pub fn host(link: Link, device_id: u16) -> Config {
        Config::new(link, Role::Host, device_id)
    }

    /// An equipment end on `link` with `device_id`, with defaults.
    pub fn equipment(link: Link, device_id: u16) -> Config {
        Config::new(link, Role::Equipment, device_id)
    }

    fn new(link: Link, role: Role, device_id: u16) -> Config {
        Config {
            link,
            role,
            device_id,
            timeouts: Timeouts::default(),
            retry_limit: 3,
            duplicate_detection: true,
            source_id: 0,
            reconnect: Duration::from_secs(10),
            max_message_length: MAX_MESSAGE_LENGTH,
            decode_limits: DecodeLimits::DEFAULT,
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
            ("T1", t.t1, secs(10)),
            ("T2", t.t2, secs(25)),
            ("T3", t.t3, secs(120)),
            ("T4", t.t4, secs(120)),
        ] {
            if value.is_zero() || value > max {
                return Err(Error::InvalidConfig(format!(
                    "{name} is {value:?}; it must be above zero and at most {max:?}"
                )));
            }
        }
        if self.retry_limit > 31 {
            return Err(Error::InvalidConfig(format!(
                "retry limit {} is above 31",
                self.retry_limit
            )));
        }
        if self.reconnect.is_zero() {
            return Err(Error::InvalidConfig(
                "the reconnect pause must be above zero".into(),
            ));
        }
        #[cfg(feature = "serial")]
        if let Link::Serial { baud: 0, .. } = self.link {
            return Err(Error::InvalidConfig(
                "the baud rate must be above zero".into(),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> Config {
        Config::host(
            Link::TcpClient {
                remote: "127.0.0.1:4001".parse().unwrap(),
            },
            1,
        )
    }

    #[test]
    fn defaults_are_valid_and_follow_e4_table_4() {
        let c = config();
        assert!(c.validate().is_ok());
        assert_eq!(c.role, Role::Host);
        assert_eq!(c.timeouts.t1, Duration::from_millis(500));
        assert_eq!(c.timeouts.t2, Duration::from_secs(10));
        assert_eq!(c.timeouts.t3, Duration::from_secs(45));
        assert_eq!(c.timeouts.t4, Duration::from_secs(45));
        assert_eq!(c.retry_limit, 3);
        assert!(c.duplicate_detection);
        assert_eq!(c.max_message_length, 244 * 32767);
    }

    #[test]
    fn roles() {
        assert!(!Role::Host.r_bit() && !Role::Host.is_master());
        assert!(Role::Equipment.r_bit() && Role::Equipment.is_master());
    }

    #[test]
    fn ranges() {
        let mut c = config();
        c.device_id = 0x8000;
        assert!(matches!(c.validate(), Err(Error::InvalidConfig(m)) if m.contains("device id")));
        c.device_id = 0x7FFF;
        c.timeouts.t2 = Duration::from_secs(26);
        assert!(matches!(c.validate(), Err(Error::InvalidConfig(m)) if m.contains("T2")));
        c.timeouts.t2 = Duration::from_millis(50);
        c.timeouts.t1 = Duration::ZERO;
        assert!(matches!(c.validate(), Err(Error::InvalidConfig(m)) if m.contains("T1")));
        c.timeouts.t1 = Duration::from_millis(20);
        c.retry_limit = 32;
        assert!(matches!(c.validate(), Err(Error::InvalidConfig(m)) if m.contains("retry")));
        c.retry_limit = 31;
        assert!(c.validate().is_ok());
        c.reconnect = Duration::ZERO;
        assert!(c.validate().is_err());
    }
}
