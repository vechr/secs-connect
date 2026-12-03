//! The simulated equipment: how it is built, started and driven.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use hsms::{SelectStatus, Timeouts};
use secs2::{Format, Item, Message};
use tokio::net::TcpListener;
use tokio::sync::mpsc;

use crate::error::Error;
use crate::id::{Id, is_id_format};
use crate::link::{self, Kill, LinkConfig, Shared};
use crate::model::{
    AlarmDef, ControlState, EventDef, Kind, LimitCapability, Model, State, Variable,
};
use crate::response::{Handler, Response};

/// What became of a message the equipment was asked to send.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    /// Sent; the host acknowledged with this code (ACKC6, ACKC5, ACKC10).
    Acknowledged(u8),
    /// Not sent: the host has not enabled this event or alarm.
    NotEnabled,
    /// Not sent: the equipment is off-line.
    Offline,
    /// Not sent: strict communication is on and no S1F13/S1F14 exchange has succeeded.
    NotCommunicating,
    /// Not sent but spooled: the host asked to spool the message (S2F43) and cannot be
    /// reached now (not connected, or not communicating). S6F23 sends it later.
    Spooled,
}

/// Builds an [`Equipment`]: its identity, variables, events, alarms, scripts and faults.
///
/// ```
/// use secs2::Item;
/// use secs_testkit::{Equipment, Response};
///
/// # async fn run() -> Result<(), secs_testkit::Error> {
/// let equipment = Equipment::builder()
///     .identity("REFLOW-7", "2.1")
///     .status_variable(1001u32, "Temp", "C", Item::f4(245.0))
///     .data_variable(3001u32, "LotId", "", Item::ascii("LOT-1"))
///     .collection_event(5001u32, "LotStarted", [3001u32, 1001])
///     .alarm(7001u32, 4, "Overheat")
///     .remote_command("START", 0)
///     // S2F41 "STOP" is refused by script, every time:
///     .on(2, 41, |m| match m.body().and_then(|b| b.get(0)).and_then(|r| r.as_str()) {
///         Some("STOP") => Response::sml("<L [2] <B 2> <L [0]>>"),
///         _ => Response::Default,
///     })
///     .listen("127.0.0.1:0".parse().unwrap())
///     .await?;
/// println!("simulated tool on {}", equipment.addr());
/// # Ok(())
/// # }
/// ```
pub struct EquipmentBuilder {
    pub(crate) model: Model,
    config: LinkConfig,
    handlers: HashMap<(u8, u8), Handler>,
    prompt: Duration,
}

impl Default for EquipmentBuilder {
    fn default() -> EquipmentBuilder {
        EquipmentBuilder {
            model: Model::default(),
            config: LinkConfig {
                device_id: 0,
                timeouts: Timeouts::default(),
                select_status: SelectStatus::Ok,
                answer_linktest: true,
                initiate_communication: false,
                establish_retry: Duration::from_secs(10),
                max_message_length: 16 * 1024 * 1024,
            },
            handlers: HashMap::new(),
            prompt: Duration::from_secs(5),
        }
    }
}

impl EquipmentBuilder {
    /// The device id (session id of data messages). Default 0.
    pub fn device_id(mut self, device_id: u16) -> Self {
        self.config.device_id = device_id;
        self
    }

    /// The HSMS timers: T3 for the equipment's own primaries, T5 between connection
    /// attempts (active), T6 for Select.rsp (active), T7 for Select.req (passive), T8.
    /// Default: E37's. `linktest` is ignored: the equipment answers linktests, it does not
    /// send them.
    pub fn timeouts(mut self, timeouts: Timeouts) -> Self {
        self.config.timeouts = timeouts;
        self
    }

    /// MDLN and SOFTREV, sent in S1F2, S1F13 and S1F14. Default `"SIM-EQ"`, `"1.0"`.
    pub fn identity(mut self, mdln: &str, softrev: &str) -> Self {
        self.model.mdln = mdln.into();
        self.model.softrev = softrev.into();
        self
    }

    /// The format the equipment sends its IDs in (DATAID, CEID, RPTID, VID, ALID, ECID):
    /// an integer format or `A`. Default `U4`.
    pub fn id_format(mut self, format: Format) -> Self {
        self.model.id_format = format;
        self
    }

    fn variable(
        mut self,
        id: impl Into<Id>,
        name: &str,
        units: &str,
        value: Item,
        kind: Kind,
    ) -> Self {
        self.model.variables.push(Variable {
            id: id.into(),
            name: name.into(),
            units: units.into(),
            value,
            kind,
        });
        self
    }

