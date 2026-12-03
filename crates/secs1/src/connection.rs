//! The handle applications hold, the transactions waiting on it, and the lifecycle of the
//! line: open (connect, accept, or open the port), run the protocol, and around again.
//!
//! One driver task owns the line. SECS-I is half duplex: the block transfer protocol
//! decides, one block at a time, who talks, so a single task reads and writes. Callers never
//! touch the line: they queue blocks and wait on oneshots, which the driver completes when
//! the blocks are sent, when a reply arrives, or when the line closes.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use secs2::{Item, Message};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tracing::{debug, warn};

use crate::Error;
use crate::block::{Block, MAX_MESSAGE_LENGTH};
use crate::config::{Config, Link};
use crate::error::S9Error;
use crate::event::{DisconnectReason, Event, Events, Incoming, State};
use crate::header::Header;
use crate::line;

/// A byte stream the line runs on: a socket, a serial port, or anything else.
pub(crate) trait Io: AsyncRead + AsyncWrite + Send {}
impl<T: AsyncRead + AsyncWrite + Send> Io for T {}
pub(crate) type BoxIo = Pin<Box<dyn Io>>;

/// A handle on one SECS-I line. Cheap to clone; every clone drives the same line. The line
/// stops when [`close`](Secs1::close) is called or the last clone is dropped.
///
/// ```no_run
/// use secs1::{Config, Event, Link, Secs1};
/// use secs2::{Item, Message};
///
/// # async fn run() -> Result<(), secs1::Error> {
/// let link = Link::TcpClient { remote: "192.168.0.20:4001".parse().unwrap() };
/// let (secs1, mut events) = Secs1::start(Config::host(link, 0)).await?;
/// secs1.wait_connected().await?;
///
/// // S1F1 W "are you there?"
/// let reply = secs1.send(Message::new(1, 1, true, None).unwrap()).await?;
/// println!("{}", reply.unwrap());
///
/// // Answer what the equipment sends.
/// while let Some(event) = events.recv().await {
///     if let Event::Primary(incoming) = event {
///         if incoming.message.w_bit() {
///             secs1.reply(&incoming, Some(Item::binary_byte(0))).await?;
///         }
///     }
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct Secs1 {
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

impl std::fmt::Debug for Secs1 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Secs1")
            .field("link", &self.shared.inner.config.link)
            .field("role", &self.shared.inner.config.role)
            .field("device_id", &self.shared.inner.config.device_id)
            .field("state", &self.state())
            .finish()
    }
}

/// Where the driver gets its byte streams.
enum Source {
    /// From `config.link`, again after every failure; with the acceptor of a TCP server.
    Link(Option<Acceptor>),
    /// One stream given by the application; the handle closes when it ends.
    Attached(Option<BoxIo>),
}

