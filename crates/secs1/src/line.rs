//! One open line: the block transfer protocol (SEMI E4 §5, Figure 2) and the message
//! protocol (E4 §7, Figure 4).
//!
//! The block transfer protocol moves one block at a time, in one direction at a time:
//!
//! ```text
//! sender                     receiver
//!   ENQ  ------------------>             request to send
//!        <------------------  EOT        ready to receive         (sender waits T2)
//!   length, header, data, checksum  -->  (receiver: T2 for the length, then T1 per byte)
//!        <------------------  ACK / NAK                           (sender waits T2)
//! ```
//!
//! Both ends may send ENQ at once: the host (slave) then gives way, receives the
//! equipment's block, and sends its own afterwards. A block that is not acknowledged is
//! retried from ENQ, up to RTY times.
//!
//! The message protocol puts blocks together into messages: it routes them by device id
//! and R-bit, drops duplicates, matches replies to their primaries by system bytes, and
//! limits the time between blocks of one message to T4.

use std::collections::{HashMap, VecDeque};
use std::convert::Infallible;
use std::sync::Arc;

use secs2::Message;
use tokio::io::{AsyncReadExt, AsyncWriteExt, ReadHalf, WriteHalf};
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;
use tracing::{debug, trace, warn};

use crate::Error;
use crate::block::{ACK, Block, ENQ, EOT, NAK, valid_length};
use crate::connection::{BoxIo, Inner, Outgoing, stopped};
use crate::event::{DiscardReason, DisconnectReason, Event, Incoming};
use crate::header::Header;

/// Runs the protocol on `stream` until it ends or shutdown is requested.
pub(crate) async fn run(
    inner: &Arc<Inner>,
    stream: BoxIo,
    outgoing: mpsc::UnboundedReceiver<Outgoing>,
    shutdown: &mut watch::Receiver<bool>,
) -> DisconnectReason {
    let (rd, wr) = tokio::io::split(stream);
    let (bytes_tx, bytes_rx) = mpsc::channel(16);
    let reader = tokio::spawn(read_loop(rd, bytes_tx));
    let mut line = Line {
        inner,
        input: Input {
            rx: bytes_rx,
            buf: VecDeque::new(),
        },
        wr,
        outgoing,
        sending: None,
        open: HashMap::new(),
        last_header: None,
    };
    let reason = tokio::select! {
        _ = stopped(shutdown) => DisconnectReason::Shutdown,
        Err(reason) = line.idle() => reason,
    };
    reader.abort();
    let _ = line.wr.shutdown().await;
    reason
}

/// Reads the stream in chunks; the driver keeps its own buffer, so reading stays cancel
/// safe.
async fn read_loop(mut rd: ReadHalf<BoxIo>, tx: mpsc::Sender<std::io::Result<Vec<u8>>>) {
    let mut buf = [0u8; 512];
    loop {
        match rd.read(&mut buf).await {
            Ok(0) => return,
            Ok(n) => {
                if tx.send(Ok(buf[..n].to_vec())).await.is_err() {
                    return;
                }
            }
            Err(e) => {
                let _ = tx.send(Err(e)).await;
                return;
            }
        }
    }
}

/// What waiting for a character gave.
enum Got {
    Byte(u8),
    Timeout,
}

/// The received characters not yet used.
struct Input {
    rx: mpsc::Receiver<std::io::Result<Vec<u8>>>,
    buf: VecDeque<u8>,
}

impl Input {
    fn take(&mut self, chunk: Option<std::io::Result<Vec<u8>>>) -> Result<(), DisconnectReason> {
        match chunk {
            Some(Ok(bytes)) => {
                self.buf.extend(bytes);
                Ok(())
            }
            Some(Err(e)) => Err(DisconnectReason::Io(e.to_string())),
            None => Err(DisconnectReason::PeerClosed),
        }
    }

    /// Moves everything already read into the buffer, without waiting.
    fn pull(&mut self) -> Result<(), DisconnectReason> {
        loop {
            match self.rx.try_recv() {
                Ok(chunk) => self.take(Some(chunk))?,
                Err(mpsc::error::TryRecvError::Empty) => return Ok(()),
                Err(mpsc::error::TryRecvError::Disconnected) => {
                    return Err(DisconnectReason::PeerClosed);
                }
            }
        }
    }

