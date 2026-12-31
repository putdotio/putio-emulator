# Wire tests

These tests check resumable uploads from outside: they start a built program and
talk to it over `127.0.0.1`. They need Node.js 24 or newer and no packages.

Name the program with `PUTEMU` or `PUTILATOR`, as an absolute path. Without one
the run fails. It never builds a program or looks for one:

```sh
PUTEMU=/path/to/putemu node --test tests/wire/tus.test.mjs
```

The program has to accept `--json --port 0 start`. Each scenario gets new
processes with an empty environment and a cache of their own.

Check the tests themselves after a change. This runs a made-up program with one
defect at a time, and each defect has to fail its scenario:

```sh
node --test tests/wire/self.test.mjs
```

To test the actual implementation, run `(cd tools/embed && blood run embed.main --release --offline --frozen)`, fetch the locked
dependencies with `blood pkg fetch` in `app`, then run `node tests/wire/mutations.mjs`
from the repository root. It builds disposable copies with incorrect offsets,
duplicate files and a changed byte. Each must fail its specific assertion.

| File | What it holds |
| --- | --- |
| `scenarios.mjs` | What a client sees |
| `program.mjs` | Starts and ends the program |
| `wire.mjs` | The HTTP client |
| `fixture.mjs` | The made-up program |
