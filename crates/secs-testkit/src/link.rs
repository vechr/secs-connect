//! The equipment side of HSMS-SS: one connection at a time, select, linktest, separate,
//! and the dispatch of host primaries to scripts and the GEM model.
//!
//! Written against `hsms`'s frame types only, not its connection, so that the simulated
//! equipment is an independent peer for the host it tests, and so that it can break the
//! protocol on purpose.

use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hsms::{Frame, Header, RejectReason, SType, SelectStatus, Timeouts, read_frame};
use secs2::{Item, Message};
use tokio::io::AsyncWriteExt;
use tokio::net::tcp::OwnedWriteHalf;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::time::Instant;
use tracing::{debug, info, warn};

use crate::error::Error;
use crate::model::Model;
use crate::response::{Handler, Response};

/// Connection settings, fixed by the builder.
#[derive(Debug, Clone)]
pub(crate) struct LinkConfig {
    pub device_id: u16,
    pub timeouts: Timeouts,
    pub select_status: SelectStatus,
    pub answer_linktest: bool,
    pub initiate_communication: bool,
    pub establish_retry: Duration,
    pub max_message_length: u32,
}

/// How the current connection should end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kill {
    /// Close the socket at once.
    Drop,
    /// Separate.req, then close.
    Separate,
}

struct Conn {
    writer: OwnedWriteHalf,
    generation: u64,
}

struct Pending {
    stream: u8,
    function: u8,
    reply: oneshot::Sender<Result<Frame, Error>>,
}

pub(crate) struct Shared {
    pub config: LinkConfig,
    pub model: Mutex<Model>,
    pub handlers: HashMap<(u8, u8), Handler>,
    pub once: Mutex<HashMap<(u8, u8), VecDeque<Response>>>,
    pub history: Mutex<Vec<Message>>,
    pub received: mpsc::UnboundedSender<Message>,
    pub selected: watch::Sender<bool>,
    pub shutdown: watch::Sender<bool>,
    /// Woken when the host starts or stops a trace.
    pub traces_changed: tokio::sync::Notify,
    conn: tokio::sync::Mutex<Option<Conn>>,
    generation: AtomicU64,
    system: AtomicU32,
    pending: Mutex<HashMap<u32, Pending>>,
    kill: Mutex<Option<(u64, oneshot::Sender<Kill>)>>,
}

impl Shared {
    pub fn new(
        config: LinkConfig,
        model: Model,
        handlers: HashMap<(u8, u8), Handler>,
        received: mpsc::UnboundedSender<Message>,
    ) -> Shared {
        Shared {
            config,
            model: Mutex::new(model),
            handlers,
            once: Mutex::new(HashMap::new()),
            history: Mutex::new(Vec::new()),
            received,
            selected: watch::channel(false).0,
            shutdown: watch::channel(false).0,
            traces_changed: tokio::sync::Notify::new(),
            conn: tokio::sync::Mutex::new(None),
            generation: AtomicU64::new(0),
            system: AtomicU32::new(0),
            pending: Mutex::new(HashMap::new()),
            kill: Mutex::new(None),
        }
    }

    pub fn model(&self) -> std::sync::MutexGuard<'_, Model> {
        self.model.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn next_system(&self) -> u32 {
        self.system.fetch_add(1, Ordering::Relaxed).wrapping_add(1)
    }

    /// Writes `frame` on the current connection, or on connection `generation` only.
    pub async fn write(&self, frame: &Frame, generation: Option<u64>) -> Result<(), Error> {
        let mut conn = self.conn.lock().await;
        let Some(c) = conn.as_mut() else {
            return Err(Error::NotSelected);
        };
        if generation.is_some_and(|g| g != c.generation) {
            return Err(Error::ConnectionLost);
        }
        debug!(header = %frame.header, len = frame.body.len(), "equipment >>");
        c.writer
            .write_all(&frame.to_bytes())
            .await
            .map_err(|_| Error::ConnectionLost)
    }

