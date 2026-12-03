//! The connection: the HSMS-SS state machine (E37.1 §5), transactions, and the handle
//! applications hold.
//!
//! One driver task owns the lifecycle: connect (or accept), Select, then the SELECTED loop,
//! and around again. While selected, a reader task and a writer task own the two halves of
//! the socket; the driver hands frames between them and the waiting callers. Callers never
//! touch the socket: they register a transaction under its system bytes and wait on a
//! oneshot, which the driver completes when the reply arrives or the connection ends.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use secs2::{Item, Message};
use tokio::io::AsyncWriteExt;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tracing::{debug, trace, warn};

use crate::Error;
use crate::config::{Config, Mode};
use crate::error::S9Error;
use crate::event::{DisconnectReason, Event, Events, Incoming, State};
use crate::frame::{Frame, FrameError, read_frame};
use crate::header::{Header, PTYPE_SECS2, RejectReason, SType, SelectStatus};

/// A handle on one HSMS-SS connection. Cheap to clone; every clone drives the same
/// connection. The connection stops when [`close`](Hsms::close) is called or the last clone
/// is dropped.
///
/// ```no_run
/// use hsms::{Config, Event, Hsms};
/// use secs2::{Item, Message};
///
/// # async fn run() -> Result<(), hsms::Error> {
/// let (hsms, mut events) = Hsms::start(Config::active("192.168.0.10:5000".parse().unwrap(), 0)).await?;
/// hsms.wait_selected().await?;
///
/// // S1F1 W "are you there?"
/// let reply = hsms.send(Message::new(1, 1, true, None).unwrap()).await?;
/// println!("{}", reply.unwrap());
///
/// // Answer what the equipment sends.
/// while let Some(event) = events.recv().await {
///     if let Event::Primary(incoming) = event {
///         if incoming.message.w_bit() {
///             hsms.reply(&incoming, Some(Item::binary_byte(0))).await?;
///         }
///     }
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct Hsms {
    shared: Arc<Shared>,
}

struct Shared {
    inner: Arc<Inner>,
    shutdown: watch::Sender<bool>,
    tasks: Mutex<Vec<JoinHandle<()>>>,
    local_addr: Option<SocketAddr>,
}

impl Drop for Shared {
    fn drop(&mut self) {
        self.shutdown.send_replace(true);
    }
}

impl std::fmt::Debug for Hsms {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Hsms")
            .field("mode", &self.shared.inner.config.mode)
            .field("device_id", &self.shared.inner.config.device_id)
            .field("state", &self.state())
            .finish()
    }
}

impl Hsms {
    /// Validates `config` and starts the connection in the background: connecting (active)
    /// or listening (passive), selecting, and reconnecting after failures.
    ///
    /// Returns the handle and the [`Events`] stream, which must be read.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidConfig`], or [`Error::Bind`] when the passive address cannot be
    /// listened on. Connection failures are not errors here: they are retried and reported
    /// as [`Event::Disconnected`].
    pub async fn start(config: Config) -> Result<(Hsms, Events), Error> {
        config.validate()?;
        let (events_tx, events_rx) = mpsc::unbounded_channel();
        let (state_tx, _) = watch::channel(State::NotConnected);
        let (shutdown_tx, shutdown_rx) = watch::channel(false);

        let mut tasks = Vec::new();
        let mut local_addr = None;
        let mut acceptor = None;
        if let Mode::Passive { local } = config.mode {
            let listener = TcpListener::bind(local).await.map_err(Error::Bind)?;
            local_addr = listener.local_addr().ok();
            let (tx, rx) = mpsc::channel(1);
            let busy = Arc::new(AtomicBool::new(false));
            tasks.push(tokio::spawn(accept_loop(
                listener,
                tx,
                busy.clone(),
                shutdown_rx.clone(),
            )));
            acceptor = Some(Acceptor { rx, busy });
        }

        let inner = Arc::new(Inner {
            config,
            link: Mutex::new(Link::default()),
            next_system_bytes: AtomicU32::new(1),
            state: state_tx,
            events: Mutex::new(Some(events_tx)),
            reply_mask: Mutex::new([0; Header::LEN]),
        });
        tasks.push(tokio::spawn(drive(inner.clone(), acceptor, shutdown_rx)));

        let hsms = Hsms {
            shared: Arc::new(Shared {
                inner,
                shutdown: shutdown_tx,
                tasks: Mutex::new(tasks),
                local_addr,
            }),
        };
        Ok((hsms, Events { rx: events_rx }))
    }