impl Secs1 {
    /// Validates `config` and starts the line in the background: connecting, listening or
    /// opening the port, and doing it again after failures.
    ///
    /// Returns the handle and the [`Events`] stream, which must be read.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidConfig`], or [`Error::Bind`] when the TCP server address cannot be
    /// listened on. Failures to open the line are not errors here: they are retried and
    /// reported as [`Event::Disconnected`].
    pub async fn start(config: Config) -> Result<(Secs1, Events), Error> {
        config.validate()?;
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let mut tasks = Vec::new();
        let mut local_addr = None;
        let mut acceptor = None;
        if let Link::TcpServer { local } = config.link {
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
        Ok(Secs1::spawn(
            config,
            Source::Link(acceptor),
            tasks,
            local_addr,
            (shutdown_tx, shutdown_rx),
        ))
    }

    /// Runs the line on a byte stream the application opened: a serial port from any serial
    /// library, a socket, a test pipe. `config.link` is not used. There is no reopening:
    /// when the stream ends, the handle closes.
    ///
    /// ```
    /// use secs1::{Config, Link, Secs1};
    ///
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), secs1::Error> {
    /// let (host_end, equipment_end) = tokio::io::duplex(1024);
    /// let unused = Link::TcpClient { remote: "127.0.0.1:1".parse().unwrap() };
    /// let (host, _events) = Secs1::attach(host_end, Config::host(unused.clone(), 0))?;
    /// let (tool, _tool_events) = Secs1::attach(equipment_end, Config::equipment(unused, 0))?;
    /// host.wait_connected().await?;
    /// # host.close().await;
    /// # tool.close().await;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::InvalidConfig`].
    pub fn attach(
        stream: impl AsyncRead + AsyncWrite + Send + 'static,
        config: Config,
    ) -> Result<(Secs1, Events), Error> {
        config.validate()?;
        Ok(Secs1::spawn(
            config,
            Source::Attached(Some(Box::pin(stream))),
            Vec::new(),
            None,
            watch::channel(false),
        ))
    }

    fn spawn(
        config: Config,
        source: Source,
        mut tasks: Vec<JoinHandle<()>>,
        local_addr: Option<SocketAddr>,
        (shutdown_tx, shutdown_rx): (watch::Sender<bool>, watch::Receiver<bool>),
    ) -> (Secs1, Events) {
        let (events_tx, events_rx) = mpsc::unbounded_channel();
        let (state_tx, _) = watch::channel(State::NotConnected);
        let inner = Arc::new(Inner {
            config,
            line: Mutex::new(LineState::default()),
            next_transaction: AtomicU32::new(0),
            state: state_tx,
            events: Mutex::new(Some(events_tx)),
            reply_mask: Mutex::new([0; Header::LEN]),
        });
        tasks.push(tokio::spawn(drive(inner.clone(), source, shutdown_rx)));
        let secs1 = Secs1 {
            shared: Arc::new(Shared {
                inner,
                shutdown: shutdown_tx,
                tasks: Mutex::new(tasks),
                local_addr,
            }),
        };
        (secs1, Events { rx: events_rx })
    }

    fn inner(&self) -> &Arc<Inner> {
        &self.shared.inner
    }

    /// The configuration the line runs with.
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

    /// The address a TCP server listens on (useful with port 0), `None` otherwise.
    pub fn local_addr(&self) -> Option<SocketAddr> {
        self.shared.local_addr
    }

    /// Waits until the line is open.
    ///
    /// # Errors
    ///
    /// [`Error::Closed`] if the handle is closed first.
    pub async fn wait_connected(&self) -> Result<(), Error> {
        let mut states = self.state_changes();
        let state = *states
            .wait_for(|s| matches!(s, State::Connected | State::Closed))
            .await
            .map_err(|_| Error::Closed)?;
        match state {
            State::Connected => Ok(()),
            _ => Err(Error::Closed),
        }
    }

    /// Sends a message to the configured device id, in as many blocks as it needs.
    ///
    /// Returns once the last block is acknowledged. With the W-bit set, then waits up to T3
    /// for the first block of the reply, and for the rest of it, and returns it; the reply
    /// may be an abort (`SxF0`). Without it, returns `None`.
    ///
    /// Dropping the returned future abandons the transaction; a late reply is then reported
    /// as [`Event::UnexpectedReply`]. Blocks already queued are still sent.
    ///
    /// # Errors
    ///
    /// [`Error::NotConnected`], [`Error::SendFailed`] (retry limit), [`Error::ReplyTimeout`]
    /// (T3), [`Error::ReplyDiscarded`] (T4), [`Error::Refused`], [`Error::ConnectionLost`],
    /// [`Error::MessageTooLong`], [`Error::Encode`], [`Error::Decode`] (reply body),
    /// [`Error::Closed`].
    pub async fn send(&self, message: Message) -> Result<Option<Message>, Error> {
        let reply = self.send_observed(message, |_| {}).await?;
        Ok(reply.map(|(_, message)| message))
    }

    /// As [`send`](Secs1::send), for tools that show frames: calls `sent` with the first
    /// block's header the moment the message is queued, and returns the reply with the
    /// header of its first block.
    ///
    /// # Errors
    ///
    /// As [`send`](Secs1::send).
    pub async fn send_observed(
        &self,
        message: Message,
        sent: impl FnOnce(&Header),
    ) -> Result<Option<(Header, Message)>, Error> {
        let inner = self.inner();
        let body = message.encode_body()?;
        if body.len() > MAX_MESSAGE_LENGTH {
            return Err(Error::MessageTooLong(body.len()));
        }
        let system_bytes = inner.system_bytes();
        let (stream, function, w_bit) = (message.stream(), message.function(), message.w_bit());
        let header = Header::new(
            inner.config.role.r_bit(),
            inner.config.device_id,
            stream,
            function,
            w_bit,
            system_bytes,
        );
        let blocks = Block::split(header, &body);
        if !w_bit {
            sent(&blocks[0].header);
            inner.queue(blocks).await?;
            return Ok(None);
        }

        let (started, done) = inner.register(system_bytes, stream, function)?;
        let _registration = Registration {
            inner,
            system_bytes,
        };
        sent(&blocks[0].header);
        inner.queue(blocks).await?;
        // T3 runs from the last block sent to the first block of the reply (E4 §7.3.2); the
        // driver enforces T4 for the blocks after it.
        // Without a start signal the transaction ended another way: `done` says how.
        if tokio::time::timeout(inner.config.timeouts.t3, started)
            .await
            .is_err()
        {
            return Err(Error::ReplyTimeout { stream, function });
        }
        match done.await {
            Ok(result) => result.map(Some),
            Err(_) => Err(inner.lost()),
        }
    }

    /// Replies to a primary received in [`Event::Primary`]: `SxF(y+1)`, echoing its device
    /// id and system bytes. Returns once the reply is sent.
    ///
    /// # Errors
    ///
    /// [`Error::NoReplyExpected`] when the primary's W-bit is clear,
    /// [`Error::NotConnected`], [`Error::SendFailed`], [`Error::MessageTooLong`],
    /// [`Error::Encode`], [`Error::ConnectionLost`], [`Error::Closed`].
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
        if body.len() > MAX_MESSAGE_LENGTH {
            return Err(Error::MessageTooLong(body.len()));
        }
        self.answer(to, function, &body).await
    }