    /// Writes raw bytes on the current connection.
    pub async fn write_raw(&self, bytes: &[u8]) -> Result<(), Error> {
        let mut conn = self.conn.lock().await;
        let c = conn.as_mut().ok_or(Error::NotSelected)?;
        c.writer
            .write_all(bytes)
            .await
            .map_err(|_| Error::ConnectionLost)
    }

    /// Ends the current connection.
    pub fn kill(&self, how: Kill) {
        if let Some((_, kill)) = self.kill.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = kill.send(how);
        }
    }

    fn kill_generation(&self, generation: u64, how: Kill) {
        let mut slot = self.kill.lock().unwrap_or_else(|e| e.into_inner());
        if slot.as_ref().is_some_and(|(g, _)| *g == generation) {
            if let Some((_, kill)) = slot.take() {
                let _ = kill.send(how);
            }
        }
    }

    /// Sends a primary to the host and, with the W-bit, waits up to T3 for its reply.
    pub async fn transact(&self, message: Message) -> Result<Option<Message>, Error> {
        if *self.shutdown.borrow() {
            return Err(Error::Closed);
        }
        if !*self.selected.borrow() {
            return Err(Error::NotSelected);
        }
        let body = message.encode_body().map_err(|e| Error::Encode(e.into()))?;
        let system = self.next_system();
        let header = Header::data(
            self.config.device_id,
            message.stream(),
            message.function(),
            message.w_bit(),
            system,
        );
        let receiver = message.w_bit().then(|| {
            let (reply, receiver) = oneshot::channel();
            self.pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(
                    system,
                    Pending {
                        stream: message.stream(),
                        function: message.function(),
                        reply,
                    },
                );
            receiver
        });
        debug!("equipment sends {message}");
        if let Err(e) = self.write(&Frame { header, body }, None).await {
            self.pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&system);
            return Err(e);
        }
        let Some(receiver) = receiver else {
            return Ok(None);
        };
        let frame = match tokio::time::timeout(self.config.timeouts.t3, receiver).await {
            Ok(Ok(result)) => result?,
            Ok(Err(_)) => return Err(Error::ConnectionLost),
            Err(_) => {
                self.pending
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&system);
                return Err(Error::ReplyTimeout);
            }
        };
        let h = frame.header;
        if h.function() == 0 {
            return Err(Error::Aborted);
        }
        Message::decode_body(h.stream(), h.function(), h.w_bit(), &frame.body)
            .map(Some)
            .map_err(Error::Decode)
    }

    fn fail_pending(&self) {
        let pending = std::mem::take(&mut *self.pending.lock().unwrap_or_else(|e| e.into_inner()));
        for (_, p) in pending {
            let _ = p.reply.send(Err(Error::ConnectionLost));
        }
    }
}

/// Accepts host connections on `listener` until shutdown, one at a time; a second
/// connection while one is served is closed at once (E37.1 R1-2).
pub(crate) async fn listen(shared: Arc<Shared>, listener: TcpListener) {
    let mut shutdown = shared.shutdown.subscribe();
    let busy = Arc::new(tokio::sync::Mutex::new(()));
    loop {
        let accepted = tokio::select! {
            accepted = listener.accept() => accepted,
            _ = shutdown.wait_for(|s| *s) => return,
        };
        let Ok((stream, peer)) = accepted else {
            continue;
        };
        let Ok(guard) = busy.clone().try_lock_owned() else {
            info!(%peer, "second connection refused");
            drop(stream);
            continue;
        };
        info!(%peer, "host connected");
        let shared = shared.clone();
        tokio::spawn(async move {
            serve(shared, stream, true).await;
            drop(guard);
        });
    }
}

