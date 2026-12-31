# @putdotio/emulator

Putilator runs the put.io API offline for client tests. Existing callers can
keep using `startPutemu`, `PutemuError` and the `putemu` command.

```sh
npm install --save-dev @putdotio/emulator
```

It requires Node.js 22 or newer on Linux or an Apple silicon Mac with macOS 26 or newer.

## Use it in tests

```ts
import { startPutilator } from "@putdotio/emulator";

const putemu = await startPutilator();
const world = await putemu.openWorld({ situation: "expired-account" });

// Point your client at `world.url` and sign in with `world.token`.
await world.fault("files.list", { status: 503 }, 1);

await putemu.stop();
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

The [repository](https://github.com/putdotio/putio-emulator#readme) lists the commands,
the situations and the made-up values for signing in.
