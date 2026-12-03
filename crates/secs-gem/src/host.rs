//! [`GemHost`]: a GEM host on top of an HSMS-SS connection or a SECS-I line.
//!
//! A dispatcher task reads the connection's events. It answers what the GEM layer owns —
//! event reports (S6F11), alarms (S5F1), terminal text (S10F1), the equipment's S1F13 and
//! S1F1 — **before** handing them to the application, so a slow application never makes the
//! equipment's T3 expire. Every time the connection is selected (HSMS) or the line opens
//! (SECS-I) it runs the initialization
//! sequence (establish communications, then the configured steps) in a task of its own.
//!
//! The dispatcher and the initialization hold only weak references to the host: when the
//! application drops its last [`GemHost`], the connection closes and they end.

use std::sync::{Arc, Mutex, MutexGuard, Weak};

use secs2::{Item, Message};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tracing::{debug, info, warn};

use crate::Error;
use crate::ack::Ack;
use crate::config::{Establish, GemConfig, Unhandled};
use crate::id::Id;
use crate::messages::s1::{EventName, OnlineData, VariableName};
use crate::messages::s2::{
    ConstantName, HostCommandReply, LimitAttributes, SpoolResetReply, TraceRequest, VariableLimits,
    VariableLimitsReply,
};
use crate::messages::s5::Alarm;
use crate::messages::s6::TraceData;
use crate::messages::s7::ProcessProgram;
use crate::messages::s9::S9Message;
use crate::messages::s10::TerminalText;
use crate::messages::{s1, s2, s5, s6, s7, s9, s10};
use crate::reports::{CollectionEvent, EventLink, ReportDefinition, ReportRegistry};
use crate::state::{CommState, ControlState};
use crate::transport::{
    Incoming, Link, LinkEvent, LinkEvents, Transport, TransportEvent, connection_gone,
};

/// What the GEM host reports. Read them from [`GemEvents`].
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum GemEvent {
    /// Communications are established (an S1F13/S1F14 exchange succeeded).
    Communicating,
    /// The connection ended; communications must be established again.
    NotCommunicating,
    /// The initialization sequence finished, with the outcome of each step.
    Initialized(InitReport),
    /// An event report, already acknowledged (S6F12, or S6F14 for an annotated one), its
    /// values named by VID.
    Collection(CollectionEvent),
    /// An alarm set or cleared, already acknowledged (S5F2).
    Alarm(Alarm),
    /// Trace data (S6F1), already acknowledged (S6F2).
    Trace(TraceData),
    /// Text from the equipment's terminal, already acknowledged (S10F2).
    Terminal(TerminalText),
    /// A stream 9 error: the equipment could not handle something the host sent. A
    /// transaction it names has already failed with [`hsms::Error::Refused`] (or
    /// [`secs1::Error::Refused`]).
    EquipmentError(S9Message),
    /// A primary the GEM layer does not handle. With [`Unhandled::Abort`] it has been
    /// answered with `SxF0` when it expected a reply; with [`Unhandled::Forward`] the
    /// application must answer it.
    Unhandled(Incoming),
    /// A primary the GEM layer handles, whose body is malformed. It was answered with a
    /// non-zero acknowledge code, or an abort.
    Malformed {
        /// The message.
        message: Message,
        /// What was wrong.
        error: String,
    },
    /// A transport event: connected, selected, disconnected, and the unusual ones.
    Transport(TransportEvent),
}

/// The outcome of one initialization step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InitStep {
    /// The step, e.g. `"S2F33 define reports"`.
    pub step: &'static str,
    /// The equipment's acknowledge code, or why the step failed.
    pub outcome: Result<Option<Ack>, String>,
}

impl InitStep {
    /// Whether the step succeeded: no error and, if acknowledged, accepted.
    pub fn succeeded(&self) -> bool {
        matches!(&self.outcome, Ok(None))
            || matches!(&self.outcome, Ok(Some(ack)) if ack.is_accepted())
    }
}

/// The outcome of the initialization sequence.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct InitReport {
    /// What the equipment said it is, from S1F14.
    pub online: s1::OnlineData,
    /// How many S1F13 were sent before communications were established.
    pub establish_attempts: u32,
    /// The optional steps, in order.
    pub steps: Vec<InitStep>,
    /// The control state, when a ControlState SVID is configured and could be read.
    pub control_state: Option<ControlState>,
}

impl InitReport {
    /// Whether every step succeeded.
    pub fn succeeded(&self) -> bool {
        self.steps.iter().all(InitStep::succeeded)
    }
}

/// The stream of [`GemEvent`]s. Keep reading it; it ends when the host is closed.
#[derive(Debug)]
pub struct GemEvents {
    rx: mpsc::UnboundedReceiver<GemEvent>,
}

impl GemEvents {
    /// The next event, or `None` once the host is closed and every event was read.
    pub async fn recv(&mut self) -> Option<GemEvent> {
        self.rx.recv().await
    }

