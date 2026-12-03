//! GEM host settings.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use crate::id::{Id, IdFormats};
use crate::reports::{EventLink, ReportDefinition};
use crate::time::{TimeFormat, utc_now};

/// Produces the TIME string sent with S2F31.
pub type Clock = Arc<dyn Fn() -> String + Send + Sync>;

/// Which optional steps the initialization runs after every (re)connection, after
/// establishing communications (S1F13), which always runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InitSteps {
    /// S1F17: ask the equipment to go on-line. Default off.
    pub request_online: bool,
    /// S2F31: set the equipment's clock from [`GemConfig::clock`]. Default off.
    pub set_time: bool,
    /// Replace the equipment's reports with [`GemConfig::reports`] and
    /// [`GemConfig::links`]: S2F37 disable all, S2F33 delete all, S2F33 define, S2F35 link,
    /// S2F37 enable the linked events. Default on; skipped when no reports or links are
    /// configured.
    pub define_reports: bool,
    /// S5F3: enable every alarm. Default off.
    pub enable_alarms: bool,
}

impl Default for InitSteps {
    fn default() -> InitSteps {
        InitSteps {
            request_online: false,
            set_time: false,
            define_reports: true,
            enable_alarms: false,
        }
    }
}

/// How the host establishes communications at initialization.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Establish {
    /// S1F13 until COMMACK 0, as E30 requires. The default.
    #[default]
    S1f13,
    /// S1F1 until it is answered with S1F2: for equipment that is not GEM-compliant and
    /// does not implement S1F13 (EQS `HOST_CONNECT_TRANSACTION` S1F1).
    S1f1,
}

/// What to do with a primary from the equipment that the GEM layer does not handle itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unhandled {
    /// Answer it with an abort (`SxF0`) when it expects a reply, and report it.
    Abort,
    /// Only report it; the application must answer it with
    /// [`GemHost::reply`](crate::GemHost::reply) or [`GemHost::abort`](crate::GemHost::abort).
    Forward,
}

/// GEM host settings.
///
/// ```
/// use secs_gem::{EventLink, GemConfig, IdFormat, IdFormats, ReportDefinition};
///
/// let mut config = GemConfig::default();
/// config.ids = IdFormats { ceid: IdFormat::U2, ..IdFormats::default() };
/// config.reports = vec![ReportDefinition::new(100u32, [1001u32, 1002])];
/// config.links = vec![EventLink::new(1000u32, [100u32])];
/// config.init.enable_alarms = true;
/// ```
#[derive(Clone)]
pub struct GemConfig {
    /// The format of each ID kind, from the equipment's GEM documentation.
    pub ids: IdFormats,
    /// The DATAID sent with S2F33/S2F35. Default 1.
    pub dataid: Id,
    /// Reports to define at initialization.
    pub reports: Vec<ReportDefinition>,
    /// Reports built into the equipment, with RPTIDs unique across the tool: known to the
    /// host without S2F33, so their event reports are decoded by VID. Default none.
    pub predefined_reports: Vec<ReportDefinition>,
    /// Reports built into the equipment per event, as (CEID, report): the same RPTID may
    /// mean other VIDs for another event. Default none.
    pub predefined_event_reports: Vec<(Id, ReportDefinition)>,
    /// Event links to make, and enable, at initialization.
    pub links: Vec<EventLink>,
    /// Optional initialization steps.
    pub init: InitSteps,
    /// How communications are established: S1F13 (default) or S1F1.
    pub establish: Establish,
    /// How long to wait before repeating a refused or unanswered S1F13 (E30's
    /// EstablishCommunicationsTimeout). Default 10 s.
    pub establish_retry: Duration,
    /// Primaries the GEM layer does not handle. Default [`Unhandled::Abort`].
    pub unhandled: Unhandled,
    /// The SVID of the equipment's ControlState variable, to read it at initialization and
    /// with [`GemHost::control_state`](crate::GemHost::control_state). Default none.
    pub control_state_svid: Option<Id>,
    /// The time sent with S2F31, and in S2F18 when the equipment asks for the host's time
    /// (S2F17). Default UTC in the 16-character format.
    pub clock: Clock,
    /// Ask before sending a stream 2 message longer than one SECS-I block (244 bytes):
    /// S2F39 multi-block inquire before S2F15, S2F33, S2F35, S2F45 and S2F49, and send only
    /// on GRANT 0. For equipment that requires it, as E5 allows. Default off.
    pub multi_block_inquire: bool,
}

impl Default for GemConfig {
    fn default() -> GemConfig {
        GemConfig {
            ids: IdFormats::default(),
            dataid: Id::from(1u8),
            reports: Vec::new(),
            predefined_reports: Vec::new(),
            predefined_event_reports: Vec::new(),
            links: Vec::new(),
            init: InitSteps::default(),
            establish: Establish::S1f13,
            establish_retry: Duration::from_secs(10),
            unhandled: Unhandled::Abort,
            control_state_svid: None,
            clock: Arc::new(|| utc_now(TimeFormat::Long)),
            multi_block_inquire: false,
        }
    }
}

impl fmt::Debug for GemConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GemConfig")
            .field("ids", &self.ids)
            .field("dataid", &self.dataid)
            .field("reports", &self.reports)
            .field("predefined_reports", &self.predefined_reports)
            .field("predefined_event_reports", &self.predefined_event_reports)
            .field("links", &self.links)
            .field("init", &self.init)
            .field("establish", &self.establish)
            .field("establish_retry", &self.establish_retry)
            .field("unhandled", &self.unhandled)
            .field("control_state_svid", &self.control_state_svid)
            .field("multi_block_inquire", &self.multi_block_inquire)
            .finish_non_exhaustive()
    }
}
