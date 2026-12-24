<div align="center">
  <p>
    <img src="https://static.put.io/images/putio-boncuk.png" width="72">
  </p>

  <h1>putio-emulator</h1>

  <p>A put.io you can run on your own machine</p>
</div>

> [!NOTE]
> In development. You can sign in, list files and play a video. There is no release yet.

`putemu` is one program that behaves like the put.io API, so you can build and
test a put.io client without an account or a network connection.

## Use it

```bash
cargo install --git https://github.com/putdotio/putio-emulator putemu
putemu start
```

It prints a link to a video that plays in your browser. Point your client at
`http://127.0.0.1:7888`. You can sign in with a device
code, or use the token `putemu-token`.

| Command | What it does |
| --- | --- |
| `putemu start` | Starts put.io and shows each request |
| `putemu world` | Makes another put.io in the running `putemu`, with its own port, token and data |
| `putemu approve CODE` | Signs in the device that shows this code |
| `putemu log --unknown` | Shows requests and options that `putemu` does not know |
| `putemu operations` | Lists what it can answer and how each answer was checked |

- Every command has `--json` and `--port`. The port chooses the put.io.
- A request that it does not know gets status 501 and the name of the missing part.
- Files, names and videos are made up. Nothing leaves your machine.

## Links

- [Contributing](CONTRIBUTING.md)
- [Security policy](https://github.com/putdotio/.github/blob/main/SECURITY.md)
- [License](LICENSE)