    /// The next character, if it arrives before `deadline`.
    async fn byte_before(&mut self, deadline: Instant) -> Result<Got, DisconnectReason> {
        loop {
            if let Some(b) = self.buf.pop_front() {
                return Ok(Got::Byte(b));
            }
            match tokio::time::timeout_at(deadline, self.rx.recv()).await {
                Err(_) => return Ok(Got::Timeout),
                Ok(chunk) => self.take(chunk)?,
            }
        }
    }

    async fn byte_within(&mut self, limit: std::time::Duration) -> Result<Got, DisconnectReason> {
        self.byte_before(Instant::now() + limit).await
    }

    /// Drops whatever was received (E4 R1-4.4: before answering ENQ with EOT).
    fn clear(&mut self) -> Result<(), DisconnectReason> {
        self.pull()?;
        self.buf.clear();
        Ok(())
    }
}

/// How one attempt to send a block ended.
enum Transfer {
    Sent,
    /// The other end sent ENQ too and wins: receive its block first.
    Contention,
    /// Not acknowledged within the retry limit.
    Failed,
}

/// A message being sent, block by block.
struct Sending {
    outgoing: Outgoing,
    next: usize,
}

/// A multi-block message being received (an "open message", E4 §7.4.4).
struct Open {
    /// The first block's header.
    first: Header,
    next_block: u16,
    data: Vec<u8>,
    /// T4: when the next block is due.
    deadline: Instant,
    /// Whether it answers one of our transactions.
    reply: bool,
}

/// Blocks of one message share system bytes, stream and function.
type OpenKey = (u32, u8, u8);

struct Line<'a> {
    inner: &'a Arc<Inner>,
    input: Input,
    wr: WriteHalf<BoxIo>,
    outgoing: mpsc::UnboundedReceiver<Outgoing>,
    sending: Option<Sending>,
    open: HashMap<OpenKey, Open>,
    /// The header of the last block accepted, for duplicate detection (E4 §7.4.2).
    last_header: Option<Header>,
}