    /// A status variable: read by S1F3, named by S1F11, usable in reports.
    pub fn status_variable(
        self,
        svid: impl Into<Id>,
        name: &str,
        units: &str,
        value: Item,
    ) -> Self {
        self.variable(svid, name, units, value, Kind::Status)
    }

    /// A data variable: only in reports, named by S1F21.
    pub fn data_variable(self, dvid: impl Into<Id>, name: &str, units: &str, value: Item) -> Self {
        self.variable(dvid, name, units, value, Kind::Data)
    }

    /// An equipment constant: read by S2F13, set by S2F15 (within `min..=max` when both
    /// are numeric), described by S2F29, usable in reports. `value` is also its default.
    pub fn equipment_constant(
        self,
        ecid: impl Into<Id>,
        name: &str,
        units: &str,
        value: Item,
        min: Item,
        max: Item,
    ) -> Self {
        let kind = Kind::Constant {
            min,
            max,
            default: value.clone(),
        };
        self.variable(ecid, name, units, value, kind)
    }

    /// The status variable that reports the control state (E30 ControlState, `U1` 1–5).
    pub fn control_state_svid(mut self, svid: impl Into<Id>) -> Self {
        self.model.control_state_svid = Some(svid.into());
        self
    }

    /// A collection event and the variables S1F23 says it has.
    pub fn collection_event(
        mut self,
        ceid: impl Into<Id>,
        name: &str,
        vids: impl IntoIterator<Item = impl Into<Id>>,
    ) -> Self {
        self.model.events.push(EventDef {
            id: ceid.into(),
            name: name.into(),
            vids: vids.into_iter().map(Into::into).collect(),
        });
        self
    }

    /// An alarm with its category (ALCD bits 0–6) and text.
    pub fn alarm(mut self, alid: impl Into<Id>, category: u8, text: &str) -> Self {
        self.model.alarms.push(AlarmDef {
            id: alid.into(),
            category,
            text: text.into(),
            set_event: None,
            clear_event: None,
        });
        self
    }

    /// The collection events an alarm triggers when it is set and cleared (E30 requires
    /// both).
    pub fn alarm_events(
        mut self,
        alid: impl Into<Id>,
        set: impl Into<Id>,
        clear: impl Into<Id>,
    ) -> Self {
        let alid = alid.into();
        if let Some(a) = self.model.alarms.iter_mut().find(|a| a.id == alid) {
            a.set_event = Some(set.into());
            a.clear_event = Some(clear.into());
        }
        self
    }

    /// Gives variable `vid` the capability of limits (S2F45, S2F47): its units and the range
    /// a deadband must stay within.
    pub fn variable_limits(
        mut self,
        vid: impl Into<Id>,
        units: &str,
        min: Item,
        max: Item,
    ) -> Self {
        self.model.limit_capabilities.insert(
            vid.into(),
            LimitCapability {
                units: units.into(),
                min,
                max,
            },
        );
        self
    }

    /// A remote command (S2F41, S2F49 or S2F21 RCMD) and the HCACK (CMDA) it gets. Others
    /// get 1.
    pub fn remote_command(mut self, rcmd: &str, hcack: u8) -> Self {
        self.model.commands.insert(rcmd.into(), hcack);
        self
    }

    /// A process program the equipment already holds.
    pub fn process_program(mut self, ppid: &str, body: Item) -> Self {
        self.model.state.process_programs.insert(ppid.into(), body);
        self
    }

    /// The initial control state. Default on-line/remote.
    pub fn control_state(mut self, state: ControlState) -> Self {
        self.model.state.control_state = state;
        if state.is_online() {
            self.model.online_substate = state;
        }
        self
    }

    /// Abort (`SxF0`) every primary but S1F13 until communication is established, as E30
    /// prescribes, and send nothing of the equipment's own. Default off: answer at once.
    pub fn strict_communication(mut self, strict: bool) -> Self {
        self.model.strict_communication = strict;
        self
    }

    /// Send S1F13 after select, again every `retry` until the host accepts it. Default
    /// off: wait for the host's S1F13.
    pub fn initiate_communication(mut self, retry: Duration) -> Self {
        self.config.initiate_communication = true;
        self.config.establish_retry = retry;
        self
    }