    /// The next event if one is waiting.
    pub fn try_recv(&mut self) -> Option<GemEvent> {
        self.rx.try_recv().ok()
    }
}

/// A GEM host: one equipment, over HSMS-SS or SECS-I.
///
/// ```no_run
/// use secs_gem::{EventLink, GemConfig, GemEvent, GemHost, Id, ReportDefinition};
///
/// # async fn run() -> Result<(), secs_gem::Error> {
/// let mut config = GemConfig::default();
/// config.reports = vec![ReportDefinition::new(100u32, [1001u32, 1002])]; // LotId, Recipe
/// config.links = vec![EventLink::new(2001u32, [100u32])];               // LotStarted
///
/// let transport = hsms::Config::active("192.168.0.10:5000".parse().unwrap(), 0);
/// let (host, mut events) = GemHost::start(transport, config).await?;
///
/// while let Some(event) = events.recv().await {
///     match event {
///         GemEvent::Initialized(report) => println!("ready: {}", report.online.mdln),
///         GemEvent::Collection(e) => println!("CEID {} lot {:?}", e.ceid, e.value(&Id::from(1001u32))),
///         GemEvent::Alarm(a) => println!("alarm {} {}: {}", a.alid, if a.is_set() { "set" } else { "cleared" }, a.text),
///         _ => {}
///     }
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct GemHost {
    shared: Arc<Shared>,
}

struct Shared {
    link: Link,
    config: GemConfig,
    registry: Mutex<ReportRegistry>,
    comm: watch::Sender<CommState>,
    control: watch::Sender<Option<ControlState>>,
    /// Taken by the dispatcher when the connection ends, so `GemEvents` ends too.
    events: Mutex<Option<mpsc::UnboundedSender<GemEvent>>>,
}

impl std::fmt::Debug for GemHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GemHost")
            .field("link", &self.shared.link)
            .field("comm", &*self.shared.comm.borrow())
            .finish_non_exhaustive()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Shared {
    fn emit(&self, event: GemEvent) {
        if let Some(events) = &*lock(&self.events) {
            let _ = events.send(event);
        }
    }

    fn set_comm(&self, state: CommState) {
        let changed = self.comm.send_if_modified(|current| {
            let changed = *current != state;
            *current = state;
            changed
        });
        if changed {
            info!(?state, "GEM communication state");
            self.emit(match state {
                CommState::Communicating => GemEvent::Communicating,
                CommState::NotCommunicating => GemEvent::NotCommunicating,
            });
        }
    }
}

impl GemHost {
    /// Starts the transport, an `hsms::Config` or a `secs1::Config`, and the GEM host on it.
    ///
    /// # Errors
    ///
    /// [`Error::Hsms`] or [`Error::Secs1`] when the transport configuration is invalid or
    /// its listening address cannot be bound.
    pub async fn start(
        transport: impl Into<Transport>,
        config: GemConfig,
    ) -> Result<(GemHost, GemEvents), Error> {
        Ok(match transport.into() {
            Transport::Hsms(transport) => {
                let (hsms, events) = hsms::Hsms::start(transport).await?;
                GemHost::attach(hsms, events, config)
            }
            Transport::Secs1(transport) => {
                let (secs1, events) = secs1::Secs1::start(transport).await?;
                GemHost::attach_secs1(secs1, events, config)
            }
        })
    }

    /// Runs a GEM host on an HSMS connection started elsewhere. Takes over its event
    /// stream; transport events come back as [`GemEvent::Transport`].
    pub fn attach(
        hsms: hsms::Hsms,
        events: hsms::Events,
        config: GemConfig,
    ) -> (GemHost, GemEvents) {
        GemHost::run(Link::Hsms(hsms), LinkEvents::Hsms(events), config)
    }

    /// Runs a GEM host on a SECS-I line started elsewhere, for instance with
    /// [`secs1::Secs1::attach`] on a serial port. Takes over its event stream; line events
    /// come back as [`GemEvent::Transport`].
    pub fn attach_secs1(
        secs1: secs1::Secs1,
        events: secs1::Events,
        config: GemConfig,
    ) -> (GemHost, GemEvents) {
        GemHost::run(Link::Secs1(secs1), LinkEvents::Secs1(events), config)
    }

    fn run(link: Link, events: LinkEvents, config: GemConfig) -> (GemHost, GemEvents) {
        let (tx, rx) = mpsc::unbounded_channel();
        let selected = link.is_ready();
        let mut registry = ReportRegistry::default();
        registry.predefine(&config.predefined_reports);
        for (ceid, report) in &config.predefined_event_reports {
            registry.predefine_for_event(ceid, std::slice::from_ref(report));
        }
        let shared = Arc::new(Shared {
            link,
            config,
            registry: Mutex::new(registry),
            comm: watch::channel(CommState::NotCommunicating).0,
            control: watch::channel(None).0,
            events: Mutex::new(Some(tx)),
        });
        tokio::spawn(dispatch(Arc::downgrade(&shared), events, selected));
        (GemHost { shared }, GemEvents { rx })
    }

