# bench

Small offline benchmark for the launch/world lifecycle and ranged playback
against a full sample download. It uses loopback `curl` only, validates bytes
against `assets/counter.mp4`, and prints raw TSV. It is advisory: it fails only
on validation errors, not on timing, and is not part of `tools/verify.sh`.

## Run

```sh
tools/bench/bench.sh /path/to/putilator
CONTROLS=/_putemu tools/bench/bench.sh /path/to/putemu # The frozen 0.12.0
```

Each workload runs a fixed 10 samples. The script creates one private temporary
directory under `TMPDIR`, with private `HOME`, `XDG_CACHE_HOME` and `TMPDIR` for
each emulator, and removes it on exit. It never writes to the binary's directory
or the repository.

## Workloads

All requests use `curl -q --globoff --noproxy '*'` and accept only
`http://127.0.0.1:<numeric port>` origins. Media must share the start origin;
a created world must have a different origin.

| Workload | Request and validation |
| --- | --- |
| `launch_cold` | Fresh private state directories: spawn to complete first JSON line, then `GET /v2/files/list` returns 200. |
| `launch_warm` | Same launch in one private directory reused after a clean start/stop. |
| `world_create` | `POST /_putilator/world`; child origin differs, child media shares child origin, child `GET /v2/files/list` returns 200. |
| `world_reset` | Set config `theme` to `dark`, verify it persisted with `GET /v2/config`, then `POST /_putilator/reset`; verify `done` and that `theme` is gone afterward. |
| `world_close` | `POST /_putilator/close` on the child; after the last cycle the port must refuse connections (bounded check). |
| `full_download` | `GET` the start line's media URL with no `Range`; expect 200, 525,952 bytes, and bytes equal to `assets/counter.mp4`. |
| `range_1b` | Same media URL, `Range: bytes=262144-262144`; expect 206, 1 byte, matching `Content-Range`, and the exact asset slice. |
| `range_4k` | Same media URL, `Range: bytes=0-4095`; expect 206, 4,096 bytes, matching `Content-Range`, and the exact slice. |
| `range_64k` | Same media URL, `Range: bytes=131072-196607`; expect 206, 65,536 bytes, matching `Content-Range`, and the exact slice. |
| `range_suffix_4k` | Same media URL, `Range: bytes=-4096`; expect 206, 4,096 bytes at offset 521,856, matching `Content-Range`, and the exact slice. |

Playback validation runs before timing and also warms the request. Timed
playback requests check status and byte count. Lifecycle calls are timed first,
then validated outside the recorded time.

## Output and timing

Output is raw TSV with `workload`, `total_ms` (`curl %{time_total}`) and
`first_ms` (`curl %{time_starttransfer}`), one row per sample. Requests are
serial with no keep-alive; timed bodies go to `/dev/null`.

Launch timing uses GNU `date +%s%N`, falling back to Perl `Time::HiRes`; it fails
rather than using a coarse clock. Readiness polls every 1 ms.

## Limits

Cold launch means fresh state directories, not a cold kernel page cache. The
sample is 525,952 bytes, too small to isolate large-file copy costs. Uploads,
concurrency, idle connections, updates, CPU and memory are not covered, and
controls are timed over HTTP rather than through the CLI wrappers.