    /// The SelectStatus answered to Select.req (passive). Anything but `Ok` refuses the
    /// session. Default `Ok`.
    pub fn select_status(mut self, status: SelectStatus) -> Self {
        self.config.select_status = status;
        self
    }

    /// Whether Linktest.req is answered. Default true; false lets the host's T6 expire.
    pub fn answer_linktest(mut self, answer: bool) -> Self {
        self.config.answer_linktest = answer;
        self
    }

    /// How long [`Equipment::expect`] and the `wait_*` methods wait. Default 5 s.
    pub fn prompt(mut self, prompt: Duration) -> Self {
        self.prompt = prompt;
        self
    }

    /// Answers every host primary `SxFy` (`stream`, `function`) with `handler`, unless a
    /// [`once`](Equipment::once) response is queued for it. Returning
    /// [`Response::Default`] falls back to the built-in behaviour.
    pub fn on(
        mut self,
        stream: u8,
        function: u8,
        handler: impl Fn(&Message) -> Response + Send + Sync + 'static,
    ) -> Self {
        self.handlers.insert((stream, function), Arc::new(handler));
        self
    }

    fn validate(&self) -> Result<(), Error> {
        let m = &self.model;
        if !is_id_format(m.id_format) {
            return Err(Error::InvalidConfig(format!(
                "IDs cannot be sent as {:?}",
                m.id_format
            )));
        }
        if self.config.device_id > hsms::MAX_DEVICE_ID {
            return Err(Error::InvalidConfig(format!(
                "device id {} above {}",
                self.config.device_id,
                hsms::MAX_DEVICE_ID
            )));
        }
        let is_vid = |v: &Id| {
            m.variables.iter().any(|x| &x.id == v) || m.control_state_svid.as_ref() == Some(v)
        };
        for event in &m.events {
            if let Some(vid) = event.vids.iter().find(|v| !is_vid(v)) {
                return Err(Error::InvalidConfig(format!(
                    "event {} names unknown variable {vid}",
                    event.id
                )));
            }
        }
        for alarm in &m.alarms {
            for ceid in alarm.set_event.iter().chain(&alarm.clear_event) {
                if !m.events.iter().any(|e| &e.id == ceid) {
                    return Err(Error::InvalidConfig(format!(
                        "alarm {} names unknown event {ceid}",
                        alarm.id
                    )));
                }
            }
        }
        Ok(())
    }

    fn build(self, addr: SocketAddr) -> Result<(Equipment, Arc<Shared>), Error> {
        self.validate()?;
        let (sender, receiver) = mpsc::unbounded_channel();
        let shared = Arc::new(Shared::new(self.config, self.model, self.handlers, sender));
        tokio::spawn(run_traces(Arc::downgrade(&shared)));
        let equipment = Equipment {
            inner: Arc::new(Inner {
                shared: shared.clone(),
                received: tokio::sync::Mutex::new(receiver),
                addr,
                prompt: self.prompt,
            }),
        };
        Ok((equipment, shared))
    }

    /// Starts the equipment in passive mode: it listens on `addr` (port 0 picks one, see
    /// [`Equipment::addr`]) and serves one host connection at a time.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidConfig`], or [`Error::Bind`] when the address cannot be bound.
    pub async fn listen(self, addr: SocketAddr) -> Result<Equipment, Error> {
        self.validate()?;
        let listener = TcpListener::bind(addr).await.map_err(Error::Bind)?;
        let addr = listener.local_addr().map_err(Error::Bind)?;
        let (equipment, shared) = self.build(addr)?;
        tokio::spawn(link::listen(shared, listener));
        Ok(equipment)
    }

    /// Starts the equipment in active mode: it connects to a passive host at `addr`, and
    /// again T5 after every connection ends. Returns at once.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidConfig`].
    pub fn connect(self, addr: SocketAddr) -> Result<Equipment, Error> {
        let (equipment, shared) = self.build(addr)?;
        tokio::spawn(link::connect(shared, addr));
        Ok(equipment)
    }
}

struct Inner {
    shared: Arc<Shared>,
    received: tokio::sync::Mutex<mpsc::UnboundedReceiver<Message>>,
    addr: SocketAddr,
    prompt: Duration,
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.shared.shutdown.send_replace(true);
    }
}

/// A running simulated equipment. Cheap to clone; it stops (Separate.req, then close) when
/// [`close`](Equipment::close) runs or the last clone is dropped.
#[derive(Clone)]
pub struct Equipment {
    inner: Arc<Inner>,
}

