## What behaviour changed

<!-- In the words a registry or a controller would use. Link the issue, if there is one.
     For a chore or a refactoring: none, and what changed instead. -->

## Which tests show it

<!-- The nmos-testing test, the transcript against the fake registry, or the unit tests. -->

## What is still open

<!-- What this pull request deliberately leaves out, and why. -->

## Checklist

- [ ] `cargo fmt --all`
- [ ] `cargo clippy --workspace --all-targets --all-features -- -D warnings`
- [ ] `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --all-features`
- [ ] `cargo test --workspace --all-features`
- [ ] `cargo deny --workspace --all-features check`
- [ ] `cargo e2e`
- [ ] `CHANGELOG.md` has an entry under Unreleased, if a vendor would notice the change
- [ ] Commits are signed off under the DCO, by the developer, see `CONTRIBUTING.md`
