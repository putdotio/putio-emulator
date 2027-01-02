<div align="center">
  <p>
    <img src="assets/icon.png" width="72" alt="put.io Boncuk logo">
  </p>

  <h1>@putdotio/emulator</h1>
</div>

putilator runs the put.io API offline for client tests.

```sh
npm install --save-dev @putdotio/emulator
```

It runs on Linux and on Apple silicon Macs with macOS 26 or newer. The `engines` field of its
`package.json` has the Node.js versions, and npm warns about another one.

## Use it in tests

```ts
import { startPutilator } from "@putdotio/emulator";

const putilator = await startPutilator();
const world = await putilator.openWorld({ situation: "expired-account" });

// Point your client at `world.url` and sign in with `world.token`.
await world.fault("files.list", { status: 503 }, 1);

await putilator.stop();
```

- Each world has its own address, token and data, so tests can run side by side.
- To send `Retry-After` once, use
  `await world.fault("files.list", { status: 429 }, { retry_after_seconds: 60, times: 1 })`.
  Only status faults accept this option. Zero sends `Retry-After: 0`.
- `world.log()` shows the requests. One with `unknown: true` is a request that the
  emulator cannot answer yet.
- `world.close()` ends one world. `await using` does it for you.

## Use it in a terminal

```sh
npx putilator start
npx putilator --help
```

The [repository](https://github.com/putdotio/putio-emulator#readme) has the made-up values
for signing in and a [guide to testing](https://github.com/putdotio/putio-emulator/blob/main/docs/testing.md).
