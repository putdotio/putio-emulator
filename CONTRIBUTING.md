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

Run the gate before you open or update a pull request:

```sh
tools/verify.sh
```

CI runs only its parts `units` and `programs` on a pull request. The whole gate and
the macOS tests run before a release. To run them on a branch, for example after a
change for macOS or the comparison, start the
[Verify workflow](.github/workflows/verify.yml) there by hand.

To check one package, run the same three commands in its folder. For the asset generator:

```sh
(cd tools/embed && blood check --offline --frozen && blood lint --frozen && blood test --release --offline --frozen)
```

The tests of `tests/native` and `tools/compare/ask` start the local build, so they need
`PUTILATOR` as above. For one test against it:

```sh
(cd tests/native && PUTILATOR="$PWD/../../target/putilator" blood test --release --offline --frozen -k cli::prints_its_version)
```

`PUTILATOR` expects version `0.0.0` unless you set `PUTILATOR_VERSION`.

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

Agents release only when asked. To release everything since the last release, push a
release commit to `main`:

```sh
git switch main && git pull --ff-only
git commit --allow-empty -m "release: putio-emulator"
git push origin main
```

A pull request whose squash title starts with `release:` does the same. The
[release workflow](.github/workflows/release.yml) skips every other push. It runs the
whole gate and the tests of each archive on that commit, and publishes only if they pass.

[Wax](https://github.com/uinaf/wax) reads the titles of the merged pull requests
since the last release. They decide the version and become the public notes, so
write each one for a stranger:

| Title | Release |
| --- | --- |
| `feat: ...` | A new second number |
| `fix: ...` or `perf: ...` | A new third number |
| A `!` after any type, such as `feat!: ...` | Breaking: a new second number before 1.0.0, a new first number after it |
| Every other type | None |

Work on tools, tests and CI uses another type. Give a revert of a released
change a `fix:` title.

The workflow builds the archives, signs them and publishes a release here. Then it
publishes the same programs as [`@putdotio/emulator`](https://www.npmjs.com/package/@putdotio/emulator)
and updates the [formula](https://github.com/putdotio/homebrew-tap/blob/main/Formula/putio-emulator.rb).
It uses no stored key. [`wax.json`](wax.json) names the files and the package, and the
[put.io grants](https://github.com/putdotio/.github/blob/main/release/authority.json)
allow the release. Published files and tags never change.

If a run stops halfway, read [how to recover it](https://github.com/uinaf/wax/blob/main/docs/recovery.md)
before you run anything again. To take a bad version back, merge a `fix:`.

### Publish to npm by hand

Wax never repeats an upload to npm that may have started. It also stops each later npm
release until the `latest` version on npm is the previous release here. If the step
`Publish tested npm archive` failed, an npm maintainer publishes the file of that run:

1. Check that `npm view @putdotio/emulator versions` does not show the version, also
   after a few minutes. If it does, rerun the failed jobs and stop here.
2. Download the file. Use the attempt in which the job `package` ran:

   ```sh
   gh run download <run> -R putdotio/putio-emulator -n package-npm-<attempt> -D <folder>
   ```

3. Check that this repository signed it and that it has the version of the release:

   ```sh
   gh attestation verify <folder>/package.tgz -R putdotio/putio-emulator \
     --signer-workflow putdotio/putio-emulator/.github/workflows/release.yml
   tar -xOzf <folder>/package.tgz package/package.json
   ```

4. Publish it with two-factor authentication:

   ```sh
   npm publish <folder>/package.tgz --access public
   ```

That version has no provenance on npm, so its run stays red. After several missed
versions, publish only the newest release. GitHub keeps the file for 90 days.

## The npm package

[`npm/`](npm) holds `@putdotio/emulator`. It starts the program and calls the
[controls](docs/testing.md#start-a-putio-for-each-test). A change of a control changes this package too.
One package holds the programs of all three systems. This packs them from the
archives of a release and uses the package in an empty folder:

```sh
npm --prefix npm ci && npm --prefix npm run build
mkdir -p target
(cd tools/package/scan && blood build archive.main --release --offline --frozen -o ../../../target/archive)
PUTILATOR_ARCHIVE="$PWD/target/archive" node npm/pack/main.mjs <version> <folder>
```

## Sample files

The tests of `tools/clips` check the packet indexes.
[Regenerating the samples](tools/clips/README.md) requires `ffmpeg` and `ffprobe`.

## Pull requests

Follow the [template](.github/pull_request_template.md): state the outcome with
one visual aid, say how you checked it, and list what you did not check.

Use made-up names, files and tokens everywhere, including tests and screenshots.
