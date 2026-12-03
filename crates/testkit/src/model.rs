//! The simulated tool's GEM model: its variables, events, alarms and the state the host
//! builds up (reports, links, enables), and the built-in answer to every host primary.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hsms::S9Error;
use secs2::{Format, Item, Message};

use crate::id::Id;
use crate::response::Response;

/// The E30 control state of the simulated tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ControlState {
    /// 1: off-line / equipment off-line: the operator took the tool off-line; S1F17 is
    /// refused.
    EquipmentOffline,
    /// 2: off-line / attempt on-line.
    AttemptOnline,
    /// 3: off-line / host off-line: the host sent S1F15; S1F17 brings it back.
    HostOffline,
    /// 4: on-line / local: remote commands are refused.
    OnlineLocal,
    /// 5: on-line / remote.
    OnlineRemote,
}

impl ControlState {
    /// The E30 ControlState value (1–5).
    pub fn code(self) -> u8 {
        match self {
            ControlState::EquipmentOffline => 1,
            ControlState::AttemptOnline => 2,
            ControlState::HostOffline => 3,
            ControlState::OnlineLocal => 4,
            ControlState::OnlineRemote => 5,
        }
    }

    /// Whether the tool is on-line (local or remote).
    pub fn is_online(self) -> bool {
        matches!(self, ControlState::OnlineLocal | ControlState::OnlineRemote)
    }
}

impl fmt::Display for ControlState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ControlState::EquipmentOffline => "off-line/equipment off-line",
            ControlState::AttemptOnline => "off-line/attempt on-line",
            ControlState::HostOffline => "off-line/host off-line",
            ControlState::OnlineLocal => "on-line/local",
            ControlState::OnlineRemote => "on-line/remote",
        })
    }
}

/// What kind of variable an ID names.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Kind {
    Status,
    Data,
    Constant { min: Item, max: Item, default: Item },
}

#[derive(Debug, Clone)]
pub(crate) struct Variable {
    pub id: Id,
    pub name: String,
    pub units: String,
    pub value: Item,
    pub kind: Kind,
}

#[derive(Debug, Clone)]
pub(crate) struct EventDef {
    pub id: Id,
    pub name: String,
    pub vids: Vec<Id>,
}

#[derive(Debug, Clone)]
pub(crate) struct AlarmDef {
    pub id: Id,
    pub category: u8,
    pub text: String,
    pub set_event: Option<Id>,
    pub clear_event: Option<Id>,
}

/// A trace the host started with S2F23.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trace {
    /// DSPER, the sample period.
    pub period: Duration,
    /// TOTSMP, the samples to take in all.
    pub total_samples: u32,
    /// REPGSZ, the samples per S6F1.
    pub group_size: u32,
    /// The status variables sampled.
    pub svids: Vec<Id>,
    /// The samples taken so far.
    pub samples_taken: u32,
}

/// A trace being run: when the next sample is due, and the samples not yet sent.
#[derive(Debug, Clone)]
pub(crate) struct TraceRun {
    pub due: tokio::time::Instant,
    pub pending: Vec<Item>,
}

/// The limit capability of a variable, as declared by the builder: UNITS, LIMITMIN,
/// LIMITMAX.
#[derive(Debug, Clone)]
pub(crate) struct LimitCapability {
    pub units: String,
    pub min: Item,
    pub max: Item,
}

/// What the host has done to the simulated tool so far, as [`Equipment::state`] returns it.
///
/// [`Equipment::state`]: crate::Equipment::state
#[derive(Debug, Clone, PartialEq)]
pub struct State {
    /// Whether an S1F13/S1F14 exchange succeeded on the current connection.
    pub communicating: bool,
    /// The control state.
    pub control_state: ControlState,
    /// Reports defined by S2F33: RPTID → VIDs.
    pub reports: BTreeMap<Id, Vec<Id>>,
    /// Links made by S2F35: CEID → RPTIDs.
    pub links: BTreeMap<Id, Vec<Id>>,
    /// Collection events enabled by S2F37.
    pub enabled_events: BTreeSet<Id>,
    /// Alarms enabled by S5F3.
    pub enabled_alarms: BTreeSet<Id>,
    /// Alarms currently set.
    pub active_alarms: BTreeSet<Id>,
    /// Process programs, by PPID (sent by S7F3 or defined by the builder).
    pub process_programs: BTreeMap<String, Item>,
    /// The time the host set with S2F31, if it did.
    pub clock: Option<String>,
    /// Terminal text from the host (S10F3, S10F5), oldest first: (TID, lines).
    pub terminal: Vec<(u8, Vec<String>)>,
    /// Remote commands from the host (S2F41, S2F49, S2F21), oldest first: (RCMD,
    /// parameters).
    pub commands: Vec<(String, Vec<(String, Item)>)>,
    /// Traces running (S2F23), by TRID.
    pub traces: BTreeMap<Id, Trace>,
    /// Streams to spool (S2F43): STRID → FCNIDs, empty for every function.
    pub spooling: BTreeMap<u8, Vec<u8>>,
    /// Messages spooled while the host could not be reached, oldest first.
    pub spool: Vec<Message>,
    /// Variable limits defined by S2F45: VID → LIMITID → (UPPERDB, LOWERDB).
    pub limits: BTreeMap<Id, BTreeMap<u8, (Item, Item)>>,
}