impl Equipment {
    /// A builder with the defaults: device id 0, E37 timers, IDs as `U4`, on-line/remote,
    /// no variables, events or alarms.
    pub fn builder() -> EquipmentBuilder {
        EquipmentBuilder::default()
    }

    fn shared(&self) -> &Shared {
        &self.inner.shared
    }

    /// Passive: the address it listens on. Active: the host's address.
    pub fn addr(&self) -> SocketAddr {
        self.inner.addr
    }

    /// Whether a host is connected and selected.
    pub fn is_selected(&self) -> bool {
        *self.shared().selected.borrow()
    }

    /// Waits until a host is selected.
    ///
    /// # Errors
    ///
    /// [`Error::NotSelected`] after the prompt time (default 5 s).
    pub async fn wait_selected(&self) -> Result<(), Error> {
        let mut selected = self.shared().selected.subscribe();
        tokio::time::timeout(self.inner.prompt, selected.wait_for(|s| *s))
            .await
            .map_err(|_| Error::NotSelected)?
            .map_err(|_| Error::Closed)?;
        Ok(())
    }

    /// Waits until communication is established (S1F13/S1F14, either side's).
    ///
    /// # Errors
    ///
    /// [`Error::NotCommunicating`] after the prompt time.
    pub async fn wait_communicating(&self) -> Result<(), Error> {
        let deadline = tokio::time::Instant::now() + self.inner.prompt;
        while !self.state().communicating {
            if tokio::time::Instant::now() >= deadline {
                return Err(Error::NotCommunicating);
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        Ok(())
    }

    /// The next primary the host sent, in order; `None` once the equipment is closed.
    pub async fn recv(&self) -> Option<Message> {
        self.inner.received.lock().await.recv().await
    }

    /// The next primary the host sent, if one is waiting.
    pub fn try_recv(&self) -> Option<Message> {
        self.inner.received.try_lock().ok()?.try_recv().ok()
    }

    /// The next primary the host sent, which must be `name` (e.g. `"S2F33"`).
    ///
    /// # Panics
    ///
    /// When the host sends something else first, or nothing within the prompt time: this
    /// is an assertion for tests.
    pub async fn expect(&self, name: &str) -> Message {
        match tokio::time::timeout(self.inner.prompt, self.recv()).await {
            Ok(Some(message)) => {
                assert_eq!(
                    message.name(),
                    name,
                    "expected {name}, the host sent {message}"
                );
                message
            }
            Ok(None) => panic!("expected {name}, the equipment is closed"),
            Err(_) => panic!(
                "expected {name}, the host sent nothing within {:?}",
                self.inner.prompt
            ),
        }
    }

    /// Asserts the host sends nothing for `period`.
    ///
    /// # Panics
    ///
    /// When it does.
    pub async fn expect_quiet(&self, period: Duration) {
        if let Ok(Some(message)) = tokio::time::timeout(period, self.recv()).await {
            panic!("expected nothing, the host sent {message}");
        }
    }

    /// Every primary the host has sent, oldest first (whether or not taken by
    /// [`recv`](Equipment::recv)).
    pub fn history(&self) -> Vec<Message> {
        self.shared()
            .history
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// A copy of the GEM state: reports, links, enables, alarms, control state, …
    pub fn state(&self) -> State {
        self.shared().model().state.clone()
    }

    /// Changes the control state (as the operator would at the tool).
    pub fn set_control_state(&self, state: ControlState) {
        let mut model = self.shared().model();
        model.state.control_state = state;
        if state.is_online() {
            model.online_substate = state;
        }
    }

    /// Sets a variable's current value.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownId`] for a VID the builder did not define.
    pub fn set_value(&self, vid: impl Into<Id>, value: Item) -> Result<(), Error> {
        let vid = vid.into();
        if self.shared().model().set_value(&vid, value) {
            Ok(())
        } else {
            Err(Error::UnknownId(format!("variable {vid}")))
        }
    }

    /// The current value of a variable.
    pub fn value(&self, vid: impl Into<Id>) -> Option<Item> {
        self.shared().model().value(&vid.into())
    }

    /// Queues `response` for the next host primary `SxFy`, ahead of any handler. Several
    /// queued responses are used in order, one per message.
    pub fn once(&self, stream: u8, function: u8, response: Response) {
        self.shared()
            .once
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry((stream, function))
            .or_default()
            .push_back(response);
    }

    /// Whether this equipment may send (or spool) its own `SxFy` now.
    fn gate(&self, stream: u8, function: u8) -> Option<Delivery> {
        let model = self.shared().model();
        if !model.state.control_state.is_online() {
            Some(Delivery::Offline)
        } else if model.strict_communication
            && !model.state.communicating
            && !model.spools(stream, function)
        {
            Some(Delivery::NotCommunicating)
        } else {
            None
        }
    }

    async fn acknowledged(&self, stream: u8, function: u8, body: Item) -> Result<Delivery, Error> {
        let message = Message::new(stream, function, true, Some(body)).expect("stream below 128");
        if spool(self.shared(), &message) {
            return Ok(Delivery::Spooled);
        }
        let reply = self.send(message).await?.ok_or(Error::ConnectionLost)?;
        let code = reply
            .body()
            .and_then(Item::to_u64)
            .and_then(|c| u8::try_from(c).ok())
            .filter(|_| reply.function() == function + 1);
        match code {
            Some(code) => Ok(Delivery::Acknowledged(code)),
            None => Err(Error::UnexpectedReply(reply)),
        }
    }

    /// Triggers collection event `ceid`: when the host enabled it, sends S6F11 with the
    /// reports linked to it, holding the variables' current values, and waits for S6F12.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownId`] for an event the builder did not define; the transport errors
    /// of [`send`](Equipment::send).
    pub async fn trigger(&self, ceid: impl Into<Id>) -> Result<Delivery, Error> {
        let ceid = ceid.into();
        if !self.shared().model().events.iter().any(|e| e.id == ceid) {
            return Err(Error::UnknownId(format!("event {ceid}")));
        }
        if let Some(not_sent) = self.gate(6, 11) {
            return Ok(not_sent);
        }
        let body = self.shared().model().event_report(&ceid);
        match body {
            Some(body) => self.acknowledged(6, 11, body).await,
            None => Ok(Delivery::NotEnabled),
        }
    }

    /// As [`trigger`](Equipment::trigger), with an annotated event report (S6F13): every
    /// value with its VID. Waits for S6F14.
    ///
    /// # Errors
    ///
    /// As [`trigger`](Equipment::trigger).
    pub async fn trigger_annotated(&self, ceid: impl Into<Id>) -> Result<Delivery, Error> {
        let ceid = ceid.into();
        if !self.shared().model().events.iter().any(|e| e.id == ceid) {
            return Err(Error::UnknownId(format!("event {ceid}")));
        }
        if let Some(not_sent) = self.gate(6, 13) {
            return Ok(not_sent);
        }
        let body = self.shared().model().annotated_event_report(&ceid);
        match body {
            Some(body) => self.acknowledged(6, 13, body).await,
            None => Ok(Delivery::NotEnabled),
        }
    }

    /// Asks the host for its time (S2F17), as equipment that synchronizes its clock does;
    /// returns the TIME of S2F18.
    ///
    /// # Errors
    ///
    /// The transport errors of [`send`](Equipment::send), and [`Error::UnexpectedReply`]
    /// when the reply is not S2F18 with a text.
    pub async fn request_time(&self) -> Result<String, Error> {
        let request = Message::new(2, 17, true, None).expect("stream below 128");
        let reply = self.send(request).await?.ok_or(Error::ConnectionLost)?;
        match (reply.function(), reply.body().and_then(Item::as_str)) {
            (18, Some(time)) => Ok(time.to_string()),
            _ => Err(Error::UnexpectedReply(reply)),
        }
    }

    /// Sets alarm `alid`: S5F1 when the host enabled it, then its set event, if any.
    ///
    /// # Errors
    ///
    /// As [`trigger`](Equipment::trigger).
    pub async fn set_alarm(&self, alid: impl Into<Id>) -> Result<Delivery, Error> {
        self.change_alarm(alid.into(), true).await
    }

    /// Clears alarm `alid`: S5F1 when the host enabled it, then its clear event, if any.
    ///
    /// # Errors
    ///
    /// As [`trigger`](Equipment::trigger).
    pub async fn clear_alarm(&self, alid: impl Into<Id>) -> Result<Delivery, Error> {
        self.change_alarm(alid.into(), false).await
    }

    async fn change_alarm(&self, alid: Id, set: bool) -> Result<Delivery, Error> {
        let change = self.shared().model().change_alarm(&alid, set);
        let Some((body, event)) = change else {
            return Err(Error::UnknownId(format!("alarm {alid}")));
        };
        if let Some(not_sent) = self.gate(5, 1) {
            return Ok(not_sent);
        }
        let delivery = match body {
            Some(body) => self.acknowledged(5, 1, body).await?,
            None => Delivery::NotEnabled,
        };
        if let Some(ceid) = event {
            self.trigger(ceid).await?;
        }
        Ok(delivery)
    }

    /// Sends terminal text to the host (S10F1) and waits for S10F2.
    ///
    /// # Errors
    ///
    /// The transport errors of [`send`](Equipment::send).
    pub async fn send_terminal(&self, tid: u8, text: &str) -> Result<Delivery, Error> {
        if let Some(not_sent) = self.gate(10, 1) {
            return Ok(not_sent);
        }
        let body = Item::list([Item::binary_byte(tid), Item::ascii(text)]);
        self.acknowledged(10, 1, body).await
    }

    /// Sends any message to the host; with the W-bit, waits up to T3 for the reply.
    ///
    /// # Errors
    ///
    /// [`Error::NotSelected`], [`Error::ReplyTimeout`], [`Error::ConnectionLost`],
    /// [`Error::Rejected`], [`Error::Aborted`] (`SxF0`), [`Error::Decode`],
    /// [`Error::Closed`].
    pub async fn send(&self, message: Message) -> Result<Option<Message>, Error> {
        self.shared().transact(message).await
    }

    /// Writes bytes on the connection as they are: a malformed frame, half a message, …
    ///
    /// # Errors
    ///
    /// [`Error::NotSelected`] without a connection, [`Error::ConnectionLost`].
    pub async fn send_raw(&self, bytes: &[u8]) -> Result<(), Error> {
        self.shared().write_raw(bytes).await
    }

    /// Closes the connection without Separate.req, as a crashing tool would. A passive
    /// equipment accepts the host's next connection; an active one reconnects after T5.
    pub fn disconnect(&self) {
        self.shared().kill(Kill::Drop);
    }

    /// Sends Separate.req and closes the connection; the equipment keeps running.
    pub fn separate(&self) {
        self.shared().kill(Kill::Separate);
    }

    /// Stops the equipment: Separate.req when selected, then close; the listener stops too.
    pub async fn close(&self) {
        self.shared().shutdown.send_replace(true);
        let mut selected = self.shared().selected.subscribe();
        let _ = tokio::time::timeout(self.inner.prompt, selected.wait_for(|s| !*s)).await;
    }
}

/// Runs the traces the host started (S2F23): takes each sample when it is due and sends
/// S6F1 for every complete group, while a host is selected and the equipment may send.
/// Ends with the equipment.
async fn run_traces(shared: std::sync::Weak<Shared>) {
    loop {
        let (due, mut shutdown) = {
            let Some(shared) = shared.upgrade() else {
                return;
            };
            let due = shared.model().next_trace_due();
            (due, shared.shutdown.subscribe())
        };
        let changed = async {
            match shared.upgrade() {
                Some(shared) => shared.traces_changed.notified().await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            _ = shutdown.wait_for(|stop| *stop) => return,
            () = changed => continue,
            () = async {
                match due {
                    Some(due) => tokio::time::sleep_until(due).await,
                    None => std::future::pending().await,
                }
            } => {}
        }
        let Some(shared) = shared.upgrade() else {
            return;
        };
        let (groups, may_send) = {
            let mut model = shared.model();
            let groups = model.take_trace_samples(tokio::time::Instant::now());
            let may_send = model.state.control_state.is_online()
                && (!model.strict_communication || model.state.communicating);
            (groups, may_send)
        };
        if !may_send {
            continue;
        }
        for body in groups {
            let s6f1 = Message::new(6, 1, true, Some(body)).expect("stream below 128");
            if spool(&shared, &s6f1) || !*shared.selected.borrow() {
                continue;
            }
            let shared = shared.clone();
            tokio::spawn(async move {
                if let Err(e) = shared.transact(s6f1).await {
                    tracing::debug!(error = %e, "trace data not delivered");
                }
            });
        }
    }
}

/// Spools `message` when the host asked for its stream and function (S2F43) and cannot be
/// reached now: not connected, or not communicating. Returns whether it did.
fn spool(shared: &Shared, message: &Message) -> bool {
    let selected = *shared.selected.borrow();
    let mut model = shared.model();
    let unreachable = !selected || !model.state.communicating;
    if unreachable && model.spools(message.stream(), message.function()) {
        tracing::debug!(message = %message.name(), "spooled");
        model.state.spool.push(message.clone());
        true
    } else {
        false
    }
}
