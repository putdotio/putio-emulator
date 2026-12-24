# Agent Guide

This repository is public. Setup and checks: [CONTRIBUTING.md](CONTRIBUTING.md).

- `cargo xtask verify` is the gate.
- Keep out private repository content, customer details, internal links and real tokens. Describe put.io behavior in your own words.
- `putemu` works offline. It never calls put.io or any other host.
- Cover only what put.io clients call. A request that `putemu` does not know fails loudly and names the missing part.