    fn inner(&self) -> &Arc<Inner> {
        &self.shared.inner
    }

    /// The configuration the connection runs with.
    pub fn config(&self) -> &Config {
        &self.inner().config
    }

    /// The current state.
    pub fn state(&self) -> State {
        *self.inner().state.borrow()
    }

    /// A receiver that sees every state change.
    pub fn state_changes(&self) -> watch::Receiver<State> {
        self.inner().state.subscribe()
    }

    /// The address a passive connection listens on (useful with port 0), `None` in active
    /// mode.
    pub fn local_addr(&self) -> Option<SocketAddr> {
        self.shared.local_addr
    }

    /// Waits until the connection is SELECTED.
    ///
    /// # Errors
    ///
    /// [`Error::Closed`] if the handle is closed first.
    pub async fn wait_selected(&self) -> Result<(), Error> {
        let mut states = self.state_changes();
        let state = *states
            .wait_for(|s| matches!(s, State::Selected | State::Closed))
            .await
            .map_err(|_| Error::Closed)?;
        match state {
            State::Selected => Ok(()),
            _ => Err(Error::Closed),
        }
    }

    /// Sends a data message to the configured device id.
    ///
    /// With the W-bit set, waits up to T3 for the reply and returns it; the reply may be an
    /// abort (`SxF0`). Without it, returns `None` once the message is queued.
    ///
    /// Dropping the returned future abandons the transaction cleanly; a late reply is then
    /// reported as [`Event::UnexpectedReply`].
    ///
    /// # Errors
    ///
    /// [`Error::NotSelected`], [`Error::ReplyTimeout`] (T3), [`Error::ConnectionLost`],
    /// [`Error::Rejected`], [`Error::Encode`], [`Error::Decode`] (reply body),
    /// [`Error::Closed`].
    pub async fn send(&self, message: Message) -> Result<Option<Message>, Error> {
        let reply = self.send_observed(message, |_| {}).await?;
        Ok(reply.map(|(_, message)| message))
    }

    /// As [`send`](Hsms::send), for tools that show frames: calls `sent` with the header
    /// the moment the message is queued, and returns the reply with the header it came with.
    ///
    /// # Errors
    ///
    /// As [`send`](Hsms::send).
    pub async fn send_observed(
        &self,
        message: Message,
        sent: impl FnOnce(&Header),
    ) -> Result<Option<(Header, Message)>, Error> {
        let inner = self.inner();
        let body = message.encode_body()?;
        let system_bytes = inner.system_bytes();
        let (stream, function, w_bit) = (message.stream(), message.function(), message.w_bit());
        let frame = Frame {
            header: Header::data(
                inner.config.device_id,
                stream,
                function,
                w_bit,
                system_bytes,
            ),
            body,
        };
        if !w_bit {
            sent(&frame.header);
            inner.write(frame)?;
            return Ok(None);
        }

        let rx = inner.register(system_bytes, Waiting::Data { stream, function })?;
        let _registration = Registration {
            inner,
            system_bytes,
        };
        sent(&frame.header);
        inner.write(frame)?;
        let frame = match tokio::time::timeout(inner.config.timeouts.t3, rx).await {
            Err(_) => return Err(Error::ReplyTimeout { stream, function }),
            Ok(Err(_)) => return Err(inner.lost()),
            Ok(Ok(result)) => result?,
        };
        let h = frame.header;
        Message::decode_body_with(
            h.stream(),
            h.function(),
            h.w_bit(),
            &frame.body,
            inner.config.decode_limits,
        )
        .map(|message| Some((h, message)))
        .map_err(|e| match e {
            secs2::Error::Decode(d) => Error::Decode(d),
            other => unreachable!("a 7-bit stream is always valid: {other}"),
        })
    }