impl Line<'_> {
    async fn write(&mut self, bytes: &[u8]) -> Result<(), DisconnectReason> {
        let io = |e: std::io::Error| DisconnectReason::Io(e.to_string());
        self.wr.write_all(bytes).await.map_err(io)?;
        self.wr.flush().await.map_err(io)
    }

    /// The Idle state: receive when the other end asks, otherwise send what is queued, and
    /// expire open messages at T4. Returns only when the line ends.
    async fn idle(&mut self) -> Result<Infallible, DisconnectReason> {
        loop {
            self.expire_open_messages();
            // Receiving comes first: the equipment cannot hold messages for long, and the
            // host gives way in contention anyway.
            self.input.pull()?;
            if let Some(b) = self.input.buf.pop_front() {
                if b == ENQ {
                    self.receive_block().await?;
                } else {
                    trace!(byte = format_args!("{b:#04x}"), "ignored in idle");
                }
                continue;
            }
            if self.sending.is_none() {
                if let Ok(outgoing) = self.outgoing.try_recv() {
                    self.sending = Some(Sending { outgoing, next: 0 });
                }
            }
            if self.sending.is_some() {
                self.send_next_block().await?;
                continue;
            }

            let deadline = self.open.values().map(|o| o.deadline).min();
            tokio::select! {
                chunk = self.input.rx.recv() => self.input.take(chunk)?,
                outgoing = self.outgoing.recv() => {
                    if let Some(outgoing) = outgoing {
                        self.sending = Some(Sending { outgoing, next: 0 });
                    }
                }
                _ = tokio::time::sleep_until(deadline.unwrap_or_else(Instant::now)), if deadline.is_some() => {}
            }
        }
    }

    // -----------------------------------------------------------------------------------
    // Block transfer protocol.

    async fn send_next_block(&mut self) -> Result<(), DisconnectReason> {
        let Some(sending) = &self.sending else {
            return Ok(());
        };
        let block = &sending.outgoing.blocks[sending.next];
        let header = block.header;
        let bytes = block.to_bytes();
        match self.transfer(&bytes).await? {
            Transfer::Sent => {
                trace!(%header, "SECS-I block sent");
                let sending = self.sending.as_mut().expect("still sending");
                sending.next += 1;
                if sending.next == sending.outgoing.blocks.len() {
                    let done = self.sending.take().expect("still sending");
                    let _ = done.outgoing.sent.send(Ok(()));
                }
            }
            Transfer::Contention => {
                debug!(%header, "contention: receiving first");
                self.receive_block().await?;
            }
            Transfer::Failed => {
                warn!(%header, retry_limit = self.inner.config.retry_limit, "send failed");
                let failed = self.sending.take().expect("still sending");
                let _ = failed.outgoing.sent.send(Err(Error::SendFailed {
                    stream: header.stream,
                    function: header.function,
                }));
            }
        }
        Ok(())
    }

    /// Line control and Send (E4 §5.8.2–5.8.3, §5.8.6): ENQ, wait for EOT, send the block,
    /// wait for ACK; retried up to RTY times.
    async fn transfer(&mut self, bytes: &[u8]) -> Result<Transfer, DisconnectReason> {
        let config = &self.inner.config;
        let (t2, retry_limit, master) = (
            config.timeouts.t2,
            config.retry_limit,
            config.role.is_master(),
        );
        let mut tries = 0u8;
        loop {
            self.write(&[ENQ]).await?;
            let deadline = Instant::now() + t2;
            let ready = loop {
                match self.input.byte_before(deadline).await? {
                    Got::Byte(EOT) => break true,
                    // The slave yields; the master ignores everything but EOT.
                    Got::Byte(ENQ) if !master => return Ok(Transfer::Contention),
                    Got::Byte(b) => trace!(byte = format_args!("{b:#04x}"), "ignored after ENQ"),
                    Got::Timeout => break false,
                }
            };
            if ready {
                self.write(bytes).await?;
                // Any character other than ACK counts as NAK (E4 A1-1.5).
                match self.input.byte_within(t2).await? {
                    Got::Byte(ACK) => return Ok(Transfer::Sent),
                    Got::Byte(b) => debug!(byte = format_args!("{b:#04x}"), "block not accepted"),
                    Got::Timeout => debug!("no ACK within T2"),
                }
            } else {
                debug!("no EOT within T2");
            }
            tries += 1;
            if tries > retry_limit {
                return Ok(Transfer::Failed);
            }
        }
    }

    /// Receive and Receive Completion (E4 §5.8.4–5.8.5), after an ENQ was read: EOT, the
    /// length within T2, every further character within T1, then ACK or NAK.
    async fn receive_block(&mut self) -> Result<(), DisconnectReason> {
        let t = self.inner.config.timeouts;
        self.input.clear()?;
        self.write(&[EOT]).await?;
        let length = match self.input.byte_within(t.t2).await? {
            Got::Byte(n) => n,
            Got::Timeout => {
                debug!("no length byte within T2");
                return self.write(&[NAK]).await;
            }
        };
        if !valid_length(length) {
            debug!(length, "illegal block length");
            return self.refuse().await;
        }
        let mut bytes = Vec::with_capacity(usize::from(length) + 2);
        while bytes.len() < usize::from(length) + 2 {
            match self.input.byte_within(t.t1).await? {
                Got::Byte(b) => bytes.push(b),
                Got::Timeout => {
                    debug!(received = bytes.len(), "T1 inter-character timeout");
                    return self.write(&[NAK]).await;
                }
            }
        }
        match Block::from_bytes(&bytes) {
            Ok(block) => {
                self.write(&[ACK]).await?;
                self.accept(block);
                Ok(())
            }
            Err(e) => {
                debug!(error = %e, "bad block");
                self.refuse().await
            }
        }
    }

    /// NAK a bad block, but only once the sender has stopped: after T1 without a character
    /// (E4 §5.8.5, A1-1.6).
    async fn refuse(&mut self) -> Result<(), DisconnectReason> {
        let t1 = self.inner.config.timeouts.t1;
        while let Got::Byte(_) = self.input.byte_within(t1).await? {}
        self.write(&[NAK]).await
    }

    // -----------------------------------------------------------------------------------
    // Message protocol.

    fn discard(&self, header: Header, reason: DiscardReason) {
        debug!(%header, %reason, "SECS-I block discarded");
        self.inner.emit(Event::Discarded { header, reason });
    }

    /// Message receive (E4 §7.4, Figure 4) for a correctly received block.
    fn accept(&mut self, block: Block) {
        let h = block.header;
        trace!(header = %h, len = block.data.len(), "SECS-I block received");
        let config = &self.inner.config;
        if h.r_bit == config.role.r_bit() || h.device_id != config.device_id {
            return self.discard(h, DiscardReason::Routing);
        }
        if config.duplicate_detection && self.last_header == Some(h) {
            debug!(header = %h, "duplicate block dropped");
            return;
        }
        self.last_header = Some(h);

        let key = (h.system_bytes, h.stream, h.function);
        if let Some(open) = self.open.get_mut(&key) {
            if h.block_number == open.next_block && h.w_bit == open.first.w_bit {
                open.data.extend_from_slice(&block.data);
                if open.data.len() > config.max_message_length {
                    let open = self.open.remove(&key).expect("open");
                    return self.drop_open(open, DiscardReason::TooLong);
                }
                if h.e_bit {
                    let open = self.open.remove(&key).expect("open");
                    return self.deliver(open.first, open.data);
                }
                open.next_block += 1;
                open.deadline = Instant::now() + config.timeouts.t4;
                return;
            }
        }
        if !h.is_first_block() {
            return self.discard(h, DiscardReason::Unexpected);
        }

        // The first block of a message: of a primary, or of a reply, which stops T3.
        let reply = !h.is_primary() && self.inner.reply_started(&h);
        if let Some(previous) = self.open.remove(&key) {
            debug!(header = %previous.first, "an open message restarted");
        }
        if block.data.len() > config.max_message_length {
            let open = Open {
                first: h,
                next_block: 0,
                data: Vec::new(),
                deadline: Instant::now(),
                reply,
            };
            return self.drop_open(open, DiscardReason::TooLong);
        }
        if h.e_bit {
            return self.deliver(h, block.data);
        }
        self.open.insert(
            key,
            Open {
                first: h,
                next_block: h.block_number + 1,
                data: block.data,
                deadline: Instant::now() + config.timeouts.t4,
                reply,
            },
        );
    }

    fn drop_open(&self, open: Open, reason: DiscardReason) {
        self.discard(open.first, reason);
        if open.reply {
            self.inner
                .fail(open.first.system_bytes, Error::ReplyDiscarded(reason));
        }
    }

    /// Cancels the open messages whose next block is overdue (E4 §7.4.3).
    fn expire_open_messages(&mut self) {
        let now = Instant::now();
        let overdue: Vec<OpenKey> = self
            .open
            .iter()
            .filter(|(_, o)| o.deadline <= now)
            .map(|(k, _)| *k)
            .collect();
        for key in overdue {
            let open = self.open.remove(&key).expect("open");
            self.drop_open(open, DiscardReason::InterBlockTimeout);
        }
    }

    /// A complete message: to the transaction waiting for it, or to the application.
    fn deliver(&self, header: Header, data: Vec<u8>) {
        let decoded = Message::decode_body_with(
            header.stream,
            header.function,
            header.w_bit,
            &data,
            self.inner.config.decode_limits,
        )
        .map_err(|e| match e {
            secs2::Error::Decode(d) => d,
            other => unreachable!("a 7-bit stream is always valid: {other}"),
        });
        let decoded = if header.is_primary() {
            decoded
        } else {
            match self.inner.complete(&header, decoded.map_err(Error::Decode)) {
                None => return,
                Some(Ok(message)) => Ok(message),
                Some(Err(Error::Decode(d))) => Err(d),
                Some(Err(_)) => unreachable!("only decode errors are handed over"),
            }
        };
        match decoded {
            Ok(message) => {
                self.inner.refuse_named_transaction(&message);
                let incoming = Incoming { message, header };
                self.inner.emit(if incoming.message.is_primary() {
                    Event::Primary(incoming)
                } else {
                    Event::UnexpectedReply(incoming)
                });
            }
            Err(error) => {
                warn!(%header, %error, "undecodable message body");
                self.inner.emit(Event::BadBody { header, error });
            }
        }
    }
}
