# Security Policy

## Project Status

`nmoose` is an early stage project, not production-ready and not audited for
security. Its NMOS coverage is incomplete, and its API changes at any time in
`0.x`. Use it in controlled development and test environments only, never on
untrusted networks as if it were a hardened NMOS implementation.

## Transport Security

Today, both the Node API and the registration use plain HTTP. There is no TLS
and no authorization yet.

HTTPS, as AMWA BCP-003-01 asks, is on the [Roadmap](README.md#roadmap).

## Reporting a Vulnerability

If you think you have found a security issue in `nmoose`:

1. Do not open a public issue with exploit details.
2. Use [GitHub's private vulnerability reporting](https://github.com/mcsquared/nmoose/security/advisories/new).
3. Write the report yourself, and verify the issue yourself. Reports generated
   by AI without your own verification will be rejected.

Please include:

- A description of the issue.
- Expected impact.
- Steps to reproduce, if practical.

What to expect:

- An assessment of whether the issue is in `nmoose`, in a dependency, or in a
  specification, and what will be done about it.
- A fix, best-effort, and credit in the advisory and the changelog if you
  want it.

This is coordinated disclosure: please keep the report private until a fix
is published or 90 days have passed, whichever comes first.

> There are no supported versions yet. Fixes are best-effort. This policy
> will be reconsidered once `nmoose` reaches v0.1.0, the first release meant
> to be used. Help getting there is welcome. See
> [CONTRIBUTING.md](CONTRIBUTING.md).

## Non-Security Issues

For ordinary bugs, design discussions, and feature requests, use the public
issue tracker or discussions page.