    /// The HSMS connection, for raw messages and transport state; `None` over SECS-I.
    pub fn hsms(&self) -> Option<&hsms::Hsms> {
        match &self.shared.link {
            Link::Hsms(hsms) => Some(hsms),
            Link::Secs1(_) => None,
        }
    }

    /// The SECS-I line, for raw messages and line state; `None` over HSMS.
    pub fn secs1(&self) -> Option<&secs1::Secs1> {
        match &self.shared.link {
            Link::Secs1(secs1) => Some(secs1),
            Link::Hsms(_) => None,
        }
    }

    /// The configuration.
    pub fn config(&self) -> &GemConfig {
        &self.shared.config
    }

    /// The communication state.
    pub fn comm_state(&self) -> CommState {
        *self.shared.comm.borrow()
    }

    /// A receiver that sees every communication state change.
    pub fn comm_state_changes(&self) -> watch::Receiver<CommState> {
        self.shared.comm.subscribe()
    }

    /// The last control state read, if any.
    pub fn last_control_state(&self) -> Option<ControlState> {
        *self.shared.control.borrow()
    }

    /// The report definitions in force (from initialization and
    /// [`define_reports`](GemHost::define_reports)).
    pub fn reports(&self) -> ReportRegistry {
        lock(&self.shared.registry).clone()
    }

    /// Waits until communications are established.
    ///
    /// # Errors
    ///
    /// [`Error::Hsms`] with [`hsms::Error::Closed`] (or [`Error::Secs1`] with
    /// [`secs1::Error::Closed`]) if the host is closed first.
    pub async fn wait_communicating(&self) -> Result<(), Error> {
        let mut comm = self.comm_state_changes();
        let link = &self.shared.link;
        tokio::select! {
            biased;
            reached = comm.wait_for(|c| *c == CommState::Communicating) => {
                reached.map(|_| ()).map_err(|_| link.closed_error())
            }
            _ = link.closed() => Err(link.closed_error()),
        }
    }

    /// Closes the connection (HSMS: Separate.req) or the line for good.
    pub async fn close(&self) {
        self.shared.link.close().await;
    }

    /// Sends any message; with the W-bit, returns the reply.
    ///
    /// # Errors
    ///
    /// [`Error::Hsms`] or [`Error::Secs1`].
    pub async fn send(&self, message: Message) -> Result<Option<Message>, Error> {
        self.shared.link.send(message).await
    }

    /// Replies to a primary forwarded as [`GemEvent::Unhandled`].
    ///
    /// # Errors
    ///
    /// [`Error::Hsms`] or [`Error::Secs1`]; [`Error::OtherTransport`] for a message from
    /// another host.
    pub async fn reply(&self, to: &Incoming, body: Option<Item>) -> Result<(), Error> {
        self.shared.link.reply(to, body).await
    }

    /// Aborts (`SxF0`) a primary forwarded as [`GemEvent::Unhandled`].
    ///
    /// # Errors
    ///
    /// [`Error::Hsms`] or [`Error::Secs1`]; [`Error::OtherTransport`] for a message from
    /// another host.
    pub async fn abort(&self, to: &Incoming) -> Result<(), Error> {
        self.shared.link.abort(to).await
    }

    /// Sends a primary with the W-bit and returns its reply.
    async fn transact(&self, message: Message) -> Result<Message, Error> {
        let stream = message.stream();
        self.send(message).await?.ok_or(Error::Aborted { stream })
    }

    /// As [`transact`](GemHost::transact), for the stream 2 messages that may need a
    /// multi-block inquire first (S2F39), when configured.
    async fn transact_long(&self, message: Message) -> Result<Message, Error> {
        if self.shared.config.multi_block_inquire {
            let length = message.encode_body()?.len();
            if length > secs1::MAX_BLOCK_DATA {
                let length = u32::try_from(length).unwrap_or(u32::MAX);
                let grant = self.multi_block_inquire(length).await?;
                if !grant.is_ok() {
                    return Err(Error::NotGranted(grant));
                }
            }
        }
        self.transact(message).await
    }

    // ---- Stream 1 -----------------------------------------------------------------------

    /// S1F1/S1F2: are you there; MDLN and SOFTREV.
    pub async fn are_you_there(&self) -> Result<OnlineData, Error> {
        s1::parse_s1f2(&self.transact(s1::s1f1()).await?)
    }

    /// S1F13/S1F14: establish communications. On COMMACK 0 the state becomes
    /// [`CommState::Communicating`].
    pub async fn establish_communications(&self) -> Result<(Ack, OnlineData), Error> {
        let (ack, online) = s1::parse_s1f14(&self.transact(s1::s1f13()).await?)?;
        if ack.is_ok() {
            self.shared.set_comm(CommState::Communicating);
        }
        Ok((ack, online))
    }