/// Connects to the host at `addr`, again T5 after every connection ends, until shutdown.
pub(crate) async fn connect(shared: Arc<Shared>, addr: SocketAddr) {
    let mut shutdown = shared.shutdown.subscribe();
    let t5 = shared.config.timeouts.t5;
    loop {
        let attempt = tokio::select! {
            attempt = tokio::time::timeout(t5, TcpStream::connect(addr)) => attempt,
            _ = shutdown.wait_for(|s| *s) => return,
        };
        if let Ok(Ok(stream)) = attempt {
            info!(%addr, "connected to the host");
            serve(shared.clone(), stream, false).await;
        }
        tokio::select! {
            _ = tokio::time::sleep(t5) => {}
            _ = shutdown.wait_for(|s| *s) => return,
        }
    }
}

/// What to do after a frame.
enum Flow {
    Continue,
    Close(Kill),
}

/// One connection, from accept/connect to close.
async fn serve(shared: Arc<Shared>, stream: TcpStream, passive: bool) {
    let _ = stream.set_nodelay(true);
    let (mut reader, writer) = stream.into_split();
    let generation = shared.generation.fetch_add(1, Ordering::Relaxed) + 1;
    *shared.conn.lock().await = Some(Conn { writer, generation });
    let (kill, mut killed) = oneshot::channel();
    *shared.kill.lock().unwrap_or_else(|e| e.into_inner()) = Some((generation, kill));
    let mut shutdown = shared.shutdown.subscribe();
    let t = shared.config.timeouts;

    // Passive: T7 until Select.req. Active: Select.req now, T6 for its response.
    let mut select_system = None;
    let mut deadline = Some(Instant::now() + if passive { t.t7 } else { t.t6 });
    if !passive {
        let system = shared.next_system();
        select_system = Some(system);
        let request = Frame::control(Header::control(SType::SelectReq, system));
        if shared.write(&request, Some(generation)).await.is_err() {
            deadline = Some(Instant::now());
        }
    }

    let end = loop {
        let frame = tokio::select! {
            frame = read_frame(&mut reader, shared.config.max_message_length, t.t8) => frame,
            _ = sleep_until(deadline) => {
                info!("not selected in time; closing");
                break Kill::Drop;
            }
            how = &mut killed => break how.unwrap_or(Kill::Drop),
            _ = shutdown.wait_for(|s| *s) => break Kill::Separate,
        };
        let frame = match frame {
            Ok(Some(frame)) => frame,
            Ok(None) => {
                info!("host closed the connection");
                break Kill::Drop;
            }
            Err(e) => {
                warn!("closing: {e}");
                break Kill::Drop;
            }
        };
        debug!(header = %frame.header, len = frame.body.len(), "equipment <<");
        let flow = if frame.header.stype == SType::Data && frame.header.ptype == hsms::PTYPE_SECS2 {
            data(&shared, frame, generation).await
        } else {
            control(
                &shared,
                frame,
                generation,
                &mut select_system,
                &mut deadline,
            )
            .await
        };
        if let Flow::Close(how) = flow {
            break how;
        }
    };

    if end == Kill::Separate && *shared.selected.borrow() {
        let separate = Frame::control(Header::control(SType::SeparateReq, shared.next_system()));
        let _ = shared.write(&separate, Some(generation)).await;
    }
    {
        let mut conn = shared.conn.lock().await;
        if conn.as_ref().is_some_and(|c| c.generation == generation) {
            if let Some(mut c) = conn.take() {
                let _ = c.writer.shutdown().await;
            }
        }
    }
    shared.selected.send_replace(false);
    shared.model().state.communicating = false;
    shared.fail_pending();
    info!("connection closed");
}