    /// Answers a primary with an abort, `SxF0`: the usual answer to a message that cannot
    /// be handled.
    ///
    /// # Errors
    ///
    /// [`Error::NoReplyExpected`] when the primary's W-bit is clear,
    /// [`Error::NotConnected`], [`Error::SendFailed`], [`Error::ConnectionLost`],
    /// [`Error::Closed`].
    pub async fn abort(&self, to: &Incoming) -> Result<(), Error> {
        if !to.message.w_bit() || !to.message.is_primary() {
            return Err(Error::NoReplyExpected);
        }
        self.answer(to, 0, &[]).await
    }

    /// The first block's header [`reply`](Secs1::reply) (`function` = y + 1) or
    /// [`abort`](Secs1::abort) (`function` = 0) sends to `to`, the reply mask applied. A
    /// reply of more than one block numbers its blocks and sets the E-bit on the last.
    pub fn reply_header(&self, to: &Incoming, function: u8) -> Header {
        Header {
            block_number: 1,
            e_bit: true,
            ..self.message_header(to, function)
        }
    }

    /// The header of a reply or abort to `to`, before it is split into blocks.
    fn message_header(&self, to: &Incoming, function: u8) -> Header {
        let inner = self.inner();
        inner.masked(Header::new(
            inner.config.role.r_bit(),
            to.header.device_id,
            to.message.stream(),
            function,
            false,
            to.header.system_bytes,
        ))
    }

    /// Sets the mask XORed into the 10-byte header of every reply and abort sent from now on,
    /// a fault injection (other system bytes, another device id, the R-bit flipped). The block
    /// number and E-bit are set per block after it, so the mask leaves them alone. All zeros
    /// (the default) sends replies as they are.
    pub fn set_reply_mask(&self, mask: [u8; Header::LEN]) {
        *lock(&self.inner().reply_mask) = mask;
    }

    async fn answer(&self, to: &Incoming, function: u8, body: &[u8]) -> Result<(), Error> {
        let header = self.message_header(to, function);
        self.inner().queue(Block::split(header, body)).await
    }

    /// Ends the line for good: closes the stream and stops reopening it. Waits for the
    /// background tasks to finish. Idempotent.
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

/// A message to send, and who to tell when it is sent or has failed.
pub(crate) struct Outgoing {
    pub(crate) blocks: Vec<Block>,
    pub(crate) sent: oneshot::Sender<Result<(), Error>>,
}

/// An open transaction: a primary sent with the W-bit, waiting for its reply.
pub(crate) struct Pending {
    stream: u8,
    function: u8,
    /// Signalled by the first block of the reply, which stops T3.
    started: Option<oneshot::Sender<()>>,
    done: oneshot::Sender<Result<(Header, Message), Error>>,
}

impl Pending {
    /// Whether a secondary `S{stream}F{function}` answers this transaction.
    fn answered_by(&self, stream: u8, function: u8) -> bool {
        self.stream == stream && (function == 0 || self.function.checked_add(1) == Some(function))
    }
}

/// The open line, if any, and the open transactions. One lock, so that registering a
/// transaction and the line closing cannot interleave.
#[derive(Default)]
struct LineState {
    outgoing: Option<mpsc::UnboundedSender<Outgoing>>,
    pending: HashMap<u32, Pending>,
}

pub(crate) struct Inner {
    pub(crate) config: Config,
    line: Mutex<LineState>,
    next_transaction: AtomicU32,
    state: watch::Sender<State>,
    /// Taken when the driver stops, so `Events::recv` ends even while handles live on.
    events: Mutex<Option<mpsc::UnboundedSender<Event>>>,
    /// XORed into the header of every reply and abort sent; see [`Secs1::set_reply_mask`].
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