/// The simulated tool: its definitions and its state.
#[derive(Debug, Clone)]
pub(crate) struct Model {
    pub mdln: String,
    pub softrev: String,
    pub id_format: Format,
    pub strict_communication: bool,
    pub control_state_svid: Option<Id>,
    pub online_substate: ControlState,
    pub variables: Vec<Variable>,
    pub events: Vec<EventDef>,
    pub alarms: Vec<AlarmDef>,
    pub commands: HashMap<String, u8>,
    pub limit_capabilities: BTreeMap<Id, LimitCapability>,
    pub trace_runs: BTreeMap<Id, TraceRun>,
    /// Spooled messages to transmit once S6F24 is sent.
    pub spool_to_send: Vec<Message>,
    pub dataid: u32,
    pub state: State,
}

impl Default for Model {
    fn default() -> Model {
        Model {
            mdln: "SIM-EQ".into(),
            softrev: "1.0".into(),
            id_format: Format::U4,
            strict_communication: false,
            control_state_svid: None,
            online_substate: ControlState::OnlineRemote,
            variables: Vec::new(),
            events: Vec::new(),
            alarms: Vec::new(),
            commands: HashMap::new(),
            limit_capabilities: BTreeMap::new(),
            trace_runs: BTreeMap::new(),
            spool_to_send: Vec::new(),
            dataid: 0,
            state: State {
                communicating: false,
                control_state: ControlState::OnlineRemote,
                reports: BTreeMap::new(),
                links: BTreeMap::new(),
                enabled_events: BTreeSet::new(),
                enabled_alarms: BTreeSet::new(),
                active_alarms: BTreeSet::new(),
                process_programs: BTreeMap::new(),
                clock: None,
                terminal: Vec::new(),
                commands: Vec::new(),
                traces: BTreeMap::new(),
                spooling: BTreeMap::new(),
                spool: Vec::new(),
                limits: BTreeMap::new(),
            },
        }
    }
}

/// A body that is not what the message requires: refused with S9F7.
struct Illegal;

type Answer = Result<Response, Illegal>;

fn list(item: Option<&Item>) -> Result<&[Item], Illegal> {
    item.and_then(Item::as_list).ok_or(Illegal)
}

fn pair(item: &Item) -> Result<(&Item, &Item), Illegal> {
    match item.as_list() {
        Some([a, b]) => Ok((a, b)),
        _ => Err(Illegal),
    }
}

fn id(item: &Item) -> Result<Id, Illegal> {
    Id::from_item(item).ok_or(Illegal)
}

/// A list of IDs, either `<L <U4 1> <U4 2>>` or the vector `<U4 1 2>`: both are seen.
fn ids(item: Option<&Item>) -> Result<Vec<Id>, Illegal> {
    let item = item.ok_or(Illegal)?;
    if let Some(items) = item.as_list() {
        return items.iter().map(id).collect();
    }
    let n = item.len();
    if item.as_str().is_some() {
        return Ok(if n == 0 { Vec::new() } else { vec![id(item)?] });
    }
    (0..n)
        .map(|i| {
            element(item, i)
                .and_then(|e| Id::from_item(&e))
                .ok_or(Illegal)
        })
        .collect()
}

/// Element `i` of an integer vector as a single-value item.
fn element(item: &Item, i: usize) -> Option<Item> {
    Some(match item {
        Item::U1(v) => Item::u1(*v.get(i)?),
        Item::U2(v) => Item::u2(*v.get(i)?),
        Item::U4(v) => Item::u4(*v.get(i)?),
        Item::U8(v) => Item::u8(*v.get(i)?),
        Item::I1(v) => Item::i1(*v.get(i)?),
        Item::I2(v) => Item::i2(*v.get(i)?),
        Item::I4(v) => Item::i4(*v.get(i)?),
        Item::I8(v) => Item::i8(*v.get(i)?),
        _ => return None,
    })
}

/// An ID that may be zero-length (S5F3's "every alarm").
fn optional_id(item: &Item) -> Result<Option<Id>, Illegal> {
    if item.is_empty() && !item.is_list() {
        Ok(None)
    } else {
        id(item).map(Some)
    }
}

fn text(item: &Item) -> Result<String, Illegal> {
    item.as_str().map(str::to_string).ok_or(Illegal)
}

fn ack(code: u8) -> Response {
    Response::reply(Item::binary_byte(code))
}

impl Model {
    fn variable(&self, vid: &Id) -> Option<&Variable> {
        self.variables.iter().find(|v| &v.id == vid)
    }

