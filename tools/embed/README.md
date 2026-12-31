# Asset generator

`main.blood` generates `app/assets.blood` from `assets/`, `situations/`, the
release version and pinned Unicode tables. It uses only Blood and its standard
library; Node.js is not needed.

From the repository root:

```sh
(cd tools/embed && blood run embed.main --release --offline --frozen -- 0.0.0)
```

`embed.main VERSION [ROOT [OUTPUT]]` defaults to version `0.0.0`, root `../..`
and output `ROOT/app/assets.blood`. Run the generator tests from `tools/embed`:

```sh
blood check --offline --frozen
blood lint --frozen
blood test --release --offline --frozen
```

## What it embeds

- The explicit asset list from the old `tools/embed.mjs`, in the same order,
  as lowercase hex blocks of 16,384 bytes. `counter.mp4` and `counter.srt` are
  in the list and provide the size and CRC constants.
- The explicit situations list from the old generator, in the same order,
  compacted with the same JSON value encoder and escaped as a Blood string.
  Unlisted files in `assets/` or `situations/` are ignored.
- `VERSION`, fixture sizes, and CRC-32 values from `std.hash.crc32` (the gzip
  polynomial, matching Node's `zlib.crc32`).
- `CASED` and `CASE_IGNORABLE` boundaries from `unicode.blood`.

Generated JSON string literals double `$` to `$$`, so dollar signs in a
situation cannot trigger Blood string interpolation.

## Unicode provenance

The two boundary arrays in `unicode.blood` were generated once from Node.js
v26.15.1 (Unicode 17.0, ICU 78.3) using the old `tools/embed.mjs` loop over
`/\p{Cased}/u` and `/\p{Case_Ignorable}/u` from U+0000 to U+10FFFF. They are
pinned in source so the Blood path never reads host Unicode data and stays
deterministic across machines.

Compared with the old `tools/embed.mjs`, all generated values, bytes, JSON,
CRCs and Unicode tables are identical. The only text difference is the header
comment naming `tools/embed/main.blood` instead of `tools/embed.mjs`.