    /// S1F15/S1F16: request off-line.
    pub async fn request_offline(&self) -> Result<Ack, Error> {
        s1::parse_s1f16(&self.transact(s1::s1f15()).await?)
    }

    /// S1F17/S1F18: request on-line.
    pub async fn request_online(&self) -> Result<Ack, Error> {
        s1::parse_s1f18(&self.transact(s1::s1f17()).await?)
    }

    /// S1F3/S1F4: status variable values, in the order asked; none asks for all.
    pub async fn status_values(&self, svids: &[Id]) -> Result<Vec<Item>, Error> {
        s1::parse_s1f4(
            &self
                .transact(s1::s1f3(svids, &self.shared.config.ids)?)
                .await?,
        )
    }

    /// S1F11/S1F12: status variable namelist; none asks for all.
    pub async fn status_variable_names(&self, svids: &[Id]) -> Result<Vec<VariableName>, Error> {
        s1::parse_s1f12(
            &self
                .transact(s1::s1f11(svids, &self.shared.config.ids)?)
                .await?,
        )
    }

    /// S1F21/S1F22: data variable namelist; none asks for all.
    pub async fn data_variable_names(&self, vids: &[Id]) -> Result<Vec<VariableName>, Error> {
        s1::parse_s1f22(
            &self
                .transact(s1::s1f21(vids, &self.shared.config.ids)?)
                .await?,
        )
    }

    /// S1F23/S1F24: collection event namelist; none asks for all.
    pub async fn event_names(&self, ceids: &[Id]) -> Result<Vec<EventName>, Error> {
        s1::parse_s1f24(
            &self
                .transact(s1::s1f23(ceids, &self.shared.config.ids)?)
                .await?,
        )
    }

    /// Reads the equipment's ControlState status variable (`svid`, or the configured one).
    ///
    /// # Errors
    ///
    /// [`Error::NotConfigured`] without an SVID, [`Error::Format`] when the value is not a
    /// control state, and the transport errors.
    pub async fn control_state(&self, svid: Option<&Id>) -> Result<ControlState, Error> {
        let svid = svid
            .or(self.shared.config.control_state_svid.as_ref())
            .ok_or(Error::NotConfigured("control_state_svid"))?;
        let values = self.status_values(std::slice::from_ref(svid)).await?;
        let state = values
            .first()
            .and_then(ControlState::from_item)
            .ok_or_else(|| Error::Format {
                message: "S1F4".into(),
                detail: format!(
                    "ControlState value {:?} is not a control state",
                    values.first()
                ),
            })?;
        self.shared.control.send_replace(Some(state));
        Ok(state)
    }

    // ---- Stream 2 -----------------------------------------------------------------------

    /// S2F13/S2F14: equipment constant values; none asks for all.
    pub async fn equipment_constants(&self, ecids: &[Id]) -> Result<Vec<Item>, Error> {
        s2::parse_s2f14(
            &self
                .transact(s2::s2f13(ecids, &self.shared.config.ids)?)
                .await?,
        )
    }

    /// S2F15/S2F16: set equipment constants.
    pub async fn set_equipment_constants(&self, values: &[(Id, Item)]) -> Result<Ack, Error> {
        s2::parse_s2f16(
            &self
                .transact_long(s2::s2f15(values, &self.shared.config.ids)?)
                .await?,
        )
    }

    /// S2F29/S2F30: equipment constant namelist; none asks for all.
    pub async fn equipment_constant_names(&self, ecids: &[Id]) -> Result<Vec<ConstantName>, Error> {
        s2::parse_s2f30(
            &self
                .transact(s2::s2f29(ecids, &self.shared.config.ids)?)
                .await?,
        )
    }

    /// S2F17/S2F18: the equipment's date and time.
    pub async fn date_time(&self) -> Result<String, Error> {
        s2::parse_s2f18(&self.transact(s2::s2f17()).await?)
    }

    /// S2F31/S2F32: set the equipment's date and time.
    pub async fn set_date_time(&self, time: &str) -> Result<Ack, Error> {
        s2::parse_s2f32(&self.transact(s2::s2f31(time)).await?)
    }

    /// S2F33/S2F34: define reports. On DRACK 0 the definitions are recorded, so event
    /// reports carrying them are decoded with their VIDs.
    pub async fn define_reports(&self, reports: &[ReportDefinition]) -> Result<Ack, Error> {
        let config = &self.shared.config;
        let message = s2::s2f33(&config.dataid, reports, &config.ids)?;
        let ack = s2::parse_s2f34(&self.transact_long(message).await?)?;
        if ack.is_ok() {
            lock(&self.shared.registry).define(reports);
        }
        Ok(ack)
    }

    /// S2F33/S2F34 with no definitions: delete every report and its links.
    pub async fn delete_all_reports(&self) -> Result<Ack, Error> {
        let config = &self.shared.config;
        let message = s2::s2f33(&config.dataid, &[], &config.ids)?;
        let ack = s2::parse_s2f34(&self.transact(message).await?)?;
        if ack.is_ok() {
            lock(&self.shared.registry).clear();
        }
        Ok(ack)
    }

