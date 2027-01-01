<div align="center">
  <p>
    <img src="https://static.put.io/images/putio-boncuk.png" width="72">
  </p>

  <h1>putilator</h1>

  <p>An offline put.io API emulator for building and testing clients</p>
</div>

Build and test a put.io client without an account or a network connection.

> [!NOTE]
> In development. You can sign in, manage and upload files, add transfers and play a video.

## Install

```bash
brew install putdotio/tap/putio-emulator
```

For tests in TypeScript or JavaScript, install the [npm package](npm/README.md):

```bash
npm install --save-dev @putdotio/emulator
```

It runs on Linux and on Apple silicon Macs with macOS 26 or newer. You can also
[build it yourself](CONTRIBUTING.md#run-locally).

## Use it

```bash
putilator start
```

Point your client at `http://127.0.0.1:7888` and use the token `putilator-token`,
or sign in with these made-up values:

| Field | Value |
| --- | --- |
| Username | `robin` |
| Password | `putilator-password` |
| Two-factor code, when it is on | `123456` |
| Key of the password reset link | `putilator-reset-key`. No mail is sent |

In another terminal, change what your client sees:

```bash
putilator approve CODE                          # Sign in the device that shows this code
putilator approve mail_change                   # Confirm a new mail address, or password_change
putilator fault files.list status=503 --times 1 # Fail the next file list
putilator log --unknown                         # Show what putilator cannot answer yet
putilator reset                                 # Start again with the same address and token
```

`putilator --help` lists every command.

## Use it in tests

Each test can have its own put.io, with its own port, token and data.
[Testing with putilator](docs/testing.md) covers starting states, faults, the clock
and how uploads, transfers and links behave.

## Links

- [Contributing](CONTRIBUTING.md)
- [Security policy](https://github.com/putdotio/.github/blob/main/SECURITY.md)
- [License](LICENSE)
