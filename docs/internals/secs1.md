# Internals: `secs1`

How one SECS-I line is run. For using it, see [Tutorial 7](../tutorial/07-secs1-tools.md);
for the protocol byte by byte, the [SECS-I reference](../reference/secs1.md).

## Modules

| File | Holds |
| ---- | ----- |
| `src/header.rs` | `Header`: R-bit, device ID, W-bit, stream, function, E-bit, block number, system bytes |
| `src/block.rs` | `Block`, `checksum`, `valid_length`, `Block::split`, the handshake codes |
| `src/config.rs` | `Config`, `Link` (TCP client/server, serial), `Role` (host/equipment), `Timeouts` |
| `src/connection.rs` | `Secs1` (the handle), shared state and transactions, the line lifecycle (open, run, reopen) |
| `src/line.rs` | one open line: the block transfer protocol and the message protocol |
| `src/event.rs`, `src/error.rs` | `Event`, `Incoming`, `State`, `DiscardReason`, `DisconnectReason`; `Error`, `S9Error` |

The API mirrors `hsms`; the structure differs where the protocol does.

## Why one task

HSMS is full duplex: a reader and a writer task can run independently. SECS-I is **half
duplex**: before every block the two ends negotiate who talks (ENQ/EOT), and a sender must
read the receiver's answer before writing more. Reading and writing are therefore one
state machine, run by **one task per line** (`line::run`), with a helper task that only
reads the stream into chunks:

```text
 Secs1 handle ── queue(Outgoing { blocks, sent: oneshot }) ──▶ unbounded channel ─┐
                                                                                  ▼
 stream ──▶ reader task ──chunks──▶ Input { rx, buf: VecDeque<u8> } ──▶ Line::idle()  ── writes ──▶ stream
                                                                       │
                                     completes transactions (oneshots) ◀┘ emits Events
```

The reader task exists only to make reading cancel-safe: the line task waits on a channel
(`mpsc::Receiver::recv` is cancel-safe) and keeps unread bytes in its own buffer, so a
`select!` that times out never loses a byte.

## The lifecycle

`connection::drive` opens the line from `Config::link`:

- `TcpClient`: connect, with `reconnect` as the timeout; on failure, pause `reconnect` and retry;
- `TcpServer`: an accept loop task hands over one connection at a time (a second is closed);
- `Serial`: `tokio-serial`, 8N1, no flow control (feature `serial`);
- `Secs1::attach(stream)`: the stream given, once; when it ends, the handle closes.

Each open stream is boxed as `Pin<Box<dyn AsyncRead + AsyncWrite + Send>>` and handed to
`line::run`. When it returns (the other end closed, an I/O error, shutdown), the teardown is
the same as `hsms`: clear the outgoing channel and the open transactions under one lock, so
every waiting caller fails with `ConnectionLost` or `Closed`, then `Event::Disconnected`.

## The block transfer protocol (E4 §5, Figure 2)

`Line::idle` loops:

1. expire open messages whose T4 deadline passed;
2. pull whatever was read into the buffer; if a byte is waiting: ENQ → `receive_block`,
   anything else is ignored (E4: only ENQ means something in idle);
3. otherwise, if a message is being sent, send its next block;
4. otherwise wait for: a chunk of input, a message to send, or the next T4 deadline.

Receiving comes first, because the host is the slave: it gives way to the equipment.

**`transfer` (send one block)**: write ENQ; wait up to T2 for EOT, ignoring other characters,
except that a **slave** seeing ENQ returns `Contention` (the caller receives the equipment's
block, then retries its own from ENQ, not counted as a retry); after EOT write length,
header, data and checksum, and wait T2 for ACK. No EOT, no ACK, or any other character
(treated as NAK, E4 A1-1.5) counts one try; after `retry_limit` retries the send fails and the
caller gets `SendFailed`. A message's blocks are sent one per pass of the idle loop, so the
equipment can send in between.

**`receive_block`**: clear the buffer (E4 R1-4.4: noise between ENQ and EOT is not a length),
write EOT, wait T2 for the length byte, then each further byte within T1. A timeout NAKs at
once. An illegal length or a wrong checksum NAKs only after T1 of silence, so the NAK does
not collide with a sender that is still sending. A good block is ACKed, then handed to the
message protocol.

## The message protocol (E4 §7, Figure 4)

`Line::accept(block)`:

1. **Routing**: the device ID must be the configured one and the R-bit the other end's,
   or the block is discarded (`DiscardReason::Routing`; it was still ACKed).
2. **Duplicates**: a header equal to the last accepted block's is dropped (the sender missed
   our ACK and resent); `duplicate_detection` turns this off.
3. **Assembly**: open messages are kept in `HashMap<(system bytes, stream, function), Open>`.
   The next block of an open message (block number + 1, same W-bit) is appended, and its T4
   deadline reset; the E-bit completes it. A first block (number 0 or 1) starts a message;
   if it is a secondary, `reply_started` signals the waiting caller that T3 is over. Any
   other block is discarded (`Unexpected`). A message growing past `max_message_length` is
   discarded (`TooLong`).
4. **Delivery** (`deliver`): decode the body; a secondary goes to the transaction with its
   system bytes if one answers it, else to `Event::UnexpectedReply`; a primary to
   `Event::Primary`, after checking whether it is an S9 naming an open transaction.

Interleaved messages from the other end are kept apart by the map; messages sent by this
end go one at a time.

## Transactions and T3

`Secs1::send` builds the header (R-bit from the role, the configured device ID, new system
bytes), splits the body with `Block::split`, then:

1. registers a `Pending` with **two** oneshots, `started` and `done`;
2. queues the blocks and waits until the last one is ACKed (`sent`);
3. waits up to **T3 for `started`**: E4 times the reply from the last block sent to the
   **first** block of the reply;
4. waits for `done` without a timeout: the line enforces T4 between the reply's blocks and
   fails the transaction with `ReplyDiscarded(InterBlockTimeout)` if it expires.

System bytes follow E4 R1-5: the upper 16 bits are `source_id`, the lower 16 a transaction
counter from 1 to 65535 that never yields 0.

## How it is tested

| Suite | Proves |
| ----- | ------ |
| unit tests | header layout (E4 Figure 3), checksum, lengths, split/reassemble of random bodies |
| `tests/block_transfer.rs` | Figure 2 against a character-level fake peer: handshake, NAK and non-ACK retries, retry limit (timed), contention as slave and master, ACK followed by ENQ, noise cleared before EOT, NAK after silence, T1, T2 |
| `tests/messages.rs` | Figure 4: matching, multi-block both ways, interleaving, system bytes, duplicates, routing, sequence errors, T3 stopped by the first block, T4, aborts, S9, length limits |
| `tests/end_to_end.rs` | a host and an equipment line, 20 transactions each way at once, over a pipe and TCP; reconnect; one TCP connection at a time |
| `tests/interop.rs` | an independent Python GEM equipment over SECS-I/TCP |

Each branch was also checked by injecting a bug into it (no contention handling, an
off-by-one retry count, any character taken as ACK, no checksum check, no duplicate
detection, no R-bit check, no T4, T3 not stopped, no buffer clear, an early NAK, a zero
transaction ID, the E-bit, the block number): every one was caught.