    /// S2F35/S2F36: link reports to events.
    pub async fn link_events(&self, links: &[EventLink]) -> Result<Ack, Error> {
        let config = &self.shared.config;
        s2::parse_s2f36(
            &self
                .transact_long(s2::s2f35(&config.dataid, links, &config.ids)?)
                .await?,
        )
    }

    /// S2F37/S2F38: enable or disable event reports; no CEIDs means every event.
    pub async fn enable_events(&self, enable: bool, ceids: &[Id]) -> Result<Ack, Error> {
        s2::parse_s2f38(
            &self
                .transact(s2::s2f37(enable, ceids, &self.shared.config.ids)?)
                .await?,
        )
    }

    /// S2F41/S2F42: host command.
    ///
    /// ```no_run
    /// # async fn run(host: secs_gem::GemHost) -> Result<(), secs_gem::Error> {
    /// use secs2::Item;
    /// let reply = host.host_command("PP-SELECT", &[(Item::ascii("PPID"), Item::ascii("ETCH-A"))]).await?;
    /// if !reply.hcack.is_accepted() {
    ///     println!("refused: {}", reply.hcack);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub async fn host_command(
        &self,
        rcmd: impl Into<Item>,
        parameters: &[(Item, Item)],
    ) -> Result<HostCommandReply, Error> {
        s2::parse_s2f42(&self.transact(s2::s2f41(rcmd, parameters)).await?)
    }

    /// S2F49/S2F50: enhanced host command, addressed to `objspec` (empty: the equipment
    /// itself). Sent with the configured DATAID.
    pub async fn enhanced_host_command(
        &self,
        objspec: &str,
        rcmd: impl Into<Item>,
        parameters: &[(Item, Item)],
    ) -> Result<HostCommandReply, Error> {
        let config = &self.shared.config;
        let message = s2::s2f49(&config.dataid, objspec, rcmd, parameters, &config.ids)?;
        s2::parse_s2f50(&self.transact_long(message).await?)
    }

    /// S2F21/S2F22: remote command, the older form without parameters.
    pub async fn remote_command(&self, rcmd: impl Into<Item>) -> Result<Ack, Error> {
        s2::parse_s2f22(&self.transact(s2::s2f21(rcmd)).await?)
    }

    /// S2F23/S2F24: start a trace; its samples arrive as [`GemEvent::Trace`].
    pub async fn start_trace(&self, trace: &TraceRequest) -> Result<Ack, Error> {
        s2::parse_s2f24(
            &self
                .transact(s2::s2f23(trace, &self.shared.config.ids)?)
                .await?,
        )
    }

    /// S2F23/S2F24 with no samples: stop the trace `trid`.
    pub async fn stop_trace(&self, trid: &Id) -> Result<Ack, Error> {
        self.start_trace(&TraceRequest {
            trid: trid.clone(),
            period: std::time::Duration::ZERO,
            total_samples: 0,
            group_size: 1,
            svids: Vec::new(),
        })
        .await
    }

    /// S2F25/S2F26: loopback diagnostic; returns what the equipment sent back.
    pub async fn loopback(&self, bytes: &[u8]) -> Result<Vec<u8>, Error> {
        s2::parse_s2f26(&self.transact(s2::s2f25(bytes)).await?)
    }

    /// S2F39/S2F40: may the host send a stream 2 message of `length` bytes? Sent with the
    /// configured DATAID. [`GemConfig::multi_block_inquire`] makes the host ask by itself.
    pub async fn multi_block_inquire(&self, length: u32) -> Result<Ack, Error> {
        let config = &self.shared.config;
        s2::parse_s2f40(
            &self
                .transact(s2::s2f39(&config.dataid, length, &config.ids)?)
                .await?,
        )
    }

    /// S2F43/S2F44: reset spooling: spool exactly these streams, each with the functions
    /// listed (none: all of the stream's). No streams turns spooling off.
    pub async fn reset_spooling(
        &self,
        streams: &[(u8, Vec<u8>)],
    ) -> Result<SpoolResetReply, Error> {
        s2::parse_s2f44(&self.transact(s2::s2f43(streams)).await?)
    }

    /// S2F45/S2F46: define variable limit attributes. Sent with the configured DATAID.
    pub async fn define_variable_limits(
        &self,
        variables: &[VariableLimits],
    ) -> Result<VariableLimitsReply, Error> {
        let config = &self.shared.config;
        let message = s2::s2f45(&config.dataid, variables, &config.ids)?;
        s2::parse_s2f46(&self.transact_long(message).await?)
    }

    /// S2F47/S2F48: variable limit attributes; none asks for every variable with limits.
    pub async fn variable_limits(
        &self,
        vids: &[Id],
    ) -> Result<Vec<(Id, Option<LimitAttributes>)>, Error> {
        s2::parse_s2f48(
            &self
                .transact(s2::s2f47(vids, &self.shared.config.ids)?)
                .await?,
        )
    }

    // ---- Stream 5 -----------------------------------------------------------------------

    /// S5F3/S5F4: enable or disable an alarm, or with `None` every alarm.
    pub async fn enable_alarms(&self, enable: bool, alid: Option<&Id>) -> Result<Ack, Error> {
        s5::parse_s5f4(
            &self
                .transact(s5::s5f3(enable, alid, &self.shared.config.ids)?)
                .await?,
        )
    }

    /// Enables every alarm: S5F3 with a zero-length ALID, which E5 defines as "all alarms".
    /// Equipment that refuses or aborts that form gets the alarms one by one instead: S5F5
    /// to list them, then an S5F3 for each. Returns the first refusal, or ACKC5 0.
    pub async fn enable_all_alarms(&self) -> Result<Ack, Error> {
        match self.enable_alarms(true, None).await {
            Ok(ack) if ack.is_ok() => return Ok(ack),
            Ok(ack) => debug!(%ack, "S5F3 for all alarms refused; enabling one by one"),
            Err(Error::Aborted { .. }) => {
                debug!("S5F3 for all alarms aborted; enabling one by one")
            }
            Err(e) => return Err(e),
        }
        let mut result = Ack {
            kind: crate::ack::AckKind::Ackc5,
            code: 0,
        };
        for alarm in self.list_alarms(&[]).await? {
            let ack = self.enable_alarms(true, Some(&alarm.alid)).await?;
            if !ack.is_ok() && result.is_ok() {
                result = ack;
            }
        }
        Ok(result)
    }

    /// S5F7/S5F8: the enabled alarms.
    pub async fn enabled_alarms(&self) -> Result<Vec<Alarm>, Error> {
        s5::parse_s5f8(&self.transact(s5::s5f7()).await?)
    }

    /// S5F5/S5F6: list alarms; none asks for all.
    pub async fn list_alarms(&self, alids: &[Id]) -> Result<Vec<Alarm>, Error> {
        s5::parse_s5f6(
            &self
                .transact(s5::s5f5(alids, &self.shared.config.ids)?)
                .await?,
        )
    }

    // ---- Stream 6 -----------------------------------------------------------------------

    /// S6F15/S6F16: the report of an event, decoded like an S6F11.
    pub async fn request_event_report(&self, ceid: &Id) -> Result<CollectionEvent, Error> {
        let reply = self
            .transact(s6::s6f15(ceid, &self.shared.config.ids)?)
            .await?;
        let report = s6::parse_s6f16(&reply)?;
        Ok(lock(&self.shared.registry).decode(report))
    }

    /// S6F17/S6F18: the annotated report of an event: values with their VIDs, whatever
    /// reports are defined.
    pub async fn request_annotated_event_report(
        &self,
        ceid: &Id,
    ) -> Result<CollectionEvent, Error> {
        s6::parse_s6f18(
            &self
                .transact(s6::s6f17(ceid, &self.shared.config.ids)?)
                .await?,
        )
    }

    /// S6F19/S6F20: the current values of one report.
    pub async fn request_report(&self, rptid: &Id) -> Result<Vec<Item>, Error> {
        s6::parse_s6f20(
            &self
                .transact(s6::s6f19(rptid, &self.shared.config.ids)?)
                .await?,
        )
    }

    /// S6F21/S6F22: the current values of one report, with their VIDs.
    pub async fn request_annotated_report(&self, rptid: &Id) -> Result<Vec<(Id, Item)>, Error> {
        s6::parse_s6f22(
            &self
                .transact(s6::s6f21(rptid, &self.shared.config.ids)?)
                .await?,
        )
    }

    /// S6F23/S6F24: have the spooled messages sent (`purge` false; they arrive as events),
    /// or thrown away (`purge` true).
    pub async fn request_spooled_data(&self, purge: bool) -> Result<Ack, Error> {
        s6::parse_s6f24(&self.transact(s6::s6f23(purge)).await?)
    }

    // ---- Stream 7 -----------------------------------------------------------------------

    /// S7F1/S7F2: may the host send a process program of `length` bytes?
    pub async fn process_program_inquire(&self, ppid: &str, length: u32) -> Result<Ack, Error> {
        s7::parse_s7f2(&self.transact(s7::s7f1(ppid, length)).await?)
    }

    /// S7F3/S7F4: send a process program.
    pub async fn send_process_program(&self, program: &ProcessProgram) -> Result<Ack, Error> {
        s7::parse_s7f4(&self.transact(s7::s7f3(program)).await?)
    }

    /// S7F5/S7F6: fetch a process program; `None` when the equipment denies it.
    pub async fn request_process_program(
        &self,
        ppid: &str,
    ) -> Result<Option<ProcessProgram>, Error> {
        s7::parse_s7f6(&self.transact(s7::s7f5(ppid)).await?)
    }

    /// S7F17/S7F18: delete process programs; none deletes all.
    pub async fn delete_process_programs(&self, ppids: &[&str]) -> Result<Ack, Error> {
        s7::parse_s7f18(&self.transact(s7::s7f17(ppids)).await?)
    }

    /// S7F19/S7F20: the process programs the equipment holds.
    pub async fn process_program_list(&self) -> Result<Vec<String>, Error> {
        s7::parse_s7f20(&self.transact(s7::s7f19()).await?)
    }

    // ---- Stream 10 ----------------------------------------------------------------------

    /// S10F3/S10F4: show a line of text on the equipment's terminal `tid`.
    pub async fn terminal_display(&self, tid: u8, text: &str) -> Result<Ack, Error> {
        s10::parse_s10f4(&self.transact(s10::s10f3(tid, text)).await?)
    }

    /// S10F5/S10F6: show several lines of text on the equipment's terminal `tid`.
    pub async fn terminal_display_lines(&self, tid: u8, lines: &[&str]) -> Result<Ack, Error> {
        s10::parse_s10f6(&self.transact(s10::s10f5(tid, lines)).await?)
    }
}

