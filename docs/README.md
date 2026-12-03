# secs-connect documentation

SECS/GEM for Rust, host side: talk to semiconductor and electronics equipment over HSMS-SS
(TCP/IP) or SECS-I (RS-232, or a TCP/IP terminal server), handle GEM for you, and test it all
without a machine.

The documentation has five parts. Each answers a different question:

| Part | Answers | Read it |
| ---- | ------- | ------- |
| [Tutorial](#tutorial) | "How do I start?" | in order, once, with the code open |
| [How-to guides](#how-to-guides) | "How do I do *this*?" | when you have that task |
| [Concepts](#concepts) | "Why does it work like this?" | to understand the design |
| [Reference](#reference) | "What exactly is byte 4 / code 3 / this message?" | to look something up |
| [Internals](#internals) | "How is it implemented?" | to change or review the code |

Every Rust example in these pages is compiled, and most are run, as part of `cargo test`
(the doctests of `secs-testkit`), so the examples cannot drift from the code.

## Where to start

| You are | Start with |
| ------- | ---------- |
| New to SECS/GEM and to this library | [Tutorial 1: first run](tutorial/01-first-run.md), then the tutorial in order |
| Writing a host for a tool, and know GEM | [Tutorial 4: a GEM host](tutorial/04-gem-host.md), then [Connect a real tool](how-to/connect-a-real-tool.md) |
| Connecting an older RS-232 tool | [Tutorial 7: SECS-I tools](tutorial/07-secs1-tools.md) |
| Writing tests for a host | [Tutorial 6: testing your host](tutorial/06-testing-your-host.md) |
| Debugging a link that misbehaves | [Troubleshooting](how-to/troubleshooting.md) |
| Reviewing or extending the code | [Architecture](concepts/architecture.md), then [Internals](#internals) |

## Tutorial

Step by step, from nothing to a tested host. Each chapter builds on the one before; none
needs real equipment, because each runs against the simulated tool of `secs-testkit`.

1. [First run](tutorial/01-first-run.md): install, start a simulated tool, watch a host talk
   to it.
2. [Messages with `secs2`](tutorial/02-messages.md): items, messages, SML, the bytes.
3. [Talking HSMS with `hsms`](tutorial/03-talking-hsms.md): connect, send, receive, reply.
4. [A GEM host with `secs-gem`](tutorial/04-gem-host.md): reports, events, alarms, initialization.
5. [Requests and commands](tutorial/05-requests-and-commands.md): read values, set constants,
   remote commands, recipes.
6. [Testing your host with `secs-testkit`](tutorial/06-testing-your-host.md): scenarios and faults.
7. [SECS-I tools with `secs1`](tutorial/07-secs1-tools.md): RS-232, terminal servers, the
   same GEM host.

## How-to guides

- [Connect a real tool](how-to/connect-a-real-tool.md): what to get from the GEM manual, the
  network, probing, the first run against the tool.
- [Collect data](how-to/collect-data.md): reports and links, built-in reports, annotated
  reports, traces, spooling, ID formats.
- [Go to production](how-to/production.md): structuring the application, timers, logging,
  restarts.
- [Troubleshooting](how-to/troubleshooting.md): symptoms, causes and fixes, from the link up
  to GEM acknowledge codes.

## Concepts

- [Architecture](concepts/architecture.md): the layers, the crates, the path of a message,
  the async model, errors.
- [GEM behaviour](concepts/gem-behaviour.md): communication and control state,
  initialization, what the host answers by itself, stream 9, how real equipment differs.

## Reference

- [SECS-II encoding](reference/secs-ii-encoding.md): item headers, format codes, worked
  byte examples (SEMI E5 §6).
- [HSMS-SS](reference/hsms.md): frames, STypes, codes, timers, state tables (SEMI E37/E37.1).
- [SECS-I](reference/secs1.md): blocks, handshakes, contention, timers (SEMI E4).
- [GEM messages](reference/gem-messages.md): every message the host sends and handles, the
  data item formats, every acknowledge code.
- [testkit messages](reference/testkit-messages.md): every message the simulated equipment
  handles, its request and reply, and its conformance to the E5 definitions.

## Internals

- [`secs2`](internals/secs2.md): the item tree, the iterative decoder, the encoder, the SML
  parser and printer.
- [`hsms`](internals/hsms.md): the driver task, transactions, the select procedure, timers.
- [`secs1`](internals/secs1.md): the half-duplex line, block transfer, message assembly.
- [`secs-gem`](internals/gem.md): transports, the dispatcher, initialization, the report registry,
  typed messages.
- [`secs-testkit`](internals/testkit.md): the independent HSMS peer, the GEM model, scripts and
  faults, traces and spooling.

## The standards

| Standard | Title | Crate |
| -------- | ----- | ----- |
| SEMI E5 | SECS-II, message content | `secs2`, `secs_gem::messages` |
| SEMI E4 | SECS-I, message transfer over RS-232 | `secs1` |
| SEMI E37 / E37.1 | HSMS generic services / single session | `hsms` |
| SEMI E30 | GEM, the generic equipment model | `secs-gem`, `secs-testkit` |