    /// Replies to a primary received in [`Event::Primary`]: `SxF(y+1)`, echoing its session
    /// id and system bytes.
    ///
    /// # Errors
    ///
    /// [`Error::NoReplyExpected`] when the primary's W-bit is clear, [`Error::NotSelected`],
    /// [`Error::Encode`], [`Error::Closed`].
    pub async fn reply(&self, to: &Incoming, body: Option<Item>) -> Result<(), Error> {
        let primary = &to.message;
        if !primary.w_bit() {
            return Err(Error::NoReplyExpected);
        }
        let function = primary.reply_function().ok_or(Error::NoReplyExpected)?;
        let body = match body {
            Some(item) => item.to_bytes()?,
            None => Vec::new(),
        };
        self.inner().write(Frame {
            header: self.reply_header(to, function),
            body,
        })
    }

    /// The header [`reply`](Hsms::reply) (`function` = y + 1) or [`abort`](Hsms::abort)
    /// (`function` = 0) sends to `to`: its session id and system bytes echoed, the reply mask
    /// applied.
    pub fn reply_header(&self, to: &Incoming, function: u8) -> Header {
        self.inner().masked(Header {
            session_id: to.header.session_id,
            ..Header::data(
                0,
                to.message.stream(),
                function,
                false,
                to.header.system_bytes,
            )
        })
    }

    /// Answers a primary with an abort, `SxF0`: the usual answer to a message the host cannot
    /// handle.
    ///
    /// # Errors
    ///
    /// [`Error::NoReplyExpected`] when the primary's W-bit is clear, [`Error::NotSelected`],
    /// [`Error::Closed`].
    pub async fn abort(&self, to: &Incoming) -> Result<(), Error> {
        if !to.message.w_bit() || !to.message.is_primary() {
            return Err(Error::NoReplyExpected);
        }
        self.inner().write(Frame::control(self.reply_header(to, 0)))
    }

    /// Writes `bytes` to the connection as they are: length field, header and body are the
    /// caller's. For fault injection; nothing is registered, so a reply to it arrives as
    /// [`Event::UnexpectedReply`], and bytes that are not a valid frame make the peer close
    /// the connection.
    ///
    /// # Errors
    ///
    /// [`Error::NotSelected`], [`Error::Closed`].
    pub fn send_raw(&self, bytes: Vec<u8>) -> Result<(), Error> {
        trace!(len = bytes.len(), "HSMS send raw");
        self.inner().write_bytes(bytes)
    }

    /// Sets the mask XORed into the 10-byte header of every reply and abort sent from now on:
    /// a fault injection that sends the peer replies with, say, other system bytes
    /// (`[0, 0, 0, 0, 0, 0, 0, 0, 0, 1]`) or another session id. All zeros (the default)
    /// sends them as they are.
    pub fn set_reply_mask(&self, mask: [u8; Header::LEN]) {
        *lock(&self.inner().reply_mask) = mask;
    }

    /// Runs a Linktest and returns the round-trip time. With no response within T6 the
    /// connection is closed, as E37.1 requires.
    ///
    /// # Errors
    ///
    /// [`Error::LinktestTimeout`], [`Error::NotSelected`], [`Error::ConnectionLost`],
    /// [`Error::Rejected`], [`Error::Closed`].
    pub async fn linktest(&self) -> Result<Duration, Error> {
        linktest(self.inner()).await
    }

    /// Ends the connection for good: sends Separate.req when selected, closes the socket and
    /// stops reconnecting. Waits for the background tasks to finish. Idempotent.
    pub async fn close(&self) {
        self.shared.shutdown.send_replace(true);
        let tasks = std::mem::take(&mut *lock(&self.shared.tasks));
        for task in tasks {
            let _ = task.await;
        }
    }
}

// ---------------------------------------------------------------------------------------
// Shared state between the handle, the driver and the waiting callers.

/// What an open transaction waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Waiting {
    /// The reply to a data primary `S{stream}F{function}`.
    Data { stream: u8, function: u8 },
    /// A Linktest.rsp.
    Linktest,
}

struct Pending {
    waiting: Waiting,
    /// Registration order, for [`Quirks::match_replies_by_order`](crate::Quirks).
    order: u64,
    tx: oneshot::Sender<Result<Frame, Error>>,
}

/// The live connection, if any, and its open transactions. One lock, so that registering a
/// transaction and the connection ending cannot interleave.
#[derive(Default)]
struct Link {
    /// Frames as they go on the wire.
    writer: Option<mpsc::UnboundedSender<Vec<u8>>>,
    kill: Option<mpsc::UnboundedSender<DisconnectReason>>,
    pending: HashMap<u32, Pending>,
    order: u64,
}