    fn of_kind<'a>(
        &'a self,
        wanted: impl Fn(&Kind) -> bool + 'a,
    ) -> impl Iterator<Item = &'a Variable> {
        self.variables.iter().filter(move |v| wanted(&v.kind))
    }

    fn event(&self, ceid: &Id) -> Option<&EventDef> {
        self.events.iter().find(|e| &e.id == ceid)
    }

    fn alarm(&self, alid: &Id) -> Option<&AlarmDef> {
        self.alarms.iter().find(|a| &a.id == alid)
    }

    /// The current value of any variable, or `None` for an unknown VID.
    pub fn value(&self, vid: &Id) -> Option<Item> {
        if self.control_state_svid.as_ref() == Some(vid) {
            return Some(Item::u1(self.state.control_state.code()));
        }
        self.variable(vid).map(|v| v.value.clone())
    }

    fn is_vid(&self, vid: &Id) -> bool {
        self.control_state_svid.as_ref() == Some(vid) || self.variable(vid).is_some()
    }

    /// Sets a variable's value; `false` for an unknown VID.
    pub fn set_value(&mut self, vid: &Id, value: Item) -> bool {
        match self.variables.iter_mut().find(|v| &v.id == vid) {
            Some(v) => {
                v.value = value;
                true
            }
            None => false,
        }
    }

    fn out(&self, id: &Id) -> Item {
        id.to_item(self.id_format)
    }

    fn next_dataid(&mut self) -> Item {
        self.dataid = self.dataid.wrapping_add(1);
        self.out(&Id::from(self.dataid))
    }

    /// `<L [2] MDLN SOFTREV>`.
    pub fn identity(&self) -> Item {
        Item::list([
            Item::ascii(self.mdln.as_str()),
            Item::ascii(self.softrev.as_str()),
        ])
    }

    /// The reports linked to `ceid` with their current values: `<L <L RPTID <L V…>>…>`.
    fn linked_reports(&self, ceid: &Id) -> Item {
        let rptids = self.state.links.get(ceid).map(Vec::as_slice).unwrap_or(&[]);
        Item::list(
            rptids
                .iter()
                .map(|rptid| Item::list([self.out(rptid), self.report_values(rptid)])),
        )
    }

    fn report_values(&self, rptid: &Id) -> Item {
        let vids = self
            .state
            .reports
            .get(rptid)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        Item::list(
            vids.iter()
                .map(|vid| self.value(vid).unwrap_or_else(Item::empty_list)),
        )
    }

    /// The S6F11 body for `ceid`, or `None` when the event is not enabled.
    pub fn event_report(&mut self, ceid: &Id) -> Option<Item> {
        let name = self.event(ceid).map_or("", |e| e.name.as_str());
        if !self.state.enabled_events.contains(ceid) {
            tracing::debug!(%ceid, name, "event not enabled; not sent");
            return None;
        }
        tracing::debug!(%ceid, name, "event");
        Some(self.report_body(ceid))
    }

    fn report_body(&mut self, ceid: &Id) -> Item {
        let dataid = self.next_dataid();
        Item::list([dataid, self.out(ceid), self.linked_reports(ceid)])
    }

    /// Sets or clears an alarm. Returns the S5F1 body when the alarm is enabled, and the
    /// event (set or clear CEID) to trigger, if any. `None` for an unknown alarm.
    pub fn change_alarm(&mut self, alid: &Id, set: bool) -> Option<(Option<Item>, Option<Id>)> {
        let alarm = self.alarm(alid)?.clone();
        if set {
            self.state.active_alarms.insert(alid.clone());
        } else {
            self.state.active_alarms.remove(alid);
        }
        let alcd = alarm.category & 0x7F | if set { 0x80 } else { 0 };
        let body = self.state.enabled_alarms.contains(alid).then(|| {
            Item::list([
                Item::binary_byte(alcd),
                self.out(alid),
                Item::ascii(alarm.text.as_str()),
            ])
        });
        let event = if set {
            alarm.set_event
        } else {
            alarm.clear_event
        };
        Some((body, event))
    }

    fn alarm_entry(&self, alid: &Id) -> Item {
        match self.alarm(alid) {
            Some(a) => {
                let set = self.state.active_alarms.contains(alid);
                Item::list([
                    Item::binary_byte(a.category & 0x7F | if set { 0x80 } else { 0 }),
                    self.out(alid),
                    Item::ascii(a.text.as_str()),
                ])
            }
            None => Item::list([Item::empty(Format::Binary), self.out(alid), Item::ascii("")]),
        }
    }

    /// The built-in answer to a host primary. Mutates the state as the real tool would.
    pub fn respond(&mut self, message: &Message) -> Response {
        let sf = (message.stream(), message.function());
        if self.strict_communication && !self.state.communicating && sf != (1, 13) {
            return Response::Abort;
        }
        if !self.state.control_state.is_online() && !matches!(sf, (1, 13) | (1, 17)) {
            return Response::Abort;
        }
        match self.answer(message) {
            Ok(response) => response,
            Err(Illegal) => Response::Refuse(S9Error::IllegalData),
        }
    }

    fn answer(&mut self, message: &Message) -> Answer {
        let body = message.body();
        Ok(match (message.stream(), message.function()) {
            (1, 1) => Response::reply(self.identity()),
            (1, 3) => {
                let wanted = self.requested_status(body)?;
                Response::reply(Item::list(
                    wanted
                        .iter()
                        .map(|v| self.value(v).unwrap_or_else(Item::empty_list)),
                ))
            }
            (1, 11) => {
                let wanted = self.requested_status(body)?;
                Response::reply(Item::list(wanted.iter().map(|vid| self.name_entry(vid))))
            }
            (1, 13) => {
                self.state.communicating = true;
                Response::reply(Item::list([Item::binary_byte(0), self.identity()]))
            }
            (1, 15) => {
                self.state.control_state = ControlState::HostOffline;
                ack(0)
            }
            (1, 17) => match self.state.control_state {
                s if s.is_online() => ack(2),
                ControlState::EquipmentOffline => ack(1),
                _ => {
                    self.state.control_state = self.online_substate;
                    ack(0)
                }
            },
            (1, 21) => {
                let wanted = self.requested(body, |k| *k == Kind::Data)?;
                Response::reply(Item::list(wanted.iter().map(|vid| self.name_entry(vid))))
            }
            (1, 23) => {
                let wanted = match ids(body)? {
                    all if all.is_empty() => self.events.iter().map(|e| e.id.clone()).collect(),
                    some => some,
                };
                Response::reply(Item::list(wanted.iter().map(|ceid| {
                    let (name, vids) = self
                        .event(ceid)
                        .map_or(("", &[][..]), |e| (e.name.as_str(), e.vids.as_slice()));
                    Item::list([
                        self.out(ceid),
                        Item::ascii(name),
                        Item::list(vids.iter().map(|v| self.out(v))),
                    ])
                })))
            }
            (2, 13) => {
                let wanted = self.requested(body, |k| matches!(k, Kind::Constant { .. }))?;
                Response::reply(Item::list(
                    wanted
                        .iter()
                        .map(|v| self.value(v).unwrap_or_else(Item::empty_list)),
                ))
            }
            (2, 15) => self.set_constants(list(body)?)?,
            (2, 17) => Response::reply(Item::ascii(
                self.state.clock.clone().unwrap_or_else(utc_now),
            )),
            (2, 29) => {
                let wanted = self.requested(body, |k| matches!(k, Kind::Constant { .. }))?;
                Response::reply(Item::list(
                    wanted.iter().map(|ecid| self.constant_entry(ecid)),
                ))
            }
            (2, 31) => {
                let time = text(body.ok_or(Illegal)?)?;
                let valid =
                    matches!(time.len(), 12 | 16) && time.bytes().all(|b| b.is_ascii_digit());
                if valid {
                    self.state.clock = Some(time);
                }
                ack(if valid { 0 } else { 1 })
            }
            (2, 33) => self.define_reports(list(body)?)?,
            (2, 35) => self.link_events(list(body)?)?,
            (2, 37) => {
                let (ceed, ceids) = match list(body)? {
                    [ceed, ceids] => (ceed, ceids),
                    _ => return Err(Illegal),
                };
                let enable = ceed
                    .as_bool()
                    .or_else(|| ceed.to_u64().map(|v| v != 0))
                    .ok_or(Illegal)?;
                let ceids = match ids(Some(ceids))? {
                    all if all.is_empty() => self.events.iter().map(|e| e.id.clone()).collect(),
                    some => some,
                };
                if ceids.iter().any(|c| self.event(c).is_none()) {
                    return Ok(ack(1));
                }
                for ceid in ceids {
                    if enable {
                        self.state.enabled_events.insert(ceid);
                    } else {
                        self.state.enabled_events.remove(&ceid);
                    }
                }
                ack(0)
            }
            (2, 21) => {
                let rcmd = text(body.ok_or(Illegal)?)?;
                let cmda = self.command_ack(&rcmd);
                self.state.commands.push((rcmd, Vec::new()));
                ack(cmda)
            }
            (2, 23) => self.trace(list(body)?)?,
            (2, 25) => match body {
                Some(abs @ Item::Binary(_)) => Response::reply(abs.clone()),
                _ => return Err(Illegal),
            },
            (2, 39) => {
                pair(body.ok_or(Illegal)?)?;
                ack(0)
            }
            (2, 41) => {
                let (rcmd, params) = pair(body.ok_or(Illegal)?)?;
                self.host_command(rcmd, params)?
            }
            (2, 43) => self.reset_spooling(list(body)?)?,
            (2, 45) => self.define_limits(list(body)?)?,
            (2, 47) => {
                let wanted = match ids(body)? {
                    all if all.is_empty() => self.limit_capabilities.keys().cloned().collect(),
                    some => some,
                };
                Response::reply(Item::list(wanted.iter().map(|vid| self.limit_entry(vid))))
            }
            (2, 49) => {
                let [_dataid, _objspec, rcmd, params] = list(body)? else {
                    return Err(Illegal);
                };
                self.host_command(rcmd, params)?
            }
            (5, 3) => {
                let (aled, alid) = pair(body.ok_or(Illegal)?)?;
                let enable = aled.to_u64().ok_or(Illegal)? & 0x80 != 0;
                let alids = match optional_id(alid)? {
                    Some(alid) if self.alarm(&alid).is_none() => return Ok(ack(1)),
                    Some(alid) => vec![alid],
                    None => self.alarms.iter().map(|a| a.id.clone()).collect(),
                };
                for alid in alids {
                    if enable {
                        self.state.enabled_alarms.insert(alid);
                    } else {
                        self.state.enabled_alarms.remove(&alid);
                    }
                }
                ack(0)
            }
            (5, 5) => {
                let wanted = match ids(body)? {
                    all if all.is_empty() => self.alarms.iter().map(|a| a.id.clone()).collect(),
                    some => some,
                };
                Response::reply(Item::list(wanted.iter().map(|a| self.alarm_entry(a))))
            }
            (5, 7) => Response::reply(Item::list(
                self.state
                    .enabled_alarms
                    .iter()
                    .map(|a| self.alarm_entry(a)),
            )),
            (6, 15) => {
                let ceid = id(body.ok_or(Illegal)?)?;
                Response::reply(self.report_body(&ceid))
            }
            (6, 17) => {
                let ceid = id(body.ok_or(Illegal)?)?;
                Response::reply(self.annotated_body(&ceid))
            }
            (6, 19) => {
                let rptid = id(body.ok_or(Illegal)?)?;
                Response::reply(self.report_values(&rptid))
            }
            (6, 21) => {
                let rptid = id(body.ok_or(Illegal)?)?;
                Response::reply(self.annotated_values(&rptid))
            }
            // RSDC 0: transmit the spool (after S6F24), 1: purge it. RSDA 2 when empty.
            (6, 23) => {
                let rsdc = body.and_then(Item::to_u64).ok_or(Illegal)?;
                if self.state.spool.is_empty() {
                    return Ok(ack(2));
                }
                let spooled = std::mem::take(&mut self.state.spool);
                if rsdc == 0 {
                    self.spool_to_send = spooled;
                }
                ack(0)
            }
            (7, 1) => {
                pair(body.ok_or(Illegal)?)?;
                ack(0)
            }
            (7, 3) => {
                let (ppid, ppbody) = pair(body.ok_or(Illegal)?)?;
                self.state
                    .process_programs
                    .insert(text(ppid)?, ppbody.clone());
                ack(0)
            }
            (7, 5) => {
                let ppid = text(body.ok_or(Illegal)?)?;
                Response::reply(match self.state.process_programs.get(&ppid) {
                    Some(ppbody) => Item::list([Item::ascii(ppid.as_str()), ppbody.clone()]),
                    None => Item::empty_list(),
                })
            }
            (7, 17) => {
                let ppids = list(body)?
                    .iter()
                    .map(text)
                    .collect::<Result<Vec<_>, _>>()?;
                if ppids.is_empty() {
                    self.state.process_programs.clear();
                } else if ppids
                    .iter()
                    .any(|p| !self.state.process_programs.contains_key(p))
                {
                    return Ok(ack(4));
                } else {
                    for ppid in ppids {
                        self.state.process_programs.remove(&ppid);
                    }
                }
                ack(0)
            }
            (7, 19) => Response::reply(Item::list(
                self.state
                    .process_programs
                    .keys()
                    .map(|p| Item::ascii(p.as_str())),
            )),
            (10, 3) => {
                let (tid, line) = pair(body.ok_or(Illegal)?)?;
                let tid = tid
                    .to_u64()
                    .and_then(|t| u8::try_from(t).ok())
                    .ok_or(Illegal)?;
                self.state.terminal.push((tid, vec![text(line)?]));
                ack(0)
            }
            (10, 5) => {
                let (tid, lines) = pair(body.ok_or(Illegal)?)?;
                let tid = tid
                    .to_u64()
                    .and_then(|t| u8::try_from(t).ok())
                    .ok_or(Illegal)?;
                let lines = lines
                    .as_list()
                    .ok_or(Illegal)?
                    .iter()
                    .map(text)
                    .collect::<Result<Vec<_>, _>>()?;
                self.state.terminal.push((tid, lines));
                ack(0)
            }
            (1 | 2 | 5 | 6 | 7 | 10, _) => Response::Refuse(S9Error::UnrecognizedFunction),
            _ => Response::Refuse(S9Error::UnrecognizedStream),
        })
    }

    /// The reports linked to `ceid` with their VIDs and current values:
    /// `<L <L RPTID <L <L VID V>…>>…>`.
    fn annotated_values(&self, rptid: &Id) -> Item {
        let vids = self
            .state
            .reports
            .get(rptid)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        Item::list(vids.iter().map(|vid| {
            Item::list([
                self.out(vid),
                self.value(vid).unwrap_or_else(Item::empty_list),
            ])
        }))
    }

    fn annotated_body(&mut self, ceid: &Id) -> Item {
        let dataid = self.next_dataid();
        let rptids = self.state.links.get(ceid).cloned().unwrap_or_default();
        Item::list([
            dataid,
            self.out(ceid),
            Item::list(
                rptids
                    .iter()
                    .map(|rptid| Item::list([self.out(rptid), self.annotated_values(rptid)])),
            ),
        ])
    }

    /// The S6F13 body for `ceid`, or `None` when the event is not enabled.
    pub fn annotated_event_report(&mut self, ceid: &Id) -> Option<Item> {
        if !self.state.enabled_events.contains(ceid) {
            tracing::debug!(%ceid, "event not enabled; not sent");
            return None;
        }
        Some(self.annotated_body(ceid))
    }

    /// HCACK or CMDA for `rcmd`: 2 unless on-line/remote, else the builder's code, or 1.
    fn command_ack(&self, rcmd: &str) -> u8 {
        if self.state.control_state != ControlState::OnlineRemote {
            2
        } else {
            self.commands.get(rcmd).copied().unwrap_or(1)
        }
    }

    /// S2F41 and S2F49: RCMD and its parameters.
    fn host_command(&mut self, rcmd: &Item, params: &Item) -> Answer {
        let rcmd = text(rcmd)?;
        let params = params
            .as_list()
            .ok_or(Illegal)?
            .iter()
            .map(|p| pair(p).and_then(|(n, v)| Ok((text(n)?, v.clone()))))
            .collect::<Result<Vec<_>, _>>()?;
        let hcack = self.command_ack(&rcmd);
        self.state.commands.push((rcmd, params));
        Ok(Response::reply(Item::list([
            Item::binary_byte(hcack),
            Item::empty_list(),
        ])))
    }

    /// S2F23. TIAACK 1: no SVIDs; 3: DSPER is not `hhmmss` or `hhmmsscc`, or zero; 4: an
    /// unknown SVID; 5: REPGSZ 0 or above TOTSMP. TOTSMP 0 stops the trace.
    fn trace(&mut self, body: &[Item]) -> Answer {
        let [trid, dsper, totsmp, repgsz, svids] = body else {
            return Err(Illegal);
        };
        let trid = id(trid)?;
        let period = parse_dsper(&text(dsper)?);
        let total = totsmp.to_u64().ok_or(Illegal)?;
        let group = repgsz.to_u64().ok_or(Illegal)?;
        let svids = ids(Some(svids))?;
        if total == 0 {
            self.state.traces.remove(&trid);
            self.trace_runs.remove(&trid);
            return Ok(ack(0));
        }
        let code = match period {
            _ if svids.is_empty() => 1,
            None => 3,
            Some(p) if p.is_zero() => 3,
            _ if svids.iter().any(|v| !self.is_vid(v)) => 4,
            _ if group == 0 || group > total => 5,
            _ => 0,
        };
        if code != 0 {
            return Ok(ack(code));
        }
        let period = period.expect("checked");
        let (total, group) = (
            u32::try_from(total).unwrap_or(u32::MAX),
            u32::try_from(group).unwrap_or(u32::MAX),
        );
        self.state.traces.insert(
            trid.clone(),
            Trace {
                period,
                total_samples: total,
                group_size: group,
                svids,
                samples_taken: 0,
            },
        );
        self.trace_runs.insert(
            trid,
            TraceRun {
                due: tokio::time::Instant::now() + period,
                pending: Vec::new(),
            },
        );
        Ok(ack(0))
    }

    /// When the next trace sample is due, if a trace runs.
    pub fn next_trace_due(&self) -> Option<tokio::time::Instant> {
        self.trace_runs.values().map(|r| r.due).min()
    }

    /// Takes the samples due at `now`; returns the S6F1 bodies of the groups completed.
    pub fn take_trace_samples(&mut self, now: tokio::time::Instant) -> Vec<Item> {
        let due: Vec<Id> = self
            .trace_runs
            .iter()
            .filter(|(_, r)| r.due <= now)
            .map(|(trid, _)| trid.clone())
            .collect();
        let mut out = Vec::new();
        for trid in due {
            let Some(trace) = self.state.traces.get(&trid).cloned() else {
                self.trace_runs.remove(&trid);
                continue;
            };
            let values: Vec<Item> = trace
                .svids
                .iter()
                .map(|v| self.value(v).unwrap_or_else(Item::empty_list))
                .collect();
            let taken = trace.samples_taken + 1;
            let run = self.trace_runs.get_mut(&trid).expect("due");
            run.pending.extend(values);
            run.due += trace.period;
            let complete = taken % trace.group_size == 0 || taken == trace.total_samples;
            if complete {
                let values = std::mem::take(&mut run.pending);
                out.push(Item::list([
                    self.out(&trid),
                    Item::u4(taken),
                    Item::ascii(utc_now()),
                    Item::List(values),
                ]));
            }
            if taken >= trace.total_samples {
                self.state.traces.remove(&trid);
                self.trace_runs.remove(&trid);
            } else if let Some(t) = self.state.traces.get_mut(&trid) {
                t.samples_taken = taken;
            }
        }
        out
    }

    /// S2F43. STRACK 1: stream 1, which E30 never spools; 4: a secondary (even)
    /// function. Nothing is changed on an error; no streams turns spooling off.
    fn reset_spooling(&mut self, body: &[Item]) -> Answer {
        let mut parsed = Vec::new();
        let mut refused = Vec::new();
        for entry in body {
            let (strid, fcnids) = pair(entry)?;
            let strid = strid
                .to_u64()
                .and_then(|s| u8::try_from(s).ok())
                .ok_or(Illegal)?;
            let fcnids = ids(Some(fcnids))?
                .iter()
                .map(|f| match f {
                    Id::Num(n) => u8::try_from(*n).map_err(|_| Illegal),
                    Id::Text(_) => Err(Illegal),
                })
                .collect::<Result<Vec<u8>, _>>()?;
            let strack = if strid == 1 {
                Some(1)
            } else if fcnids.iter().any(|f| f % 2 == 0) {
                Some(4)
            } else {
                None
            };
            if let Some(strack) = strack {
                refused.push(Item::list([
                    Item::u1(strid),
                    Item::binary_byte(strack),
                    Item::list(fcnids.iter().map(|&f| Item::u1(f))),
                ]));
            }
            parsed.push((strid, fcnids));
        }
        if !refused.is_empty() {
            return Ok(Response::reply(Item::list([
                Item::binary_byte(1),
                Item::List(refused),
            ])));
        }
        self.state.spooling = parsed.into_iter().collect();
        Ok(Response::reply(Item::list([
            Item::binary_byte(0),
            Item::empty_list(),
        ])))
    }

    /// S2F45. LVACK 1: no such variable; 2: no limit capability; 4 with LIMITACK 3
    /// (UPPERDB above LIMITMAX), 4 (LOWERDB below LIMITMIN), 5 (UPPERDB below LOWERDB).
    /// All or nothing.
    fn define_limits(&mut self, body: &[Item]) -> Answer {
        let [_dataid, variables] = body else {
            return Err(Illegal);
        };
        let mut errors = Vec::new();
        let mut changes = Vec::new();
        for variable in variables.as_list().ok_or(Illegal)? {
            let (vid, limits) = pair(variable)?;
            let vid = id(vid)?;
            let limits = limits.as_list().ok_or(Illegal)?;
            let objection = |lvack: u8, limit: Option<(u8, u8)>| {
                Item::list([
                    self.out(&vid),
                    Item::binary_byte(lvack),
                    match limit {
                        Some((limitid, limitack)) => {
                            Item::list([Item::binary_byte(limitid), Item::binary_byte(limitack)])
                        }
                        None => Item::empty_list(),
                    },
                ])
            };
            if !self.is_vid(&vid) {
                errors.push(objection(1, None));
                continue;
            }
            let Some(capability) = self.limit_capabilities.get(&vid) else {
                errors.push(objection(2, None));
                continue;
            };
            let mut parsed = Vec::new();
            for limit in limits {
                let (limitid, deadband) = pair(limit)?;
                let limitid = limitid
                    .to_u64()
                    .and_then(|l| u8::try_from(l).ok())
                    .ok_or(Illegal)?;
                let deadband = match deadband.as_list().ok_or(Illegal)? {
                    [] => None,
                    [upper, lower] => Some((upper.clone(), lower.clone())),
                    _ => return Err(Illegal),
                };
                if let Some((upper, lower)) = &deadband {
                    let number = |i: &Item| i.to_f64().ok_or(Illegal);
                    let (u, l) = (number(upper)?, number(lower)?);
                    let limitack = if capability.max.to_f64().is_some_and(|max| u > max) {
                        Some(3)
                    } else if capability.min.to_f64().is_some_and(|min| l < min) {
                        Some(4)
                    } else if u < l {
                        Some(5)
                    } else {
                        None
                    };
                    if let Some(limitack) = limitack {
                        errors.push(objection(4, Some((limitid, limitack))));
                        continue;
                    }
                }
                parsed.push((limitid, deadband));
            }
            changes.push((vid, parsed));
        }
        if !errors.is_empty() {
            return Ok(Response::reply(Item::list([
                Item::binary_byte(1),
                Item::List(errors),
            ])));
        }
        for (vid, limits) in changes {
            if limits.is_empty() {
                self.state.limits.remove(&vid);
                continue;
            }
            let defined = self.state.limits.entry(vid).or_default();
            for (limitid, deadband) in limits {
                match deadband {
                    Some(deadband) => {
                        defined.insert(limitid, deadband);
                    }
                    None => {
                        defined.remove(&limitid);
                    }
                }
            }
        }
        self.state.limits.retain(|_, l| !l.is_empty());
        Ok(Response::reply(Item::list([
            Item::binary_byte(0),
            Item::empty_list(),
        ])))
    }

    /// An S2F48 entry: `<L [2] VID <L [0 or 4] UNITS LIMITMIN LIMITMAX <L …>>>`.
    fn limit_entry(&self, vid: &Id) -> Item {
        let attributes = match self.limit_capabilities.get(vid) {
            None => Item::empty_list(),
            Some(c) => {
                let limits = self.state.limits.get(vid).cloned().unwrap_or_default();
                Item::list([
                    Item::ascii(c.units.as_str()),
                    c.min.clone(),
                    c.max.clone(),
                    Item::list(limits.into_iter().map(|(limitid, (upper, lower))| {
                        Item::list([Item::binary_byte(limitid), upper, lower])
                    })),
                ])
            }
        };
        Item::list([self.out(vid), attributes])
    }

    /// Whether `SxFy` from the equipment is one the host asked to spool (S2F43).
    pub fn spools(&self, stream: u8, function: u8) -> bool {
        self.state
            .spooling
            .get(&stream)
            .is_some_and(|functions| functions.is_empty() || functions.contains(&function))
    }

    /// The IDs a request names, or every variable of the kind for an empty list.
    fn requested(
        &self,
        body: Option<&Item>,
        kind: impl Fn(&Kind) -> bool,
    ) -> Result<Vec<Id>, Illegal> {
        let wanted = ids(body)?;
        if !wanted.is_empty() {
            return Ok(wanted);
        }
        Ok(self.of_kind(kind).map(|v| v.id.clone()).collect())
    }

    /// As [`requested`](Model::requested) for status variables, which include the control
    /// state SV.
    fn requested_status(&self, body: Option<&Item>) -> Result<Vec<Id>, Illegal> {
        let wanted = ids(body)?;
        if !wanted.is_empty() {
            return Ok(wanted);
        }
        let mut all: Vec<Id> = self
            .of_kind(|k| *k == Kind::Status)
            .map(|v| v.id.clone())
            .collect();
        if let Some(svid) = &self.control_state_svid {
            if self.variable(svid).is_none() {
                all.push(svid.clone());
            }
        }
        Ok(all)
    }

    fn name_entry(&self, vid: &Id) -> Item {
        let (name, units) = match self.variable(vid) {
            Some(v) => (v.name.as_str(), v.units.as_str()),
            None if self.control_state_svid.as_ref() == Some(vid) => ("ControlState", ""),
            None => ("", ""),
        };
        Item::list([self.out(vid), Item::ascii(name), Item::ascii(units)])
    }

    fn constant_entry(&self, ecid: &Id) -> Item {
        match self.variable(ecid) {
            Some(Variable {
                name,
                units,
                kind: Kind::Constant { min, max, default },
                ..
            }) => Item::list([
                self.out(ecid),
                Item::ascii(name.as_str()),
                min.clone(),
                max.clone(),
                default.clone(),
                Item::ascii(units.as_str()),
            ]),
            _ => Item::list([
                self.out(ecid),
                Item::ascii(""),
                Item::ascii(""),
                Item::ascii(""),
                Item::ascii(""),
                Item::ascii(""),
            ]),
        }
    }

    /// S2F15: every ECID must exist and every value be within its range, or nothing is set.
    fn set_constants(&mut self, entries: &[Item]) -> Answer {
        let mut changes = Vec::new();
        for entry in entries {
            let (ecid, value) = pair(entry)?;
            let ecid = id(ecid)?;
            let Some(Variable {
                kind: Kind::Constant { min, max, .. },
                ..
            }) = self.variable(&ecid)
            else {
                return Ok(ack(1));
            };
            if let (Some(v), Some(lo), Some(hi)) = (value.to_f64(), min.to_f64(), max.to_f64()) {
                if v < lo || v > hi {
                    return Ok(ack(3));
                }
            }
            changes.push((ecid, value.clone()));
        }
        for (ecid, value) in changes {
            self.set_value(&ecid, value);
        }
        Ok(ack(0))
    }

    /// S2F33. DRACK 3: an RPTID already defined (or twice in the message); 4: a VID that
    /// does not exist. Nothing is changed on an error.
    fn define_reports(&mut self, body: &[Item]) -> Answer {
        let [_dataid, reports] = body else {
            return Err(Illegal);
        };
        let reports = reports.as_list().ok_or(Illegal)?;
        if reports.is_empty() {
            self.state.reports.clear();
            self.state.links.clear();
            return Ok(ack(0));
        }
        let mut parsed = Vec::new();
        let mut seen = BTreeSet::new();
        for report in reports {
            let (rptid, vids) = pair(report)?;
            let rptid = id(rptid)?;
            let vids = ids(Some(vids))?;
            if !seen.insert(rptid.clone()) {
                return Ok(ack(3));
            }
            parsed.push((rptid, vids));
        }
        for (rptid, vids) in &parsed {
            if !vids.is_empty() && self.state.reports.contains_key(rptid) {
                return Ok(ack(3));
            }
            if vids.iter().any(|v| !self.is_vid(v)) {
                return Ok(ack(4));
            }
        }
        for (rptid, vids) in parsed {
            if vids.is_empty() {
                self.state.reports.remove(&rptid);
                for rptids in self.state.links.values_mut() {
                    rptids.retain(|r| r != &rptid);
                }
                self.state.links.retain(|_, rptids| !rptids.is_empty());
            } else {
                self.state.reports.insert(rptid, vids);
            }
        }
        Ok(ack(0))
    }

    /// S2F35. LRACK 3: the CEID is already linked; 4: no such CEID; 5: no such RPTID.
    /// Nothing is changed on an error.
    fn link_events(&mut self, body: &[Item]) -> Answer {
        let [_dataid, links] = body else {
            return Err(Illegal);
        };
        let mut parsed = Vec::new();
        for link in links.as_list().ok_or(Illegal)? {
            let (ceid, rptids) = pair(link)?;
            parsed.push((id(ceid)?, ids(Some(rptids))?));
        }
        for (ceid, rptids) in &parsed {
            if self.event(ceid).is_none() {
                return Ok(ack(4));
            }
            if rptids.iter().any(|r| !self.state.reports.contains_key(r)) {
                return Ok(ack(5));
            }
            if !rptids.is_empty() && self.state.links.contains_key(ceid) {
                return Ok(ack(3));
            }
        }
        for (ceid, rptids) in parsed {
            if rptids.is_empty() {
                self.state.links.remove(&ceid);
            } else {
                self.state.links.insert(ceid, rptids);
            }
        }
        Ok(ack(0))
    }
}