async fn sleep_until(deadline: Option<Instant>) {
    match deadline {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

async fn control(
    shared: &Arc<Shared>,
    frame: Frame,
    generation: u64,
    select_system: &mut Option<u32>,
    deadline: &mut Option<Instant>,
) -> Flow {
    let h = frame.header;
    let answer = |header: Header| async move {
        let _ = shared
            .write(&Frame::control(header), Some(generation))
            .await;
    };
    if h.ptype != hsms::PTYPE_SECS2 {
        answer(Header::reject(&h, RejectReason::PTypeNotSupported)).await;
        return Flow::Continue;
    }
    match h.stype {
        SType::SelectReq => {
            if *shared.selected.borrow() {
                answer(Header::select_rsp(
                    SelectStatus::AlreadyActive,
                    h.system_bytes,
                ))
                .await;
            } else {
                let status = shared.config.select_status;
                answer(Header::select_rsp(status, h.system_bytes)).await;
                if status == SelectStatus::Ok {
                    selected(shared, generation, deadline);
                }
            }
        }
        SType::SelectRsp if *select_system == Some(h.system_bytes) => {
            *select_system = None;
            if SelectStatus::from_code(h.byte3) != SelectStatus::Ok {
                info!(
                    "the host refused select: {}",
                    SelectStatus::from_code(h.byte3)
                );
                return Flow::Close(Kill::Drop);
            }
            selected(shared, generation, deadline);
        }
        SType::LinktestReq => {
            if shared.config.answer_linktest {
                answer(Header::control(SType::LinktestRsp, h.system_bytes)).await;
            }
        }
        SType::SeparateReq => {
            info!("the host separated");
            return Flow::Close(Kill::Drop);
        }
        SType::RejectReq => {
            let pending = shared
                .pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&h.system_bytes);
            if let Some(p) = pending {
                let _ = p
                    .reply
                    .send(Err(Error::Rejected(RejectReason::from_code(h.byte3))));
            }
        }
        SType::SelectRsp | SType::LinktestRsp | SType::DeselectRsp => {
            answer(Header::reject(&h, RejectReason::TransactionNotOpen)).await;
        }
        _ => answer(Header::reject(&h, RejectReason::STypeNotSupported)).await,
    }
    Flow::Continue
}

fn selected(shared: &Arc<Shared>, generation: u64, deadline: &mut Option<Instant>) {
    *deadline = None;
    shared.selected.send_replace(true);
    info!("selected");
    if shared.config.initiate_communication {
        tokio::spawn(establish(shared.clone(), generation));
    }
}

/// E30: the equipment sends S1F13 until the host accepts it with COMMACK 0.
async fn establish(shared: Arc<Shared>, generation: u64) {
    loop {
        if shared.model().state.communicating {
            return;
        }
        let identity = shared.model().identity();
        let s1f13 = Message::new(1, 13, true, Some(identity)).expect("stream 1");
        let commack = match shared.transact(s1f13).await {
            Ok(Some(reply)) => reply.body().and_then(|b| b.get(0)).and_then(Item::to_u64),
            Err(Error::NotSelected | Error::Closed) => return,
            _ => None,
        };
        if commack == Some(0) {
            shared.model().state.communicating = true;
            return;
        }
        tokio::time::sleep(shared.config.establish_retry).await;
        if shared.generation.load(Ordering::Relaxed) != generation || !*shared.selected.borrow() {
            return;
        }
    }
}

async fn data(shared: &Arc<Shared>, frame: Frame, generation: u64) -> Flow {
    let h = frame.header;
    if !*shared.selected.borrow() {
        let reject = Frame::control(Header::reject(&h, RejectReason::EntityNotSelected));
        let _ = shared.write(&reject, Some(generation)).await;
        return Flow::Continue;
    }
    // A reply (or abort) to one of ours?
    if h.function() % 2 == 0 {
        let mut pending = shared.pending.lock().unwrap_or_else(|e| e.into_inner());
        let matches = pending.get(&h.system_bytes).is_some_and(|p| {
            p.stream == h.stream()
                && (h.function() == 0 || h.function() == p.function.wrapping_add(1))
        });
        if matches {
            if let Some(p) = pending.remove(&h.system_bytes) {
                let _ = p.reply.send(Ok(frame));
            }
        } else {
            warn!(header = %h, "a reply to nothing the equipment sent");
        }
        return Flow::Continue;
    }
    let message = match Message::decode_body(h.stream(), h.function(), h.w_bit(), &frame.body) {
        Ok(message) => message,
        Err(e) => {
            warn!(header = %h, "a primary with an undecodable body: {e}");
            return act(
                shared,
                &h,
                Response::Refuse(hsms::S9Error::IllegalData),
                generation,
            )
            .await;
        }
    };
    debug!("equipment received {message}");
    shared
        .history
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(message.clone());
    let _ = shared.received.send(message.clone());

    let key = (message.stream(), message.function());
    let scripted = shared
        .once
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_mut(&key)
        .and_then(VecDeque::pop_front);
    let response = match scripted {
        Some(response) => response,
        None => match shared.handlers.get(&key) {
            Some(handler) => handler(&message),
            None => Response::Default,
        },
    };
    let response = resolve(shared, &message, response);
    let flow = act(shared, &h, response, generation).await;
    // After S6F24 with RSDC 0: the spooled messages, in order.
    let spooled = std::mem::take(&mut shared.model().spool_to_send);
    if !spooled.is_empty() {
        let shared = shared.clone();
        tokio::spawn(async move {
            for message in spooled {
                if let Err(e) = shared.transact(message).await {
                    debug!(error = %e, "spooled message not delivered");
                    break;
                }
            }
        });
    }
    flow
}

/// Replaces [`Response::Default`], at any depth, by the model's answer, applying its
/// effect now.
fn resolve(shared: &Shared, message: &Message, response: Response) -> Response {
    match response {
        Response::Default => {
            let response = shared.model().respond(message);
            if (message.stream(), message.function()) == (2, 23) {
                shared.traces_changed.notify_one();
            }
            response
        }
        Response::Delay(delay, inner) => {
            Response::Delay(delay, Box::new(resolve(shared, message, *inner)))
        }
        other => other,
    }
}

async fn act(shared: &Arc<Shared>, primary: &Header, response: Response, generation: u64) -> Flow {
    let (mut delay, mut response) = (Duration::ZERO, response);
    while let Response::Delay(more, inner) = response {
        delay += more;
        response = *inner;
    }
    if delay.is_zero() {
        return act_now(shared, primary, response, generation).await;
    }
    let shared = shared.clone();
    let primary = *primary;
    tokio::spawn(async move {
        tokio::time::sleep(delay).await;
        if let Flow::Close(how) = act_now(&shared, &primary, response, generation).await {
            shared.kill_generation(generation, how);
        }
    });
    Flow::Continue
}

/// Carries out a response that is not a [`Response::Delay`].
async fn act_now(
    shared: &Arc<Shared>,
    primary: &Header,
    response: Response,
    generation: u64,
) -> Flow {
    let reply = |function: u8, body: Vec<u8>| Frame {
        header: Header {
            session_id: primary.session_id,
            ..Header::data(0, primary.stream(), function, false, primary.system_bytes)
        },
        body,
    };
    let frame = match response {
        Response::Default | Response::Ignore | Response::Delay(..) => return Flow::Continue,
        Response::Reply(_) | Response::Abort | Response::RawBody(_) if !primary.w_bit() => {
            return Flow::Continue;
        }
        Response::Reply(body) => {
            let body = match body.map(|b| b.to_bytes()).transpose() {
                Ok(body) => body.unwrap_or_default(),
                Err(e) => {
                    warn!("a scripted reply cannot be encoded: {e}");
                    return Flow::Continue;
                }
            };
            reply(primary.function().wrapping_add(1), body)
        }
        Response::RawBody(bytes) => reply(primary.function().wrapping_add(1), bytes),
        Response::Abort => reply(0, Vec::new()),
        Response::Refuse(error) => {
            let mhead = Item::binary(primary.to_bytes().to_vec());
            Frame {
                header: Header::data(
                    shared.config.device_id,
                    9,
                    error.function(),
                    false,
                    shared.next_system(),
                ),
                body: mhead.to_bytes().expect("10 bytes encode"),
            }
        }
        Response::Reject(reason) => Frame::control(Header::reject(primary, reason)),
        Response::Disconnect => return Flow::Close(Kill::Drop),
        Response::Separate => return Flow::Close(Kill::Separate),
    };
    let _ = shared.write(&frame, Some(generation)).await;
    Flow::Continue
}