struct Inner {
    config: Config,
    link: Mutex<Link>,
    next_system_bytes: AtomicU32,
    state: watch::Sender<State>,
    /// Taken when the driver stops, so `Events::recv` ends even while handles live on.
    events: Mutex<Option<mpsc::UnboundedSender<Event>>>,
    /// XORed into the header of every reply and abort sent; see [`Hsms::set_reply_mask`].
    reply_mask: Mutex<[u8; Header::LEN]>,
}

/// Locks, recovering from a poisoned lock: the data stays consistent because no code
/// panics while holding it.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Inner {
    fn system_bytes(&self) -> u32 {
        self.next_system_bytes.fetch_add(1, Ordering::Relaxed)
    }

    fn set_state(&self, state: State) {
        debug!(?state, "HSMS state");
        self.state.send_replace(state);
    }

    fn emit(&self, event: Event) {
        if let Some(events) = &*lock(&self.events) {
            let _ = events.send(event);
        }
    }

    /// The error for "no connection": closed for good, or just not selected.
    fn not_selected(&self) -> Error {
        if *self.state.borrow() == State::Closed {
            Error::Closed
        } else {
            Error::NotSelected
        }
    }

    /// The error for a transaction whose connection ended.
    fn lost(&self) -> Error {
        if *self.state.borrow() == State::Closed {
            Error::Closed
        } else {
            Error::ConnectionLost
        }
    }

    /// Queues a frame on the live connection.
    fn write(&self, frame: Frame) -> Result<(), Error> {
        trace!(header = %frame.header, len = frame.body.len(), "HSMS send");
        self.write_bytes(frame.to_bytes())
    }

    /// Queues bytes on the live connection.
    fn write_bytes(&self, bytes: Vec<u8>) -> Result<(), Error> {
        let link = lock(&self.link);
        let writer = link.writer.as_ref().ok_or_else(|| self.not_selected())?;
        writer.send(bytes).map_err(|_| self.lost())
    }

    /// `header` with the reply mask applied.
    fn masked(&self, header: Header) -> Header {
        let mask = *lock(&self.reply_mask);
        if mask == [0; Header::LEN] {
            return header;
        }
        let mut bytes = header.to_bytes();
        for (b, m) in bytes.iter_mut().zip(mask) {
            *b ^= m;
        }
        Header::from_bytes(bytes)
    }

    /// Opens a transaction under `system_bytes`.
    fn register(
        &self,
        system_bytes: u32,
        waiting: Waiting,
    ) -> Result<oneshot::Receiver<Result<Frame, Error>>, Error> {
        let mut link = lock(&self.link);
        if link.writer.is_none() {
            return Err(self.not_selected());
        }
        let (tx, rx) = oneshot::channel();
        link.order += 1;
        let order = link.order;
        link.pending
            .insert(system_bytes, Pending { waiting, order, tx });
        Ok(rx)
    }

    fn unregister(&self, system_bytes: u32) {
        lock(&self.link).pending.remove(&system_bytes);
    }

    /// Takes the open data transaction a data message answers, if any.
    fn take_data_waiter(&self, header: &Header) -> Option<Pending> {
        let (stream, function) = (header.stream(), header.function());
        // A reply has an even function (0 is an abort). The peer numbers its own primaries
        // with its own system bytes, which may collide with ours: never match a primary.
        if function % 2 == 1 {
            return None;
        }
        let answers = |w: &Waiting| match *w {
            Waiting::Data {
                stream: s,
                function: f,
            } => s == stream && (function == 0 || f.checked_add(1) == Some(function)),
            Waiting::Linktest => false,
        };
        let mut link = lock(&self.link);
        if link
            .pending
            .get(&header.system_bytes)
            .is_some_and(|p| answers(&p.waiting))
        {
            return link.pending.remove(&header.system_bytes);
        }
        if self.config.quirks.match_replies_by_order {
            let oldest = link
                .pending
                .iter()
                .filter(|(_, p)| answers(&p.waiting))
                .min_by_key(|(_, p)| p.order)
                .map(|(sb, _)| *sb)?;
            return link.pending.remove(&oldest);
        }
        None
    }

    /// Completes an open Linktest with its response; false when none is open.
    fn complete_linktest(&self, frame: Frame) -> bool {
        let mut link = lock(&self.link);
        let sb = frame.header.system_bytes;
        let open = frame.header.stype == SType::LinktestRsp
            && link
                .pending
                .get(&sb)
                .is_some_and(|p| p.waiting == Waiting::Linktest);
        if open {
            if let Some(p) = link.pending.remove(&sb) {
                let _ = p.tx.send(Ok(frame));
            }
        }
        open
    }

    /// Fails the open transaction `system_bytes` with `error`; false when none is open.
    fn fail(&self, system_bytes: u32, error: Error) -> bool {
        match lock(&self.link).pending.remove(&system_bytes) {
            Some(p) => {
                let _ = p.tx.send(Err(error));
                true
            }
            None => false,
        }
    }

    /// Asks the driver to end the connection.
    fn kill(&self, reason: DisconnectReason) {
        if let Some(kill) = &lock(&self.link).kill {
            let _ = kill.send(reason);
        }
    }

    /// Sends a Reject.req for the message with header `rejected`.
    fn reject(&self, rejected: &Header, reason: RejectReason) {
        warn!(%rejected, %reason, "rejecting HSMS message");
        let _ = self.write(Frame::control(Header::reject(rejected, reason)));
    }
}

