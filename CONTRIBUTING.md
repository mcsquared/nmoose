# Contributing to nmoose

Thank you for your interest. These are the guidelines for contributing to
nmoose.

Read [README.md](README.md) first.

## Where to start

Work is tracked as [issues](https://github.com/mcsquared/nmoose/issues), of
three kinds:

- **Slice**: a behaviour the node lacks, observable by a registry, a
  controller, or the vendor's own code.
- **Bug**: the node does something the specification does not allow.
- **Tooling**: something around the node is off: the build, CI, the e2e
  harness, the docs, or a dependency.

Everything that is not yet work goes to
[Discussions](https://github.com/mcsquared/nmoose/discussions): how to use
nmoose, how a specification is to be read, or how something should be
designed.

## How a change is made

nmoose grows in slices. A slice is a thin feature that reaches from the wire
down to the core. It begins with the test that shows the behaviour is missing,
and ends when that test passes. One slice is one issue and usually one pull
request.

Work on a slice proceeds outside-in:

1. Choose one behaviour the node lacks, and start from whoever observes it:
   the requests a registry receives, what a controller sends and expects
   back, or what the vendor's code does and sees, such as a receiver
   configured by hand rather than through NMOS. The Node API's answers
   follow from what the registry received.
2. Show that the behaviour is missing: Add an nmos-testing test in `cargo e2e`
   where one fits, otherwise write a scenario test against the fake registry
   (`tests/registration.rs`), or a test of what the vendor's code sees. An
   nmos-testing test begins as pending, see below.
3. Add the smallest types and methods that make the test pass, with unit and
   integration tests to pin down their specific behaviour too.
4. Refactor where duplication emerges or code becomes unwieldy.
5. Update the docs as needed. If a change touches fundamental design decisions,
   it is written down in an ADR (Architecture Decision Record) in
   [docs/adr](docs/adr/).

`cargo e2e` knows two kinds of acceptance tests, listed in
`tests/e2e/src/main.rs`. A passing test has to pass. A pending test is
expected to fail, with the detail it fails with today:
`AcceptanceTest::pending` names the beginning of it. Failing in any other
way fails the run, and so does passing. A slice is done when its pending
test passes, and the same pull request promotes it to
`AcceptanceTest::passing`. Only the test of the milestone and the tests of
the next slices are pending: the list is not a backlog.

This is the process Freeman and Pryce describe in *Growing Object-Oriented
Software, Guided by Tests* (2010): a walking skeleton first, the thinnest
end-to-end slice with the build, deployment and acceptance test around it,
then features grown outside-in from an acceptance test that fails. The tests
are a design tool here. The acceptance test decides where a behaviour is
observed, and the unit tests decide what the objects are and how they talk
to each other.

Within a slice, each commit is one change. Where the code is not ready for
the behaviour, first make the change easy, then make the easy change (Kent
Beck): one or more `refactor:` commits prepare the ground without changing
behaviour, and then one `feat:` commit adds it. A preparatory refactoring
needs no issue of its own. It belongs to the slice it prepares, and the pull
request says so.

A commit is small enough that one person can read and explain it in one
sitting.

## Design guidelines

Think in terms of collaboration, behaviour and responsibilities first, and in
terms of representation last: nobody asks the registration which phase it is
in; it is asked what is due next. What is likely to change stays hidden
(Parnas, "On the Criteria To Be Used in Decomposing Systems into Modules",
1972), behind a module or a type's `impl`, so that a change of representation
goes unnoticed by the neighbours. This stops at the adapter and vendor
boundaries, where a `NextRequest` is matched exhaustively.

Where the code does what a specification says, quote the sentence verbatim and
link its section, pinned to a release, as in
`https://specs.amwa.tv/is-04/v1.3.3/Behaviour%20-%20Registration/#heartbeating`.
Where the code does less, or something else, say so next to the quote. Quotes
are © AMWA under CC BY-ND 4.0, see [README.md](README.md#affiliation).

## Commit messages

Commits follow [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/).

Commits start with a lowercase letter and without a trailing period, e.g.
`feat: add backoff to node registration retries`. Proper nouns and identifiers
keep their casing (`fix: handle trailing slashes in NodeApi`). Full sentences
belong in the body.

The types in use are `feat` for behaviour, `fix` for a bug, `refactor` for a
change without a change in behaviour, `test` and `docs` for those alone, and
`chore` for tooling, with a scope where it helps, e.g. `chore(deps)` and
`chore(ci)` as Dependabot writes them.

## Developer Certificate of Origin

Every commit is signed off under the [Developer Certificate of Origin](https://developercertificate.org).
A sign-off confirms that a contributor is allowed to submit the change under
the licenses of `nmoose`.

How to sign off your commits:
```sh
git commit -s
```

How to retrospectively sign off your commits:
```sh
git commit --amend -s # to sign-off the most recent commit
git rebase --signoff main # for multiple commits
```

Commits and sign-off have to be made under the submitting developer's name
and a matching email address. Only developers sign off, tools or AI must
not add a sign-off.

## AI tools

Every line in this project is written by a human, or read and understood by
one before it is submitted. The tools you use to get there are your choice.
What you sign off on under the DCO, you can explain and defend in review.

The first walking skeleton grew out of several agentic coding runs that
explored behavioural designs for an NMOS node, many of them discarded. What
remains is a distilled version of hand-written and AI-proposed code,
refactored repeatedly by hand, and reviewed line by line under the same
standard.

## Before you open a pull request

```bash
cargo fmt --all
cargo clippy --workspace --all-targets --all-features -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --all-features
cargo test --workspace --all-features
cargo deny --workspace --all-features check
cargo e2e    # needs a running Docker daemon
```

In the pull request, state which behaviour changed, which tests show it, and what
is still open. For a chore or a refactoring, say that no behaviour changed, and
what changed instead.

## Conduct

Please follow the [Code of Conduct](CODE_OF_CONDUCT.md).