    /// The system bytes of a new primary (E4 R1-5): the source id, then a transaction id
    /// counting 1–65535 and wrapping back to 1.
    fn system_bytes(&self) -> u32 {
        let n = self.next_transaction.fetch_add(1, Ordering::Relaxed);
        let transaction = n % 0xFFFF + 1;
        u32::from(self.config.source_id) << 16 | transaction
    }

    fn set_state(&self, state: State) {
        debug!(?state, "SECS-I state");
        self.state.send_replace(state);
    }

    pub(crate) fn emit(&self, event: Event) {
        if let Some(events) = &*lock(&self.events) {
            let _ = events.send(event);
        }
    }

    /// The error for "no line": closed for good, or just not open.
    fn not_connected(&self) -> Error {
        if *self.state.borrow() == State::Closed {
            Error::Closed
        } else {
            Error::NotConnected
        }
    }

    /// The error for a transaction whose line closed.
    fn lost(&self) -> Error {
        if *self.state.borrow() == State::Closed {
            Error::Closed
        } else {
            Error::ConnectionLost
        }
    }

    /// Queues blocks on the open line and waits until they are sent.
    async fn queue(&self, blocks: Vec<Block>) -> Result<(), Error> {
        let (sent, rx) = oneshot::channel();
        {
            let line = lock(&self.line);
            let outgoing = line.outgoing.as_ref().ok_or_else(|| self.not_connected())?;
            outgoing
                .send(Outgoing { blocks, sent })
                .map_err(|_| self.lost())?;
        }
        rx.await.map_err(|_| self.lost())?
    }

    /// Opens a transaction under `system_bytes`.
    #[allow(clippy::type_complexity)]
    fn register(
        &self,
        system_bytes: u32,
        stream: u8,
        function: u8,
    ) -> Result<
        (
            oneshot::Receiver<()>,
            oneshot::Receiver<Result<(Header, Message), Error>>,
        ),
        Error,
    > {
        let mut line = lock(&self.line);
        if line.outgoing.is_none() {
            return Err(self.not_connected());
        }
        let (started_tx, started_rx) = oneshot::channel();
        let (done_tx, done_rx) = oneshot::channel();
        line.pending.insert(
            system_bytes,
            Pending {
                stream,
                function,
                started: Some(started_tx),
                done: done_tx,
            },
        );
        Ok((started_rx, done_rx))
    }

    fn unregister(&self, system_bytes: u32) {
        lock(&self.line).pending.remove(&system_bytes);
    }

    /// The first block of a secondary arrived: stops T3 of the transaction it answers.
    /// Returns whether one is open.
    pub(crate) fn reply_started(&self, header: &Header) -> bool {
        let mut line = lock(&self.line);
        match line.pending.get_mut(&header.system_bytes) {
            Some(p) if p.answered_by(header.stream, header.function) => {
                if let Some(started) = p.started.take() {
                    let _ = started.send(());
                }
                true
            }
            _ => false,
        }
    }

    /// Completes the transaction a complete secondary answers, handing it `result`.
    /// Gives `result` back when no transaction is open for it.
    pub(crate) fn complete(
        &self,
        header: &Header,
        result: Result<Message, Error>,
    ) -> Option<Result<Message, Error>> {
        let mut line = lock(&self.line);
        let open = line
            .pending
            .get(&header.system_bytes)
            .is_some_and(|p| p.answered_by(header.stream, header.function));
        if !open {
            return Some(result);
        }
        if let Some(p) = line.pending.remove(&header.system_bytes) {
            let _ = p.done.send(result.map(|message| (*header, message)));
        }
        None
    }

    /// Fails the open transaction `system_bytes` with `error`.
    pub(crate) fn fail(&self, system_bytes: u32, error: Error) {
        if let Some(p) = lock(&self.line).pending.remove(&system_bytes) {
            let _ = p.done.send(Err(error));
        }
    }