/// Removes its transaction when the waiting caller goes away, whether it finished or was
/// cancelled.
struct Registration<'a> {
    inner: &'a Inner,
    system_bytes: u32,
}

impl Drop for Registration<'_> {
    fn drop(&mut self) {
        self.inner.unregister(self.system_bytes);
    }
}

async fn linktest(inner: &Inner) -> Result<Duration, Error> {
    let system_bytes = inner.system_bytes();
    let rx = inner.register(system_bytes, Waiting::Linktest)?;
    let _registration = Registration {
        inner,
        system_bytes,
    };
    let started = Instant::now();
    inner.write(Frame::control(Header::control(
        SType::LinktestReq,
        system_bytes,
    )))?;
    match tokio::time::timeout(inner.config.timeouts.t6, rx).await {
        Err(_) => {
            inner.kill(DisconnectReason::LinktestTimeout);
            Err(Error::LinktestTimeout)
        }
        Ok(Err(_)) => Err(inner.lost()),
        Ok(Ok(result)) => result.map(|_| started.elapsed()),
    }
}

// ---------------------------------------------------------------------------------------
// The driver: one connection after another.

struct Acceptor {
    rx: mpsc::Receiver<(TcpStream, SocketAddr)>,
    busy: Arc<AtomicBool>,
}

