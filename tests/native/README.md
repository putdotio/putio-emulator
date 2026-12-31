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
requests while the emulator's output goes unread. On Linux, one test counts how
often an idle emulator wakes.

Output tests share a pipe, socket, terminal or file between the emulator and other
programs in a `bash` script. They fill it while nobody reads, count the log lines and
check that a large write after the emulator arrives whole. The terminal comes from
`script`.

Wire tests check resumable uploads on raw sockets. The same scenarios also run
against [`wire_fixture`](../wire_fixture/main.blood), a made-up program with one defect at a time. Each
defect has to fail its scenario with the expected message.

Update tests read the live updates as a client does. The order test draws random
steps for one world, such as a held write or a reset, and checks that the world
ends as a new one. It shrinks a failure and prints a token that replays it.
[`tear.blood`](tear.blood) lists its settings.

## Run

Use Blood 0.0.28 offline. Set the absolute path of the binary:

```sh
cd tests/native
export PUTILATOR_WIRE_FIXTURE=/absolute/path/to/wire-fixture PUTILATOR_WIRE_LEAK=1
(cd ../wire_fixture && blood build wire_fixture.main --release --offline --frozen -o "$PUTILATOR_WIRE_FIXTURE")
PUTILATOR=/absolute/path/to/putilator blood test --release --offline --frozen
```

The frozen 0.12.0 has the names of `putemu`. This script puts them into a copy of
the tests and runs that:

```sh
tests/native/frozen.sh /absolute/path/to/putemu
```

The made-up program needs that build. `PUTILATOR_WIRE_LEAK` marks the caller's
environment: a test checks that no started program sees it.

`blood check --offline --frozen` and `blood lint --frozen` are the other local
checks. Nothing is searched on `PATH`, built or downloaded.

## How the harness works

- Starts one binary with `--json --port 0 start` in a private temporary home
  (`HOME`, `XDG_CACHE_HOME`, `TMPDIR` only), reads the first JSON line, and
  accepts only a `http://127.0.0.1:<port>` start line with a token and a
  32-byte-or-longer control secret.
- Sends HTTP/1.1 requests over real loopback TCP sockets with `Connection:
  close` and reads each reply to EOF with a bounded deadline. A body that is
  not as long as its `Content-Length` fails the test, except after `HEAD`.
- Holds a reply open and finishes it later. A request body can wait for
  `100 Continue`, arrive in parts or use chunks.
- Reads replies that a fault cuts, stalls or loses from the raw socket.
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
- The harness follows no redirects, decodes no chunked replies and sends one
  request on each connection.
- A failed `assert` traps and skips `defer`, so scenarios return errors
  and clean up before the test asserts. An unexpected trap inside the harness
  itself would still need the test runner or an external supervisor to kill a
  child that never reached cleanup.
- It targets POSIX host layers (`SystemEnv`, `SystemFs`, `SystemStdio`,
  `SystemProcess`, `Clock.Live`, `Net.Live`) and uses SIGTERM; Windows process
  cleanup and non-loopback network behavior are not covered.
