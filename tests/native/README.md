# Native contract tests

Blood runs these black-box tests against a real loopback emulator. The account
and authentication tests use separate homes, multiple worlds and a controlled
clock to check settings, history, sessions, device codes and download links.
Playback tests compare stream bytes with the sample files. The isolation test
runs concurrent requests against a faulted world while another world plays a
video. Precision tests check fractional deadlines and numeric fields on the wire.

Upload tests check binary content, interrupted writes and the file ID and offset
after a lost final reply. Transfer tests check completion against the file tree
and History. A loopback listener checks that the emulator never calls a callback
address during the test.

Fault tests check error replies, delays, cut streams and changed bytes. Hold
tests settle waiting requests by release, clear, reset or disconnect. Control
tests check the secret, the private state files and what logs and records hide.

CLI tests exercise the installed name, isolated cache files, port reuse and
request records. They also start commands with closed output and send 1,500
requests while the emulator's output goes unread.

Wire tests check resumable uploads on raw sockets. The same scenarios also run
against [`wire_fixture`](../wire_fixture/main.blood), a made-up program with one defect at a time. Each
defect has to fail its scenario with the expected message.

## Run

Use Blood 0.0.28 offline. Set exactly one absolute reference binary path:

```sh
cd tests/native
export PUTILATOR_WIRE_FIXTURE=/absolute/path/to/wire-fixture PUTEMU_WIRE_LEAK=1
(cd ../wire_fixture && blood build wire_fixture.main --release --offline --frozen -o "$PUTILATOR_WIRE_FIXTURE")
PUTILATOR=/absolute/path/to/putilator blood test --release --offline --frozen
PUTEMU=/absolute/path/to/putemu blood test --release --offline --frozen
```

The made-up program needs that build. `PUTEMU_WIRE_LEAK` marks the caller's
environment: a test checks that no started program sees it.

`blood check --offline --frozen` and `blood lint --frozen` are the other local
checks. Nothing is searched on `PATH`, built or downloaded.

## Supported subset

- Starts one binary with `--json --port 0 start` in a private temporary home
  (`HOME`, `XDG_CACHE_HOME`, `TMPDIR` only), reads the first JSON line, and
  accepts only a `http://127.0.0.1:<port>` start line with a token and a
  32-byte-or-longer control secret.
- Sends HTTP/1.1 requests over real loopback TCP sockets with `Connection:
  close`, parses status/headers/body, and reads a reply to EOF with a bounded
  deadline.
- Opens held connections without waiting for the reply, checks that no reply
  arrived yet, and finishes them later within a deadline.
- Calls `/_putemu/` controls for `fault`, `fault/release`, `reset`, `log` and
  reads `faults`/`released`/`start_from` with the standard JSON cursor.
- Two journeys:
  1. An interrupted resumable upload: create a 5-byte tus upload, set
     `uploads.append` `stop_upload_after: 2` for one request, observe the cut
     with no reply, read the accepted offset with an independent `HEAD`, resume
     from offset 2 to a completed file, check its name, parent, exact bytes and
     the final `HEAD`, and check a PATCH past the end gets `413`.
  2. A held write across reset: hold one `files.start-from.set` request, confirm
     the fault acted once with no times left and one waiting request, read
     `files.start-from` independently while it waits, confirm no reply/log entry
     yet, reset, expect the held request to receive `503` with JSON `status`
     `ERROR`, `PUTEMU_RESET` and `status_code` 503, confirm the new world has no
     fault/log/state from the old write, and write again.
- Bounded cleanup: each request/read/wait has a 10-second deadline, the child
  has a 30-second run budget, stop sends SIGTERM and waits 3 seconds before
  aborting (including when the wait fails), sockets are closed on every
  structured path, and the temporary directory is removed after the child is
  gone.

## Known blockers and gaps

- When reset and release arrive together, the scheduler decides their order.
  The tests force each order separately.
- Unknown paths are logged as sent. The record checks cover redaction of
  `oauth_token`, `access_token`, `Authorization` and the public share ID.
  Other names and path segments can appear in records.
- Black-box checks cannot establish constant-time secret comparison. A
  loopback listener alone cannot rule out outgoing connections elsewhere.
- The emulator does not model limits on repeated wrong passwords or codes.
- Account tokens have no expiry in the emulator. The tests cover revocation
  and reset.
- Whether a password reset ends other sessions is unverified against put.io.
- Guest access scopes and 401 replies remain assumed. The 48-hour link
  lifetime is a test fixture. Neither has been compared with put.io.
- The harness speaks a small hand-written HTTP subset. It does not implement
  `100-continue` request bodies, chunked request bodies, binary reply
  fixtures, redirects, or a general `World.begin(..., late)` body pump.
- A failed `assert` traps and skips `defer`, so journeys return data/errors
  and clean up before the test asserts. An unexpected trap inside the harness
  itself would still need the test runner or an external supervisor to kill a
  child that never reached cleanup.
- The two journeys use the sample world's video ID `1001` and folder `101`.
- It targets POSIX host layers (`SystemEnv`, `SystemFs`, `SystemStdio`,
  `SystemProcess`, `Clock.Live`, `Net.Live`) and uses SIGTERM; Windows process
  cleanup and non-loopback network behavior are not covered.