/// DSPER, `hhmmss` or `hhmmsscc`, as a duration; `None` when it is neither.
fn parse_dsper(dsper: &str) -> Option<Duration> {
    if !matches!(dsper.len(), 6 | 8) || !dsper.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let field = |i: usize| dsper[i..i + 2].parse::<u64>().ok();
    let (h, m, s) = (field(0)?, field(2)?, field(4)?);
    if m > 59 || s > 59 {
        return None;
    }
    let cc = if dsper.len() == 8 { field(6)? } else { 0 };
    Some(Duration::from_secs(h * 3600 + m * 60 + s) + Duration::from_millis(cc * 10))
}

/// The current UTC time as `YYYYMMDDhhmmsscc`.
pub(crate) fn utc_now() -> String {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let seconds = since.as_secs();
    let (y, m, d) = civil_from_days((seconds / 86_400) as i64);
    let rest = seconds % 86_400;
    format!(
        "{y:04}{m:02}{d:02}{:02}{:02}{:02}{:02}",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60,
        since.subsec_millis() / 10
    )
}

/// Days since 1970-01-01 to (year, month, day) (H. Hinnant's `civil_from_days`).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calendar() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(11_016), (2000, 2, 29));
        assert_eq!(civil_from_days(47_541), (2100, 3, 1));
        assert_eq!(utc_now().len(), 16);
    }

    #[test]
    fn sample_periods() {
        assert_eq!(parse_dsper("000130"), Some(Duration::from_secs(90)));
        assert_eq!(parse_dsper("00000050"), Some(Duration::from_millis(500)));
        assert_eq!(parse_dsper("006000"), None);
        assert_eq!(parse_dsper("1"), None);
        assert_eq!(parse_dsper("00a000"), None);
    }

    #[test]
    fn id_lists_in_both_shapes() {
        let as_list = Item::list([Item::u4(1), Item::u2(2)]);
        let as_vector = Item::U4(vec![1, 2]);
        assert_eq!(
            ids(Some(&as_list)).ok(),
            Some(vec![Id::from(1u8), Id::from(2u8)])
        );
        assert_eq!(
            ids(Some(&as_vector)).ok(),
            Some(vec![Id::from(1u8), Id::from(2u8)])
        );
        assert_eq!(ids(Some(&Item::U4(vec![]))).ok(), Some(vec![]));
        assert_eq!(ids(Some(&Item::ascii(""))).ok(), Some(vec![]));
        assert!(ids(Some(&Item::F4(vec![1.0]))).is_err());
        assert!(ids(None).is_err());
    }
}