/// Passive mode: accepts connections and hands them to the driver, closing any that
/// arrive while one is in use (E37.1 R1-2).
async fn accept_loop(
    listener: TcpListener,
    tx: mpsc::Sender<(TcpStream, SocketAddr)>,
    busy: Arc<AtomicBool>,
    mut shutdown: watch::Receiver<bool>,
) {
    loop {
        tokio::select! {
            _ = stopped(&mut shutdown) => return,
            accepted = listener.accept() => match accepted {
                Ok((stream, peer)) => {
                    if busy.load(Ordering::Acquire) {
                        debug!(%peer, "closing a second connection: one is already in use");
                        drop(stream);
                    } else if tx.try_send((stream, peer)).is_err() {
                        debug!(%peer, "closing a connection: another is being taken");
                    }
                }
                Err(e) => {
                    warn!(error = %e, "accept failed");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            },
        }
    }
}

/// Completes once shutdown is requested (or every handle is gone).
async fn stopped(shutdown: &mut watch::Receiver<bool>) {
    // The guard `wait_for` returns is not `Send`; drop it before anything else awaits.
    let _ = shutdown.wait_for(|stop| *stop).await;
}

/// Waits `duration`, or returns false at once when shutdown is requested.
async fn pause(duration: Duration, shutdown: &mut watch::Receiver<bool>) -> bool {
    tokio::select! {
        _ = stopped(shutdown) => false,
        _ = tokio::time::sleep(duration) => true,
    }
}

async fn drive(
    inner: Arc<Inner>,
    mut acceptor: Option<Acceptor>,
    mut shutdown: watch::Receiver<bool>,
) {
    let config = inner.config.clone();
    let t = config.timeouts;
    loop {
        if *shutdown.borrow() {
            break;
        }

        // TCP/IP NOT CONNECTED -> connect or accept.
        let (stream, peer) = match (&config.mode, acceptor.as_mut()) {
            (Mode::Active { remote }, _) => {
                let attempt = tokio::select! {
                    _ = stopped(&mut shutdown) => break,
                    attempt = tokio::time::timeout(t.t5, TcpStream::connect(remote)) => attempt,
                };
                match attempt {
                    Ok(Ok(stream)) => (stream, *remote),
                    failed => {
                        let reason = match failed {
                            Ok(Err(e)) => e.to_string(),
                            _ => format!("no connection within T5 ({:?})", t.t5),
                        };
                        debug!(%remote, %reason, "connect failed");
                        inner.emit(Event::Disconnected {
                            reason: DisconnectReason::ConnectFailed(reason),
                        });
                        if !pause(t.t5, &mut shutdown).await {
                            break;
                        }
                        continue;
                    }
                }
            }
            (Mode::Passive { .. }, Some(acceptor)) => {
                let accepted = tokio::select! {
                    _ = stopped(&mut shutdown) => break,
                    accepted = acceptor.rx.recv() => accepted,
                };
                match accepted {
                    Some(accepted) => {
                        acceptor.busy.store(true, Ordering::Release);
                        accepted
                    }
                    None => break,
                }
            }
            (Mode::Passive { .. }, None) => unreachable!("passive mode always has an acceptor"),
        };

        let _ = stream.set_nodelay(true);
        let (mut rd, mut wr) = stream.into_split();
        inner.set_state(State::NotSelected);
        inner.emit(Event::Connected { peer });

        // NOT SELECTED -> Select procedure.
        let selected = tokio::select! {
            _ = stopped(&mut shutdown) => Err("closed locally".to_string()),
            result = select_procedure(&inner, &mut rd, &mut wr) => result,
        };
        let reason = match selected {
            Err(reason) => {
                debug!(%peer, %reason, "select failed");
                // Close now: T5 starts after the connection is closed (E37.1 Table 2 row 4).
                drop(rd);
                drop(wr);
                DisconnectReason::SelectFailed(reason)
            }
            Ok(()) => run_selected(&inner, rd, wr, &mut shutdown).await,
        };

        let stopping = *shutdown.borrow();
        inner.set_state(if stopping {
            State::Closed
        } else {
            State::NotConnected
        });
        inner.emit(Event::Disconnected {
            reason: if stopping {
                DisconnectReason::Shutdown
            } else {
                reason
            },
        });
        if let Some(acceptor) = &acceptor {
            acceptor.busy.store(false, Ordering::Release);
        }
        if stopping {
            break;
        }
        if matches!(config.mode, Mode::Active { .. }) && !pause(t.t5, &mut shutdown).await {
            break;
        }
    }
    inner.set_state(State::Closed);
    // End the event stream: a reader holding an `Hsms` clone would otherwise wait forever.
    lock(&inner.events).take();
}

async fn write_frame(wr: &mut OwnedWriteHalf, frame: &Frame) -> std::io::Result<()> {
    trace!(header = %frame.header, len = frame.body.len(), "HSMS send");
    wr.write_all(&frame.to_bytes()).await
}

/// The Select procedure, E37.1 Tables 1 and 2 rows 3–4. Any failure closes the connection.
async fn select_procedure(
    inner: &Inner,
    rd: &mut OwnedReadHalf,
    wr: &mut OwnedWriteHalf,
) -> Result<(), String> {
    let config = &inner.config;
    let t = config.timeouts;
    let (expected, limit, timer) = match config.mode {
        Mode::Active { .. } => (SType::SelectRsp, t.t6, "T6"),
        Mode::Passive { .. } => (SType::SelectReq, t.t7, "T7"),
    };

    let mut select_bytes = 0;
    if expected == SType::SelectRsp {
        select_bytes = inner.system_bytes();
        let request = Frame::control(Header::control(SType::SelectReq, select_bytes));
        write_frame(wr, &request).await.map_err(|e| e.to_string())?;
    }

    let frame = tokio::time::timeout(limit, read_frame(rd, config.max_message_length, t.t8))
        .await
        .map_err(|_| format!("{timer} timeout waiting for {expected}"))?
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("peer closed the connection before {expected}"))?;
    let h = frame.header;
    trace!(header = %h, "HSMS receive");
    if h.stype != expected || h.ptype != PTYPE_SECS2 {
        return Err(format!("received {h} while waiting for {expected}"));
    }

    if expected == SType::SelectRsp {
        if h.system_bytes != select_bytes {
            return Err(format!(
                "Select.rsp system bytes {:#010x} do not match Select.req {select_bytes:#010x}",
                h.system_bytes
            ));
        }
        let status = SelectStatus::from_code(h.byte3);
        if status != SelectStatus::Ok {
            return Err(format!("Select.rsp status {status}"));
        }
    } else {
        let response = Frame::control(Header::select_rsp(SelectStatus::Ok, h.system_bytes));
        write_frame(wr, &response)
            .await
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// How the reader task ended.
enum ReadEnd {
    Closed,
    Failed(FrameError),
}

async fn read_loop(
    mut rd: OwnedReadHalf,
    max_length: u32,
    t8: Duration,
    tx: mpsc::Sender<Result<Frame, ReadEnd>>,
) {
    loop {
        let item = match read_frame(&mut rd, max_length, t8).await {
            Ok(Some(frame)) => Ok(frame),
            Ok(None) => Err(ReadEnd::Closed),
            Err(e) => Err(ReadEnd::Failed(e)),
        };
        let last = item.is_err();
        if tx.send(item).await.is_err() || last {
            return;
        }
    }
}

async fn write_loop(
    mut wr: OwnedWriteHalf,
    mut rx: mpsc::UnboundedReceiver<Vec<u8>>,
    kill: mpsc::UnboundedSender<DisconnectReason>,
) {
    while let Some(bytes) = rx.recv().await {
        if let Err(e) = wr.write_all(&bytes).await {
            let _ = kill.send(DisconnectReason::Io(e.to_string()));
            return;
        }
    }
    let _ = wr.shutdown().await;
}

/// The SELECTED state: dispatch frames until the connection ends, then tear it down.
async fn run_selected(
    inner: &Arc<Inner>,
    rd: OwnedReadHalf,
    wr: OwnedWriteHalf,
    shutdown: &mut watch::Receiver<bool>,
) -> DisconnectReason {
    let config = &inner.config;
    let t = config.timeouts;
    let (frames_tx, mut frames) = mpsc::channel(64);
    let reader = tokio::spawn(read_loop(rd, config.max_message_length, t.t8, frames_tx));
    let (writer_tx, writer_rx) = mpsc::unbounded_channel();
    let (kill_tx, mut kill) = mpsc::unbounded_channel();
    let writer = tokio::spawn(write_loop(wr, writer_rx, kill_tx.clone()));
    {
        let mut link = lock(&inner.link);
        link.writer = Some(writer_tx);
        link.kill = Some(kill_tx);
    }
    inner.set_state(State::Selected);
    inner.emit(Event::Selected);

    let mut linktest_timer = t.linktest.map(|period| {
        let mut timer = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        timer
    });

    let reason = loop {
        tokio::select! {
            _ = stopped(shutdown) => {
                let _ = inner.write(Frame::control(Header::control(
                    SType::SeparateReq,
                    inner.system_bytes(),
                )));
                break DisconnectReason::Shutdown;
            }
            Some(reason) = kill.recv() => break reason,
            item = frames.recv() => match item {
                Some(Ok(frame)) => {
                    if let Some(reason) = handle_frame(inner, frame) {
                        break reason;
                    }
                }
                Some(Err(ReadEnd::Failed(FrameError::Io(e)))) => {
                    break DisconnectReason::Io(e.to_string());
                }
                Some(Err(ReadEnd::Failed(e))) => break DisconnectReason::Protocol(e.to_string()),
                Some(Err(ReadEnd::Closed)) | None => break DisconnectReason::PeerClosed,
            },
            _ = async { linktest_timer.as_mut().unwrap().tick().await }, if linktest_timer.is_some() => {
                let inner = inner.clone();
                tokio::spawn(async move {
                    if let Err(e) = linktest(&inner).await {
                        debug!(error = %e, "periodic linktest failed");
                    }
                });
            }
        }
    };

    // Tear down: no new transactions, fail the open ones, let the writer flush (a
    // Separate.req may be queued), then close.
    let writer_tx = {
        let mut link = lock(&inner.link);
        link.kill = None;
        link.pending.clear();
        link.writer.take()
    };
    drop(writer_tx);
    reader.abort();
    if tokio::time::timeout(t.t6, writer).await.is_err() {
        debug!("writer did not finish flushing within T6");
    }
    reason
}

/// Handles one frame received while SELECTED. Returns a reason when the connection must
/// end.
fn handle_frame(inner: &Inner, frame: Frame) -> Option<DisconnectReason> {
    let h = frame.header;
    trace!(header = %h, len = frame.body.len(), "HSMS receive");
    if h.ptype != PTYPE_SECS2 {
        inner.reject(&h, RejectReason::PTypeNotSupported);
        return None;
    }
    match h.stype {
        SType::Data => handle_data(inner, frame),
        SType::LinktestReq => {
            let _ = inner.write(Frame::control(Header::control(
                SType::LinktestRsp,
                h.system_bytes,
            )));
        }
        SType::SelectReq => {
            // Already selected: answer, but keep the session (E37 SelectStatus 1).
            let _ = inner.write(Frame::control(Header::select_rsp(
                SelectStatus::AlreadyActive,
                h.system_bytes,
            )));
        }
        SType::SelectRsp | SType::DeselectRsp | SType::LinktestRsp => {
            if !inner.complete_linktest(frame) {
                inner.reject(&h, RejectReason::TransactionNotOpen);
            }
        }
        SType::RejectReq => {
            let reason = RejectReason::from_code(h.byte3);
            if !inner.fail(h.system_bytes, Error::Rejected(reason)) {
                inner.emit(Event::RejectReceived { header: h });
            }
        }
        SType::SeparateReq => return Some(DisconnectReason::Separated),
        // HSMS-SS does not use Deselect (E37.1 §7.3) and permits no other SType.
        SType::DeselectReq | SType::Other(_) => {
            inner.reject(&h, RejectReason::STypeNotSupported);
        }
    }
    None
}

/// S9F1/3/5/7/11 carry the 10-byte header (MHEAD) of the message the equipment refuses,
/// instead of a reply. When it names one of our open transactions, fail that transaction
/// now rather than at T3.
fn refuse_named_transaction(inner: &Inner, message: &Message) {
    if message.stream() != 9 {
        return;
    }
    let Some(s9) = S9Error::from_function(message.function()) else {
        return;
    };
    let Some(mhead) = message
        .body()
        .and_then(Item::as_bytes)
        .and_then(|b| <[u8; Header::LEN]>::try_from(b).ok())
    else {
        return;
    };
    let mhead = Header::from_bytes(mhead);
    let mut link = lock(&inner.link);
    let names_it = link.pending.get(&mhead.system_bytes).is_some_and(|p| {
        p.waiting
            == Waiting::Data {
                stream: mhead.stream(),
                function: mhead.function(),
            }
    });
    if names_it {
        if let Some(p) = link.pending.remove(&mhead.system_bytes) {
            debug!(%mhead, %s9, "equipment refused a transaction");
            let _ = p.tx.send(Err(Error::Refused(s9)));
        }
    }
}

fn handle_data(inner: &Inner, frame: Frame) {
    let h = frame.header;
    if let Some(pending) = inner.take_data_waiter(&h) {
        let _ = pending.tx.send(Ok(frame));
        return;
    }
    match Message::decode_body_with(
        h.stream(),
        h.function(),
        h.w_bit(),
        &frame.body,
        inner.config.decode_limits,
    ) {
        Ok(message) => {
            refuse_named_transaction(inner, &message);
            let incoming = Incoming { message, header: h };
            inner.emit(if incoming.message.is_primary() {
                Event::Primary(incoming)
            } else {
                Event::UnexpectedReply(incoming)
            });
        }
        Err(secs2::Error::Decode(error)) => {
            warn!(header = %h, %error, "undecodable message body");
            inner.emit(Event::BadBody { header: h, error });
        }
        Err(other) => unreachable!("a 7-bit stream is always valid: {other}"),
    }
}
