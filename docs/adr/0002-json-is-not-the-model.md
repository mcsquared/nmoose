# 2. JSON is not the model

## Seen

The JSON schemas of NMOS resources define many, often nested fields that
refer to quite different concepts. The `version` field relates to time.
Transport and interface bindings refer to RTP and to the legs of SMPTE ST
2022-7. Plus, fields relate to each other, within a resource and across
resources: a sender can carry a flow of its own device only, a source is
clocked by a clock of its own node.

A JSON schema validates one document at one instant. It says nothing about
what a running node has to keep over time, e.g. that:
- a version moves on when, and only when, something has actually changed.
- the flow a sender refers to still exists.
- resources are registered in the order their cross-references require.
- a 200 on the first registration means a stale record, not success.

Treating resources as raw JSON data bags leaves these invariants to whoever
fills in the fields. Every vendor keeps them, and needs to keep up again and
again with every change of the spec, while the library itself does not need
to change at all.

## Decided

JSON is the wire format. The core reads and writes it at its own edge and
adapters carry it as it is, without looking inside.

Within the core, resources are modelled by distinct types. There are types
for what resources share, like an id or a version, and types for where they
differ, like transport, clocking, or format. The types also encode how
resources relate to each other, like a sender and its flow. Each invariant
has a clear owner, so a value that breaks it cannot be made in the first
place, e.g. a sender only takes a flow of its own device. At the edge, each
type contributes its part to the projected JSON resource.

The library keeps the invariants and tests them, so that vendors do not
have to. When the spec changes, the library changes, and a vendor updates
it.

## Cost

- More distinct types, and in that, a broader vendor surface.
- A vendor can only describe what the library has types for. A transport,
  a format, or a field with rules attached has to be added to the library
  first. For purely descriptive fields, such as custom fields of a
  vendor's, an opening may be considered. Where NMOS defines invariants or
  behaviour, there is none.
- A new spec version, or a new field in a schema, is a change to types and
  their rules. There is no schema-driven shortcut.

In the code: `src/node.rs` (`Node::json`, the only projection today),
`src/is04/registration.rs` (`Request::register`), `src/is04/node_api.rs`
(`Answer::json`).
