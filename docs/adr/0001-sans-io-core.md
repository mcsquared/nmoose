# 1. Sans-IO core

## Seen

Media systems usually have their own execution model: threads, an event loop,
or an async runtime. A library that brings a second execution model (worker
threads, locks that the vendor must take, callbacks from threads that the vendor
does not own) forces the vendor to reconcile the two models. In integrations,
much of the work and many of the bugs are in anticorruption-layer code. It also
makes testing harder.

## Decided

The core (`src/`) never spawns a thread or a task, never owns a runtime, never
sleeps or waits for anything outside itself, never reads the clock, and never
opens a socket. Every call into the core returns. This design is known as
sans-IO: the core is informed about events, determines the next action, and
leaves the execution to the owner of the I/O.

All code that has to run is located outside the core. The vendor owns the listener
and the runtime. Adapters translate between the core and its infrastructure, do
not make any decisions and do not duplicate any NMOS-specific behaviour or
invariants.

`adapters/axum` provides a `Router` to the vendor, and `adapters/reqwest` sends
requests to a registry, tells the registration the current time, and sleeps
until the next request is due.

The core gets its own vocabulary of `Request`, `Status` and `Answer` to avoid
coupling to a particular HTTP stack. Plus, the `NodeApi`'s `Status` reflects only
those variants relevant to NMOS.

## Cost

- The vendor is in charge of opening sockets, running listeners, and integrating
  them into their runtime model.
- Nothing that requires time to pass, for example a heartbeat, can happen in the
  core by itself. The owner of a runtime tells the core the current time, and
  asks it when something is due next.
- HTTP adapters need to implement a mapping between their and the core's notion
  of requests, statuses, and answers.

In the code: `Cargo.toml` (the core depends on `serde_json` and `uuid`
only), `adapters/`, `src/is04/node_api.rs`, `tests/e2e/node/src/main.rs`.
