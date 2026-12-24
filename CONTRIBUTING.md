# Contributing

## Setup

Install [rustup](https://rustup.rs/) and a native linker (macOS: Xcode Command
Line Tools, Ubuntu: `build-essential`, Windows: MSVC Build Tools). Then install
the [pinned toolchain](rust-toolchain.toml) from the repository root:

```sh
rustup toolchain install --no-self-update
```

## Run locally

```sh
cargo run -p putemu -- --version
```

## Checks

Run the gate before you open or update a pull request. CI runs the same command:

```sh
cargo xtask verify
```

## Pull requests

Follow the [template](.github/pull_request_template.md): state the outcome with
one visual aid, say how you checked it, and list what you did not check.

Use made-up names, files and tokens everywhere, including tests and screenshots.
