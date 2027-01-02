# nmoose

[![build](https://github.com/mcsquared/nmoose/actions/workflows/build.yml/badge.svg?branch=main)](https://github.com/mcsquared/nmoose/actions/workflows/build.yml)
[![e2e](https://github.com/mcsquared/nmoose/actions/workflows/e2e.yml/badge.svg?branch=main)](https://github.com/mcsquared/nmoose/actions/workflows/e2e.yml)

An NMOS (Networked Media Open Specifications) library in Rust to let media
systems participate as nodes in NMOS-enabled environments.

Vendors describe their media systems to a `Node` in NMOS and broadcast terms.
The library keeps the spec details hidden: resource versions, the order of
registration requests, and Node API responses. Today, the spec is
[AMWA IS-04 v1.3](https://specs.amwa.tv/is-04/v1.3.3/), Discovery and
Registration, over HTTP.

nmoose is a walking skeleton: the node registers itself with a registry and
serves `/self` and two empty lists, `/devices` and `/senders`, nothing else
yet. It is not ready for production. See [Status](#status) for what is there,
and [Roadmap](#roadmap) for what comes next.

```rust no_run
use std::env;
use std::time::Duration;

use reqwest::Client;
use uuid::Uuid;

use nmoose::is04::{
    node_api::NodeApi,
    registration::Registration,
};
use nmoose::{Endpoint, Host, Node, NodeId, Port, TaiTime};
use nmoose_reqwest::{ReqwestRegistration, Shutdown};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let host = Host::new(&env::var("NMOOSE_HOST")?)?;
    let port: u16 = env::var("NMOOSE_PORT")?.parse()?;
    let registry = Endpoint::http(
        Host::new(&env::var("NMOOSE_REGISTRY_HOST")?)?,
        Port::new(env::var("NMOOSE_REGISTRY_PORT")?.parse()?)?,
    );

    // A node. A real one would keep its id across restarts;
    // new_v4() is for this example only. The endpoint is where
    // registries and controllers reach the node's API. The time
    // is when the node was made, in TAI. A real one would read
    // a clock; 0 is for this example only.
    let node = Node::new(
        NodeId::from(Uuid::new_v4()),
        Endpoint::http(host, Port::new(port)?),
        TaiTime::new(0, 0)?,
    );

    // A node's registration
    let registration = Registration::new(&node, registry);

    // A node's API
    let node_api = NodeApi::new(node);

    // The node's registration carried by the ReqwestRegistration adapter.
    // On Ctrl-C, the node has 4 seconds to remove itself from the registry.
    let client = Client::builder().timeout(Duration::from_secs(2)).build()?;
    let registration_adapter = ReqwestRegistration::new(client, registration);
    let shutdown = Shutdown::on(ctrl_c(), Duration::from_secs(4));
    let registration_run = tokio::spawn(registration_adapter.run_until(shutdown));

    // The node's API served by the axum adapter, until Ctrl-C
    let listener = tokio::net::TcpListener::bind(("0.0.0.0", port)).await?;
    axum::serve(listener, nmoose_axum::router(node_api))
        .with_graceful_shutdown(ctrl_c())
        .await?;

    // The node is removed from the registry, or its 4 seconds are over
    registration_run.await?;

    Ok(())
}

async fn ctrl_c() {
    tokio::signal::ctrl_c()
        .await
        .expect("Ctrl-C can be listened for");
}
```

> **This library currently targets only node implementations**.
> Registries and controller implementations are out of scope. This follows from
> the project's outside-in approach: it begins with what can be observed on the
> wire, a node talking to a registry.

## Getting started

The example above is a complete node. To build one of your own, add the
crates and what they need:

```toml
[dependencies]
nmoose = { git = "https://github.com/mcsquared/nmoose" }
nmoose-axum = { git = "https://github.com/mcsquared/nmoose" }
nmoose-reqwest = { git = "https://github.com/mcsquared/nmoose" }
reqwest = { version = "0.13", default-features = false }
tokio = { version = "1", features = ["macros", "net", "rt-multi-thread", "signal"] }
uuid = { version = "1", features = ["v4"] }
```

Then tell the node at which host and port it is reached and where its
registry is, and run it:

```sh
NMOOSE_HOST=node.example NMOOSE_PORT=8080 \
NMOOSE_REGISTRY_HOST=registry.example NMOOSE_REGISTRY_PORT=8010 \
cargo run
```

nmoose builds with Rust 1.89 or newer.

### Testing

All tests of the core, the adapters and the e2e harness itself:

```sh
cargo test --workspace
```

The end-to-end acceptance tests against
[`nmos-testing`](https://github.com/AMWA-TV/nmos-testing) of the Advanced
Media Workflow Association, Inc. (AMWA):

```sh
cargo e2e
```

It builds the node into a container and has the tool test it. It needs Docker,
and pulls the `nmos-testing` image on first use. A test reported as `pending`
is expected to fail until its slice is done, see
[CONTRIBUTING.md](CONTRIBUTING.md#how-a-change-is-made).

`nmos-testing` fetches the specifications when it starts. `cargo e2e` keeps
them in the Docker volume `nmoose-e2e-spec-cache`, which stays after the run.
`docker volume rm nmoose-e2e-spec-cache` removes it.

## Status

nmoose is a walking skeleton in the sense of Freeman and Pryce's *Growing
Object-Oriented Software, Guided by Tests*: the smallest node that passes
`test_04`, `test_05`, `test_20`, and `test_21` of AMWA's `nmos-testing`. The
node registers itself with a registry, keeps asking until the registry accepts
or refuses it, sends a heartbeat every 5 seconds once it is registered,
registers again when the registry has lost it, and removes itself from the
registry when it shuts down. It serves `/self` on the Node API, which
`nmos-testing` compares with what the node registered.
The feature set is small, but the end-to-end harness around it will test every
slice that follows.

> nmoose is **work in progress**, not ready for production. A node does not
> back off yet when the registry fails. That is on the [Roadmap](#roadmap).

## Roadmap

nmoose grows in slices: thin features that reach from the wire down to the
core, each beginning with a test. Open slices are tracked as issues, the
next ones under the
[v0.1.0 milestone](https://github.com/mcsquared/nmoose/milestone/1), a node
that a real registry accepts and keeps. Next are the mechanisms
of IS-04 that a registry or a controller can observe: backoff instead of the
fixed pause, HTTPS, and the other resources in the order IS-04 prescribes.
DNS-SD discovery, IS-05, and C bindings follow.

Descriptive fields that no mechanism depends on are deferred until a test asks
for them, or until an extension point lets vendors supply them. Until then,
nmoose nodes deliberately carry few fields.

## On the design

The design is built around a sans-IO core. This keeps the core light on
dependencies, makes infrastructure swappable, and keeps NMOS decisions
confined to the core. HTTP is done by adapters that only translate between
the infrastructure and the core. Vendors can use the ones for `reqwest` and
`axum`, or write their own for the HTTP stack and runtime they already have.

JSON is the wire, not the model. A vendor tells the `Node` what its media
system has, in types that hold NMOS's rules and relations; on this skeleton,
that is an id, the endpoint of its Node API and the time it was made. The JSON on the wire is
projected from those types at the edge.

Fundamental decisions like these are written down as Architecture Decision
Records in [docs/adr](docs/adr/): what was seen, what was decided, and what it
costs. See [ADR 0001](docs/adr/0001-sans-io-core.md) for the sans-IO core,
[ADR 0002](docs/adr/0002-json-is-not-the-model.md) for JSON as the wire, and
[CONTRIBUTING.md](CONTRIBUTING.md#how-a-change-is-made) for how a slice is
built, outside-in, and where that process comes from.

## Licensing

This project is dual-licensed under your choice of:

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT License ([LICENSE-MIT](LICENSE-MIT))

You may use this software under the terms of either license.

If you choose the Apache License, Version 2.0, the [NOTICE](./NOTICE) file
applies as described in that license.

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in the work by you, as defined in the Apache-2.0 license, shall be
dual licensed as above, without any additional terms or conditions.

## Affiliation

nmoose is an independent project. It is not affiliated with, endorsed by, or
sponsored by the Advanced Media Workflow Association, Inc. (AMWA), which
publishes the NMOS specifications. Their names are used only to refer to
them. All trademarks belong to their respective owners.

Sentences quoted from the specifications are © AMWA, published under
CC BY-ND 4.0, quoted verbatim, and their source is stated.
