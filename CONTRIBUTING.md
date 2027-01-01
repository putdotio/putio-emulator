# Contributing

## Setup

Install Git and the [Blood release](https://github.com/anomalyco/blood/releases) that
[`app/package.blood`](app/package.blood) names as `toolchain`. The full verification
suite also needs [Node.js](https://nodejs.org/). Linux builds need Clang and LLD. On
Apple silicon use macOS 26 or newer and the Xcode Command Line Tools.
[`package.sh`](tools/package/package.sh) refuses a compiler that is too old.
From the repository root, fetch the packages in the lockfiles of [the app](app/package.lock) and of
[the comparison](tools/compare/ask/package.lock):

```sh
(cd app && blood pkg fetch)
(cd tools/compare/ask && blood pkg fetch)
git diff --exit-code -- app/package.lock tools/compare/ask/package.lock
```

## Run locally

```sh
(cd tools/embed && blood run embed.main --release --offline --frozen)
mkdir -p target
(cd app && blood build putilator.main --release --frozen --offline -o ../target/putilator)
target/putilator start
```

## Checks

For a quick check without Node, build locally as above and run the
[native contracts](tests/native/README.md) against the resulting binary:

```sh
export PUTILATOR="$PWD/target/putilator" PUTILATOR_WIRE_FIXTURE="$PWD/target/wire-fixture" PUTILATOR_WIRE_LEAK=1
(cd tests/wire_fixture && blood build wire_fixture.main --release --offline --frozen -o "$PUTILATOR_WIRE_FIXTURE")
(cd tests/native && blood test --release --offline --frozen)
```

The [loopback benchmark](tools/bench/README.md) measures startup, world controls
and playback. It checks response bytes before reporting timings.

Run the gate before you open or update a pull request. CI runs the same command:

```sh
tools/verify.sh
```

For a focused check against the local build:

```sh
(cd tests/native && PUTILATOR="$PWD/../../target/putilator" blood test --release --offline --frozen -k cli::prints_its_version)
```

`PUTILATOR` expects version `0.0.0` unless you set `PUTILATOR_VERSION`.
To compare with the frozen 0.12.0, which has the old names, run
`tests/native/frozen.sh /absolute/path/to/putemu`.

To check that the tests catch specific regressions, run this after the gate:

```sh
(cd tests/mutations && blood run mutations.main --release --offline --frozen)
```

It builds temporary copies offline. It checks a clean build before
and after introducing one defect at a time. A build failure does not count
as detecting a regression.

## Compare with put.io

The [offline comparison](tools/compare/README.md) checks saved replies.
Run its synthetic example without an account:

```sh
(cd tools/compare && blood run compare.main --release --offline -- examples/live.json examples/putilator.json)
```

`putilator operations` reports the basis for each answer. `Live` records a
previous comparison with put.io. `Documented` follows the API documentation.
`Assumed` means a client needs an answer we have yet to verify. Passing a
client test or matching an older emulator cannot promote an assumption.
Every changed `Live` answer needs independent evidence for its questions.
Keep exclusions and known differences with their reasons in the
[comparison tables](tools/compare/tables.blood). Never commit account data.

Only the [separate operator command](tools/compare/README.md#compare-with-putio)
contacts put.io. It changes a test account. The gate uses local emulators and
a fake transport, and the emulator itself always runs offline.

## Releases

Automatic releases are paused. The
title of the pull request decides the version and becomes a line of the public
notes, so write it for a stranger:

| Title | Release |
| --- | --- |
| `feat: ...` | A new second number |
| `fix: ...` | A new third number |
| A `!` after any type, such as `feat!: ...` | Breaking: a new second number before 1.0.0, a new first number after it |
| Every other type, or the scope `deps` | None |

Work on tools, tests and CI uses another type. Give a revert of a released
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
    change of tooling alone makes no version.
4. Set the variable to `on` and run the workflow again.

## The npm package

[`npm/`](npm) holds `@putdotio/emulator`. It starts the program and calls the
[controls](README.md#use-it-in-tests). A change of a control changes this package too.
This packs the archives of a release and uses the packages in an empty folder:

```sh
npm --prefix npm ci && npm --prefix npm run build
mkdir -p target
(cd tools/package/scan && blood build archive.main --release --offline --frozen -o ../../../target/archive)
PUTILATOR_ARCHIVE="$PWD/target/archive" node npm/pack/main.mjs <version> <folder>
```

## Sample files

Run `(cd tools/clips && blood test --release --offline --frozen)` to check the
packet indexes. [Regenerating the samples](tools/clips/README.md) requires
`ffmpeg` and `ffprobe`.

## Pull requests

Follow the [template](.github/pull_request_template.md): state the outcome with
one visual aid, say how you checked it, and list what you did not check.

Use made-up names, files and tokens everywhere, including tests and screenshots.
