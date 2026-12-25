# Agent Guide

This repository is public. Setup and checks: [CONTRIBUTING.md](CONTRIBUTING.md).

- `cargo xtask verify` is the gate.
- Emulate only what a normal account sees through a put.io client: requests, replies and errors.
- Keep out backend code and how it works inside, admin and internal endpoints, real limits, abuse protection and payment rules. Use made-up numbers for limits.
- If you find put.io behavior that someone could abuse, leave it out of code, issues, commits and pull requests here. Report it privately, as the [security policy](https://github.com/putdotio/.github/blob/main/SECURITY.md) says.
- Keep out customer details, internal links, real tokens and the details of private repositories.
- `putemu` works offline. It never calls put.io or any other host.
- Cover only what put.io clients call. A request that `putemu` does not know fails loudly and names the missing part.
- Every answer has an entry in its [area](crates/putemu/src/area.rs). Mark it `Live` only when [`cargo xtask compare`](CONTRIBUTING.md#compare-with-putio) covers it.
- A difference that stays goes into `KNOWN` of its [comparison area](xtask/src/area.rs) with its reason.
