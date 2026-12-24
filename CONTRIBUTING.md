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
cargo run -p putemu -- start
```

## Checks

Run the gate before you open or update a pull request. CI runs the same command:

```sh
cargo xtask verify
```

## Compare with put.io

A new or changed answer needs a question in
[`compare.rs`](xtask/src/compare.rs). This asks the live API and `putemu` the
same questions and lists every field that differs:

```sh
PUTIO_TEST_TOKEN=... cargo xtask compare
```

Use a test account. The command keeps copies of the sample files there, in a
folder named `putemu-fixture`, and changes nothing else. It stops when that
folder holds a file that it did not make. It never prints or stores a live
value.

A new question needs its request in `ALLOWED` in [`side.rs`](xtask/src/side.rs).
A sample file that you change or remove needs its old path and checksum in
`LEFTOVERS` in [`fixture.rs`](xtask/src/fixture.rs).

`cargo xtask clips` makes the sample files again. It needs `ffmpeg`.

## Pull requests

Follow the [template](.github/pull_request_template.md): state the outcome with
one visual aid, say how you checked it, and list what you did not check.

Use made-up names, files and tokens everywhere, including tests and screenshots.
