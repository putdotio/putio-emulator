# Sample clips

`main.blood` generates the sample video, audio tracks, still images and packet
indexes in `assets/`. It needs `ffmpeg` and `ffprobe` on `PATH`. The inputs are
synthetic. Different FFmpeg builds can produce different bytes.

From the repository root:

```sh
(cd tools/clips && blood run clips.main --release --offline --frozen)
```

That replaces the tracked files in `assets/`. To check regenerated streams
without changing tracked assets, run the packet tests in a temporary copy.
The tests read JSON numbers by value, so `2` and `2.0` compare equally.

```sh
(
    set -e
    scratch=$(mktemp -d "${TMPDIR:-/tmp}/putilator-clips.XXXXXX")
    trap 'rm -rf -- "$scratch"' EXIT
    mkdir -p "$scratch/tools/clips"
    cp tools/clips/*.blood "$scratch/tools/clips/"
    cd "$scratch/tools/clips"
    blood run clips.main --release --offline --frozen
    blood test --release --offline --frozen
)
```

`clips.main [OUTPUT]` defaults to `../../assets` and creates `OUTPUT` when it is
missing. It uses a private temporary directory under `TMPDIR` and removes it on
every structured exit.

## Checks

The tests need no `ffmpeg` or `ffprobe`. They check the tracked `assets/` indexes
and bytes, and exercise the playlist parser, packet parser and JSON renderer with
synthetic inputs:

```sh
(cd tools/clips && blood check --offline --frozen && blood lint --frozen && blood test --release --offline --frozen)
```

Run the tests from `tools/clips`, because they read `../../assets/`. Regenerating
the tracked assets is a separate command and is never run by the tests.
