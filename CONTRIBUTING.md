# Contributing

## Setup

Install [rustup](https://rustup.rs/), a native linker (macOS: Xcode Command
Line Tools, Ubuntu: `build-essential`, Windows: MSVC Build Tools) and
[Node.js](https://nodejs.org/) 24 or newer. Then install the
[pinned toolchain](rust-toolchain.toml) from the repository root:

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
read -rs PUTIO_TEST_TOKEN && export PUTIO_TEST_TOKEN
target/debug/xtask compare
```

Paste the token after the second line, so it stays out of the history of your shell.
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

## Releases

A merge into `main` that changes the program releases it through Homebrew. The
title of the pull request decides the version and becomes a line of the public
notes, so write it for a stranger:

| Title | Release |
| --- | --- |
| `feat: ...` | A new second number |
| `fix: ...` | A new third number |
| A `!` after any type, such as `feat!: ...` | Breaking: a new second number before 1.0.0, a new first number after it |
| Every other type, or the scope `deps` | None |

Work on `xtask`, tests and CI uses another type. Give a revert of a released
change a `fix:` title. Numbers such as `(#12)` are cut. A title with a link, a
mention or the name of a put.io repository that is not public stays out of the
notes, and still counts for the version.

To rehearse a release without publishing, run the
[workflow](.github/workflows/release.yml) on your branch:

```sh
gh workflow run release.yml --ref <branch>
```

The repository variable `PUTEMU_RELEASES` turns releases on with `on`. A run
that stopped halfway continues when you run its failed jobs again.

To take a bad version back:

1. Set `PUTEMU_RELEASES` to `off`.
2. Put the formula of the version before back in the tap. Without one, delete
   the formula.
3. Merge the fix and run the workflow on `main`. Its `plan` job must print a new
   version. Without one, the next release run puts the bad formula back. A
   change of `Cargo.lock` alone makes no version.
4. Set the variable to `on` and run the workflow again.

## The npm package

[`npm/`](npm) holds `@putdotio/emulator`. It starts the program and calls the
[controls](README.md#use-it-in-tests). A change of a control changes this package too.
This packs the archives of a release and uses the packages in an empty folder:

```sh
npm --prefix npm ci && npm --prefix npm run build
cargo xtask release npm <version> <folder>
```

## Sample files

`cargo xtask clips` makes the sample video again. It needs `ffmpeg`.

## Pull requests

Follow the [template](.github/pull_request_template.md): state the outcome with
one visual aid, say how you checked it, and list what you did not check.

Use made-up names, files and tokens everywhere, including tests and screenshots.