// ---------------------------------------------------------------------------------------
// The dispatcher.

async fn dispatch(shared: Weak<Shared>, mut events: LinkEvents, already_selected: bool) {
    let mut init: Option<JoinHandle<()>> = None;
    if already_selected {
        init = Some(tokio::spawn(initialize(shared.clone())));
    }
    while let Some(event) = events.recv().await {
        let Some(host) = shared.upgrade() else {
            break;
        };
        match event {
            LinkEvent::Primary(incoming) => handle_primary(&host, incoming).await,
            LinkEvent::Ready(event) => {
                if let Some(previous) = init.take() {
                    previous.abort();
                }
                host.emit(GemEvent::Transport(event));
                init = Some(tokio::spawn(initialize(shared.clone())));
            }
            LinkEvent::Down(event) => {
                if let Some(running) = init.take() {
                    running.abort();
                }
                host.set_comm(CommState::NotCommunicating);
                host.emit(GemEvent::Transport(event));
            }
            LinkEvent::Other(event) => host.emit(GemEvent::Transport(event)),
        }
    }
    if let Some(running) = init.take() {
        running.abort();
    }
    // The connection is closed for good: end the application's event stream.
    if let Some(host) = shared.upgrade() {
        lock(&host.events).take();
    }
}

/// Answers `incoming` with `body` when it expects a reply; failures (the connection just
/// dropped) are only logged: the event is still reported.
async fn answer(host: &Shared, incoming: &Incoming, body: Item) {
    if incoming.message.w_bit() {
        if let Err(e) = host.link.reply(incoming, Some(body)).await {
            debug!(error = %e, message = %incoming.message.name(), "could not answer");
        }
    }
}

