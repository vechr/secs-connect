# Internals: `secs-testkit`

How the simulated equipment is built. For using it, see [Tutorial 6](../tutorial/06-testing-your-host.md);
for every message it handles, the [testkit messages reference](../reference/testkit-messages.md).

## Modules

| File | Holds |
| ---- | ----- |
| `src/equipment.rs` | `EquipmentBuilder`, `Equipment` (the handle), `Delivery`; sending the equipment's own messages; the trace task; spooling |
| `src/link.rs` | the equipment side of HSMS-SS: listen/connect, select, linktest, separate, dispatch of host primaries, `Shared` |
| `src/model.rs` | the GEM model: definitions, `State`, the built-in answer to every primary, traces, limits |
| `src/response.rs` | `Response`: the default, a reply, or a fault |
| `src/id.rs` | `Id`, compared by value whatever the width |

## An independent peer

`link.rs` implements the equipment side of HSMS-SS on its own, using only `hsms`'s **frame
types** (`Frame`, `Header`, `read_frame`), not its connection code. Two reasons:

- the simulator is a **second implementation** of the protocol, so a misunderstanding in
  `hsms` shows up as a failing test instead of hiding on both sides;
- it can **break the protocol on purpose**: refuse Select, ignore Linktest, send Reject,
  drop the connection, write arbitrary bytes.

```text
 Equipment handle ─┐
                   ├─ Arc<Shared> { config, model: Mutex<Model>, handlers, once, history,
 run_traces task ──┘                received, selected, shutdown, traces_changed,
                                    conn: Mutex<Option<writer>>, pending, generation, … }
                                      ▲
 listen / connect task ──▶ serve(connection) ──▶ select ──▶ frames ──▶ data() ──▶ respond
```

Each connection gets a **generation** number; writes and kills name it, so a late reply
meant for a connection that has since ended is never written to the next one.

## Answering a host primary

For each data primary from the host, `data()`:

1. records it (`history`, and the `received` channel behind `recv`/`expect`);
2. picks the response: a queued `once` response for this SxFy if any, else the handler
   registered with `on`, else `Response::Default`;
3. `resolve` replaces `Response::Default`, at any depth inside `Delay`, by
   `Model::respond(message)`, **applying its effect now** (a report defined by a delayed
   S2F33 exists before S2F34 is sent); after an S2F23 it wakes the trace task;
4. `act` waits out any `Delay`, then writes the reply, an abort, an S9 with the message's
   header, a Reject.req, raw bytes, or closes the connection;
5. after S6F24 with RSDC 0, spawns the transmission of the spooled messages, in order.

## The GEM model

`Model` holds the builder's definitions (variables of three kinds, events with the
variables they offer, alarms, commands, limit capabilities) and `State`, what the host has
built: reports, links, enabled events and alarms, control state, clock, recipes, terminal
text, commands received, traces, spooling settings, spool, limits.

`Model::respond` enforces, before anything else:

- off-line: everything but S1F13 and S1F17 is aborted;
- `strict_communication` before S1F13: everything but S1F13 is aborted;

then `answer` matches on (stream, function). Each arm validates the body (a wrong shape is
`Illegal`, answered with S9F7) and applies E5's rules, all or nothing where E5 says so:
S2F15 sets no constant if one is out of range, S2F33 defines no report if one VID is unknown,
S2F45 changes no limit if one is refused. IDs from the host are accepted as a list or as one
vector (`<U4 1 2>`). Unknown functions get S9F5, unknown streams S9F3.

## The equipment's own messages

`trigger`, `trigger_annotated`, `set_alarm`, `clear_alarm`, `send_terminal` share one path:

1. `gate(stream, function)`: off-line → `Delivery::Offline`; strict and not communicating →
   `NotCommunicating`, unless that stream is spooled;
2. build the body from the model (only enabled events and alarms);
3. `acknowledged`: if the message must be **spooled** (its stream/function is in
   `state.spooling` and the host is not connected or not communicating), push it to
   `state.spool` → `Delivery::Spooled`; otherwise send it and return the host's
   acknowledge code.

## Traces

A trace started by S2F23 lives in two places: `State::traces` (what the host asked, visible
to tests) and `Model::trace_runs` (the next due time and the samples not yet sent).

`run_traces`, one task per equipment, loops: wait until the earliest due time, a
`traces_changed` notification, or shutdown; then `take_trace_samples(now)` takes every due
sample (the current values of its SVIDs), advances the due time by the period, and returns
an S6F1 body for every complete group of REPGSZ samples; the trace is removed after TOTSMP
samples. The S6F1s are sent from separate tasks (or spooled), so a slow host never delays
sampling.

## Conformance

`tests/conformance.rs` reads a SEMI E5 message definition file (`.xsc`) at run time, turns
each definition into a structural template, and checks every reply the model gives, every
message the equipment sends, and every request `secs-gem` builds against it. Three definitions
in the file contradict E5 itself; those are excused, with the reason printed. See the
[testkit messages reference](../reference/testkit-messages.md#conformance-to-the-e5-definitions).

## How it is tested

| Suite | Proves |
| ----- | ------ |
| `tests/model.rs`, `tests/model_more.rs` | every message of the model, request and exact reply, codes and side effects; traces (timing, groups, values sampled when due); spooling |
| `tests/faults.rs` | every `Response` and builder fault |
| `tests/link.rs` | the HSMS equipment side: select both ways, linktest, separate, reject reasons, one connection at a time |
| `tests/gem_host.rs` | the `secs-gem` host against the simulator, end to end |
| `tests/robustness.rs` | arbitrary primaries: every one asking for an answer gets a reply, an abort or an S9; the simulator never stalls |
| `tests/conformance.rs` | E5 definition-file conformance |
| `tests/interop.rs` | an independent Python GEM host against the simulator |
