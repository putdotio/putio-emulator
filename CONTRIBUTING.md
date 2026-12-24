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

A new or changed `Live` answer needs a question in its
[comparison area](xtask/src/area.rs). This asks the live API and `putemu` the
same questions and lists every field that differs. Build first, so no build
script can read the token:

```sh
cargo build --package xtask
PUTIO_TEST_TOKEN=... target/debug/xtask compare
```

With `CARGO_TARGET_DIR`, the program is in that folder.

Use a test account. The command keeps copies of the sample files there, in a
folder named `putemu-fixture`, and changes nothing else. It stops when that
folder holds a file that it did not make. It never prints or stores a live
value.

A new question needs its request in `ALLOWED` of its area, with the files that
the request changes. The command refuses to change a file that is not below its
own folder.
An option of a `Live` answer needs a question too, or its reason in `NOT_SENT`.
The command prints that list.
After you change or remove a sample file, the command stops at the old one.
Move it out of the folder by hand, then run the command again.

## Check the web apps

These need a checkout of the web repository with its dependencies installed.
The first runs its browser tests on `putemu` and stops every request to another
host. For the web app it also builds the commits before and after a real bug fix.
The test has to fail on the first and pass on the second. The other command
builds two commits and compares the production files:

```sh
cargo xtask e2e --web <checkout>
cargo xtask web-files --web <checkout> --before origin/main tv
```

## Sample files

`cargo xtask clips` makes the sample files again. It needs `ffmpeg`.

## Pull requests

Follow the [template](.github/pull_request_template.md): state the outcome with
one visual aid, say how you checked it, and list what you did not check.

Use made-up names, files and tokens everywhere, including tests and screenshots.