async fn handle_primary(host: &Shared, incoming: Incoming) {
    let m = &incoming.message;
    let malformed = |error: Error| GemEvent::Malformed {
        message: incoming.message.clone(),
        error: error.to_string(),
    };
    match (m.stream(), m.function()) {
        (6, 11) => match s6::parse_s6f11(m) {
            Ok(report) => {
                answer(host, &incoming, s6::s6f12(0)).await;
                let event = lock(&host.registry).decode(report);
                host.emit(GemEvent::Collection(event));
            }
            Err(e) => {
                answer(host, &incoming, s6::s6f12(1)).await;
                host.emit(malformed(e));
            }
        },
        (6, 13) => match s6::parse_s6f13(m) {
            Ok(event) => {
                answer(host, &incoming, s6::s6f14(0)).await;
                host.emit(GemEvent::Collection(event));
            }
            Err(e) => {
                answer(host, &incoming, s6::s6f14(1)).await;
                host.emit(malformed(e));
            }
        },
        (6, 1) => match s6::parse_s6f1(m) {
            Ok(trace) => {
                answer(host, &incoming, s6::s6f2(0)).await;
                host.emit(GemEvent::Trace(trace));
            }
            Err(e) => {
                answer(host, &incoming, s6::s6f2(1)).await;
                host.emit(malformed(e));
            }
        },
        // A multi-block message is about to come: always welcome.
        (6, 5) => answer(host, &incoming, s6::s6f6(0)).await,
        // The equipment synchronizes its clock with the host's (E30 clock).
        (2, 17) => answer(host, &incoming, s2::s2f18(&(host.config.clock)())).await,
        (5, 1) => match s5::parse_s5f1(m) {
            Ok(alarm) => {
                answer(host, &incoming, s5::s5f2(0)).await;
                host.emit(GemEvent::Alarm(alarm));
            }
            Err(e) => {
                answer(host, &incoming, s5::s5f2(1)).await;
                host.emit(malformed(e));
            }
        },
        (10, 1) => match s10::parse_s10f1(m) {
            Ok(text) => {
                answer(host, &incoming, s10::s10f2(0)).await;
                host.emit(GemEvent::Terminal(text));
            }
            Err(e) => {
                answer(host, &incoming, s10::s10f2(1)).await;
                host.emit(malformed(e));
            }
        },
        (1, 13) => {
            // The equipment establishes communications: accept (E30 host behaviour).
            answer(host, &incoming, s1::s1f14(0)).await;
            host.set_comm(CommState::Communicating);
        }
        (1, 1) => answer(host, &incoming, Item::empty_list()).await,
        (9, _) => match s9::parse_s9(m) {
            Ok(s9) => {
                warn!(%s9, "equipment reported an error");
                host.emit(GemEvent::EquipmentError(s9));
            }
            Err(e) => host.emit(malformed(e)),
        },
        _ => {
            if host.config.unhandled == Unhandled::Abort && m.w_bit() {
                if let Err(e) = host.link.abort(&incoming).await {
                    debug!(error = %e, "could not abort an unhandled primary");
                }
            }
            host.emit(GemEvent::Unhandled(incoming));
        }
    }
}

