# Asset generator

`main.blood` generates `app/assets.blood` from `assets/`, `situations/`, the
release version and pinned Unicode tables. It needs only Blood.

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

- The assets and situations that `main.blood` lists, in that order. It ignores
  every other file in `assets/` and `situations/`.
- The version, the sizes and CRC-32 values of the samples.
- The Unicode tables of [`unicode.blood`](unicode.blood), which also says where
  they come from.
