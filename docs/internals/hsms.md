# Internals: `hsms`

How one HSMS-SS connection is run. For using it, see [Tutorial 3](../tutorial/03-talking-hsms.md);
for the protocol, the [HSMS reference](../reference/hsms.md).

## Modules

| File | Holds |
| ---- | ----- |
| `src/header.rs` | `Header` (10 bytes), `SType`, `SelectStatus`, `RejectReason`, constructors for control headers |
| `src/frame.rs` | `Frame` (header + body bytes), `read_frame` with T8 and the length checks |
| `src/config.rs` | `Config`, `Mode` (active/passive), `Timeouts`, `Quirks`, validation |
| `src/connection.rs` | `Hsms` (the handle), the driver task, the select procedure, transactions |
| `src/event.rs` | `Event`, `Events`, `Incoming`, `State`, `DisconnectReason` |
| `src/error.rs` | `Error`, `S9Error` |

## Tasks and shared state

```text
 application                 background tasks (per Hsms)
 ───────────                 ─────────────────────────────────────────────────────────
 Hsms (clone) ──┐
 Hsms (clone) ──┼─ Arc<Shared> ─ Arc<Inner> ◀──── driver task: connect/accept → select →
                │      │                            SELECTED loop → teardown → again
                │      │                                  │            │
                │      │                           reader task    writer task
                │      │                           (read_frame)   (write_all)
                │      ▼
                │  Inner {
                │    config,
                │    link: Mutex<Link { writer: Option<Sender<Frame>>, kill, pending: HashMap<u32, Pending> }>,
                │    next_system_bytes: AtomicU32,
                │    state: watch::Sender<State>,
                │    events: Mutex<Option<UnboundedSender<Event>>>,
                │  }
 Events ◀───────┴──────────── unbounded channel of Event
```

- **One driver task** owns the lifecycle: in active mode connect (timeout T5) or, in passive
  mode, take a connection from the **accept loop** task (which closes any second connection
  at once); run the select procedure; run the SELECTED loop; tear down; pause T5 (active);
  and again, until shutdown.
- **While selected**, a **reader task** turns the socket into frames (`read_frame`) and a
  **writer task** drains an unbounded channel of frames into the socket. The driver sits in
  between, in a `select!` over: shutdown, a kill request, the next frame, the linktest
  interval.
- **`Link` under one mutex** holds the writer channel and the open transactions. Registering
  a transaction and the connection ending take the same lock, so a caller can never wait on
  a transaction that the teardown has already missed.
- **The handle** is `Arc<Shared>`; dropping the last clone sends shutdown (`Drop for
  Shared`), so the tasks stop.

## The select procedure (E37.1 Tables 1 and 2)

`select_procedure` runs once per connection, before the reader and writer tasks exist, on
the raw halves of the socket:

- **Active**: send `Select.req` with fresh system bytes; wait T6 for one frame; it must be a
  `Select.rsp` with the same system bytes and SelectStatus 0.
- **Passive**: wait T7 for one frame; it must be a `Select.req`; answer `Select.rsp` status 0
  echoing its system bytes.

Anything else (another SType, a timeout, a bad length) closes the connection and is
reported as `DisconnectReason::SelectFailed`, then T5 starts **after** the close.

## Transactions

`Hsms::send(message)`:

1. encode the body; take the next system bytes (`fetch_add` on an atomic counter);
2. without the W-bit: queue the frame, return `None`;
3. with it: `register(system_bytes, Waiting::Data { stream, function })` inserts a `Pending`
   with a oneshot sender, under the link lock; a `Registration` guard removes it on drop
   (completion, error or cancellation of the caller's future);
4. queue the frame; await the oneshot with `timeout(T3)`;
5. decode the reply body with the configured `DecodeLimits`.

On the driver side, `handle_data` decides what a data frame is:

- **A reply** if its function is even (0 = abort) and an open transaction has the same
  system bytes **and** answers it (same stream, function + 1 or 0). The peer's primaries
  carry the peer's own system bytes, which may collide with ours: an odd function is never
  matched. With `Quirks::match_replies_by_order`, a reply that matches no system bytes goes
  to the oldest open transaction of the same stream and function + 1.
- **An S9F1/3/5/7/11** whose 10-byte MHEAD names an open transaction fails that transaction
  at once with `Error::Refused` (`refuse_named_transaction`), and is still emitted as a
  primary.
- Otherwise `Event::Primary`, `Event::UnexpectedReply` (a reply nobody waits for), or
  `Event::BadBody` (undecodable body).

Control frames: Linktest.req is answered; Select.req while selected gets status 1; a
Reject.req fails the transaction it names; Separate.req ends the connection; Deselect and
unknown STypes are rejected with reason 1, a non-zero PType with reason 2, a response to
nothing with reason 3.

## Timers

| Timer | Implemented by |
| ----- | -------------- |
| T3 | `tokio::time::timeout` around the caller's oneshot; the connection stays |
| T5 | the connect timeout, and the pause between attempts (active) |
| T6 | the select procedure's wait (active), and `linktest()`'s wait; expiry kills the connection |
| T7 | the select procedure's wait (passive) |
| T8 | `read_frame`: the first byte of a message may take forever (an idle link), every later read must deliver within T8 |
| linktest | an `interval` in the SELECTED loop spawning `linktest()` |

## Teardown

When the SELECTED loop ends (any reason), the driver takes the writer channel and the kill
sender out of `Link` and clears `pending`: every waiting caller's oneshot is dropped and
fails with `ConnectionLost` (or `Closed` after `close()`). The reader is aborted; the writer
is given T6 to flush (a Separate.req may be queued); the state becomes `NotConnected`, or
`Closed` on shutdown, and `Event::Disconnected` carries the reason. When the driver exits
for good it drops the events sender, so `Events::recv` returns `None`.

## Framing safety

`read_frame` reads the 4-byte length, refuses a length below 10 or above
`max_message_length` **before** allocating, then reads exactly that many bytes, each read
bounded by T8. A peer can therefore neither exhaust memory with a huge length nor hold a
half-sent message forever.

## How it is tested

| Suite | Proves |
| ----- | ------ |
| unit tests | header and frame bytes for every type, code tables, T8 behaviour, config ranges |
| `tests/active.rs`, `tests/passive.rs` | E37.1 Tables 1 and 2 row by row against a byte-level fake peer, timers measured |
| `tests/transactions.rs` | reply matching, T3 bounds, 1,000 concurrent transactions, colliding system bytes, cancellation, S9 refusal, the order quirk |
| `tests/control.rs` | linktest both ways, Select while selected, reject reasons, length and T8 violations |
| `tests/robustness.rs` | random and malformed frames never panic the host |
| `tests/interop.rs` | an independent Python GEM equipment, active and passive |