// ---------------------------------------------------------------------------------------
// Initialization.

async fn initialize(shared: Weak<Shared>) {
    let Some(report) = run_initialization(&shared).await else {
        return;
    };
    if let Some(host) = shared.upgrade() {
        if report.succeeded() {
            info!(mdln = %report.online.mdln, "GEM initialization complete");
        } else {
            warn!(?report.steps, "GEM initialization had failed steps");
        }
        host.emit(GemEvent::Initialized(report));
    }
}

/// The sequence; `None` when the connection or the host went away.
async fn run_initialization(shared: &Weak<Shared>) -> Option<InitReport> {
    let mut report = InitReport::default();
    let host = || shared.upgrade().map(|shared| GemHost { shared });

    // Establish communications, until accepted.
    loop {
        let gem = host()?;
        if gem.comm_state() == CommState::Communicating && report.establish_attempts > 0 {
            break; // the equipment's own S1F13 got there first
        }
        report.establish_attempts += 1;
        let attempt = match gem.shared.config.establish {
            Establish::S1f13 => gem.establish_communications().await,
            Establish::S1f1 => gem.are_you_there().await.map(|online| {
                gem.shared.set_comm(CommState::Communicating);
                let accepted = Ack {
                    kind: crate::ack::AckKind::Commack,
                    code: 0,
                };
                (accepted, online)
            }),
        };
        match attempt {
            Ok((ack, online)) if ack.is_ok() => {
                report.online = online;
                break;
            }
            Ok((ack, _)) => debug!(%ack, "S1F13 refused; retrying"),
            Err(e) if connection_gone(&e) => return None,
            Err(e) => debug!(error = %e, "establishing communications failed; retrying"),
        }
        let retry = gem.shared.config.establish_retry;
        drop(gem);
        tokio::time::sleep(retry).await;
    }

    let gem = host()?;
    let config = gem.shared.config.clone();
    drop(gem);

    macro_rules! step {
        ($name:literal, |$g:ident| $call:expr) => {{
            let $g = host()?;
            let outcome = $call.await;
            drop($g);
            if let Err(ref e) = outcome {
                if connection_gone(e) {
                    return None;
                }
            }
            let ok = matches!(&outcome, Ok(ack) if Ack::is_accepted(*ack));
            report.steps.push(InitStep {
                step: $name,
                outcome: outcome.map(Some).map_err(|e| e.to_string()),
            });
            ok
        }};
    }

    if config.init.request_online {
        step!("S1F17 request on-line", |g| g.request_online());
    }
    if config.init.set_time {
        let time = (config.clock)();
        step!("S2F31 set date and time", |g| g.set_date_time(&time));
    }
    if config.init.define_reports && !(config.reports.is_empty() && config.links.is_empty()) {
        step!("S2F37 disable all events", |g| g.enable_events(false, &[]));
        step!("S2F33 delete all reports", |g| g.delete_all_reports());
        if !config.reports.is_empty() {
            step!("S2F33 define reports", |g| g
                .define_reports(&config.reports));
        }
        if !config.links.is_empty() {
            let linked = step!("S2F35 link events", |g| g.link_events(&config.links));
            if linked {
                let ceids: Vec<Id> = config.links.iter().map(|l| l.ceid.clone()).collect();
                step!("S2F37 enable linked events", |g| g
                    .enable_events(true, &ceids));
            }
        }
    }
    if config.init.enable_alarms {
        step!("S5F3 enable all alarms", |g| g.enable_all_alarms());
    }
    if config.control_state_svid.is_some() {
        let gem = host()?;
        match gem.control_state(None).await {
            Ok(state) => report.control_state = Some(state),
            Err(e) if connection_gone(&e) => return None,
            Err(e) => debug!(error = %e, "could not read the control state"),
        }
    }
    Some(report)
}
