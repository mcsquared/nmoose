# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).
While the major version is 0, minor versions may contain breaking changes.
Entries name the crate they concern, where it is not the `nmoose` core.

## [Unreleased]

### Added

- The node resource carries `href`, the URL of the node's API
- The node resource carries `api`, the version and the endpoint of the node's API
- The node resource carries `services`, which the node schema requires. It is
  always empty, a vendor cannot name services yet.
- The Node API serves empty `/devices` and `/senders`. A vendor cannot describe
  devices or senders yet
- The Node API answers with `Access-Control-Allow-Origin: *`, so that a
  controller in a browser, served from elsewhere, may read it
- The node resource carries `label`, `description`, `tags`, `caps`, `clocks`
  and `interfaces`, which the node schema requires. They are always empty, a
  vendor cannot describe them yet
- The node resource carries `version`, the TAI time at which the node was made
- A registration that the registry answers with 200 deletes the previous
  record of the node, and registers the node again
- A node that is registered sends a heartbeat every 5 seconds
- A node registers again when the registry answers a heartbeat with 404
- `nmoose-reqwest`: a POST without a body says `Content-Length: 0`
- A node that shuts down removes itself from the registry with a DELETE,
  which it attempts once. An adapter tells the registration with
  `Registration::shut_down`
- `nmoose-reqwest`: `Shutdown` says when a node shuts down, and how long it
  may take to end its conversation with the registry

### Changed

- `Node::new` takes the `Endpoint` at which the node's API is reached
- `Node::new` takes the `TaiTime` at which the node was made. `TaiTime::new`
  refuses nanoseconds that make a second or more
- `Endpoint::http` takes a `Port` instead of a number. `Port::new` refuses 0
- `Endpoint::http` takes a `Host` instead of a text. `Host::new` refuses a
  text that is not a host name, an IPv4 address or an IPv6 address. A host
  name is read according to RFC 1123, and refused when its last label is a
  number, such as `0x10` or `node.123`. A host name is kept in lowercase
- An IPv6 host is given without brackets, as `std::net` takes it
- A registration that the registry answers with a 4xx is not retried
- An adapter tells the `Request` what came back, and no longer the
  `Registration`: `Request::answered` and `Request::unanswered` take the
  request by value and the registration that handed it out.
  `Registration::answered` and `Registration::unanswered` are removed
- `Request::body` returns an `Option`, as a request may have no body. An
  adapter sends the content type with a body only
- `Method` has a `Delete`. An adapter that matches a `Method` needs an arm
  for it
- A registration that the registry accepted no longer ends with
  `NextRequest::Never`, as heartbeats follow
- An adapter sets `Content-Length: 0` on a POST whose `Request::body` is
  `None`
- `nmoose-reqwest`: `ReqwestRegistration::run` is now `run_until`, and takes
  a `Shutdown`. It no longer returns once the node is registered, but once
  the node has shut down. A node that never shuts down passes
  `Shutdown::never()`

## [0.0.1] - 2026-12-24

The walking skeleton: the smallest node that passes IS-04-01 `test_04` of
AMWA's `nmos-testing`, with the build, the adapters and the end-to-end
harness around it.

### Added

- IS-04 v1.3 registration of the node at an explicitly given registry, retried
  every second until the registry answers 201
- IS-04 v1.3 Node API serving `/x-nmos/node/v1.3/` and `/self`
- `nmoose-axum`: the Node API as an axum `Router`
- `nmoose-reqwest`: the registration carried by a `reqwest::Client`
- `cargo e2e`: acceptance tests against AMWA's `nmos-testing`, passing IS-04-01 `test_04`

[Unreleased]: https://github.com/mcsquared/nmoose/compare/v0.0.1...HEAD
[0.0.1]: https://github.com/mcsquared/nmoose/releases/tag/v0.0.1