    /// S9F1/3/5/7/11 carry the 10-byte header (MHEAD) of the message the equipment refuses,
    /// instead of a reply. When it names one of our open transactions, fail that
    /// transaction now rather than at T3.
    pub(crate) fn refuse_named_transaction(&self, message: &Message) {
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
        let mut line = lock(&self.line);
        let names_it = line
            .pending
            .get(&mhead.system_bytes)
            .is_some_and(|p| (p.stream, p.function) == (mhead.stream, mhead.function));
        if names_it {
            if let Some(p) = line.pending.remove(&mhead.system_bytes) {
                debug!(%mhead, %s9, "equipment refused a transaction");
                let _ = p.done.send(Err(Error::Refused(s9)));
            }
        }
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

// ---------------------------------------------------------------------------------------
// The driver: one line after another.

struct Acceptor {
    rx: mpsc::Receiver<(TcpStream, SocketAddr)>,
    busy: Arc<AtomicBool>,
}

/// TCP server: accepts connections and hands them to the driver, closing any that arrive
/// while one is in use.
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
pub(crate) async fn stopped(shutdown: &mut watch::Receiver<bool>) {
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

/// Opens `config.link`: the stream and a name for the other end.
async fn open(
    config: &Config,
    acceptor: Option<&mut Acceptor>,
) -> Result<Option<(BoxIo, String)>, String> {
    match (&config.link, acceptor) {
        (Link::TcpClient { remote }, _) => {
            match tokio::time::timeout(config.reconnect, TcpStream::connect(remote)).await {
                Ok(Ok(stream)) => {
                    let _ = stream.set_nodelay(true);
                    Ok(Some((Box::pin(stream), remote.to_string())))
                }
                Ok(Err(e)) => Err(e.to_string()),
                Err(_) => Err(format!("no connection within {:?}", config.reconnect)),
            }
        }
        (Link::TcpServer { .. }, Some(acceptor)) => match acceptor.rx.recv().await {
            Some((stream, peer)) => {
                acceptor.busy.store(true, Ordering::Release);
                let _ = stream.set_nodelay(true);
                Ok(Some((Box::pin(stream), peer.to_string())))
            }
            None => Ok(None),
        },
        (Link::TcpServer { .. }, None) => unreachable!("a TCP server always has an acceptor"),
        #[cfg(feature = "serial")]
        (Link::Serial { port, baud }, _) => {
            use tokio_serial::SerialPortBuilderExt;
            tokio_serial::new(port, *baud)
                .data_bits(tokio_serial::DataBits::Eight)
                .parity(tokio_serial::Parity::None)
                .stop_bits(tokio_serial::StopBits::One)
                .flow_control(tokio_serial::FlowControl::None)
                .open_native_async()
                .map(|stream| Some((Box::pin(stream) as BoxIo, port.clone())))
                .map_err(|e| e.to_string())
        }
    }
}

async fn drive(inner: Arc<Inner>, mut source: Source, mut shutdown: watch::Receiver<bool>) {
    let config = inner.config.clone();
    loop {
        if *shutdown.borrow() {
            break;
        }

        let (stream, peer) = match &mut source {
            Source::Attached(stream) => match stream.take() {
                Some(stream) => (stream, "attached stream".to_string()),
                None => break,
            },
            Source::Link(acceptor) => {
                let opened = tokio::select! {
                    _ = stopped(&mut shutdown) => break,
                    opened = open(&config, acceptor.as_mut()) => opened,
                };
                match opened {
                    Ok(Some(opened)) => opened,
                    Ok(None) => break,
                    Err(reason) => {
                        debug!(link = %config.link, %reason, "cannot open the line");
                        inner.emit(Event::Disconnected {
                            reason: DisconnectReason::ConnectFailed(reason),
                        });
                        if !pause(config.reconnect, &mut shutdown).await {
                            break;
                        }
                        continue;
                    }
                }
            }
        };

        let (outgoing_tx, outgoing_rx) = mpsc::unbounded_channel();
        lock(&inner.line).outgoing = Some(outgoing_tx);
        inner.set_state(State::Connected);
        inner.emit(Event::Connected { peer });

        let reason = line::run(&inner, stream, outgoing_rx, &mut shutdown).await;

        // Tear down: no new transactions; the open ones and the queued sends fail as their
        // senders drop.
        {
            let mut line = lock(&inner.line);
            line.outgoing = None;
            line.pending.clear();
        }
        let stopping = *shutdown.borrow() || matches!(source, Source::Attached(_));
        inner.set_state(if stopping {
            State::Closed
        } else {
            State::NotConnected
        });
        inner.emit(Event::Disconnected {
            reason: if *shutdown.borrow() {
                DisconnectReason::Shutdown
            } else {
                reason
            },
        });
        if let Source::Link(Some(acceptor)) = &source {
            acceptor.busy.store(false, Ordering::Release);
        }
        if stopping {
            break;
        }
        if !matches!(config.link, Link::TcpServer { .. })
            && !pause(config.reconnect, &mut shutdown).await
        {
            break;
        }
    }
    inner.set_state(State::Closed);
    // End the event stream: a reader holding a `Secs1` clone would otherwise wait forever.
    lock(&inner.events).take();
}
