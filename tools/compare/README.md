# compare

Asks two sides every question of the comparison and lists each field that differs. [`capture`](capture)
asks, with Node.js 24 or newer and no packages. The rest compares, in
[Blood](https://github.com/anomalyco/blood) 0.0.28.

| Command | Sides | Reaches put.io |
| --- | --- | --- |
| `capture/main.mjs` | Two local emulators | Never |
| `capture/live.mjs` | put.io and a local emulator | Only when an operator starts it with `--ask-put.io` and a token |
| The comparison itself | Two files, or standard input | Never: [`package.blood`](package.blood) gives it no network access |

These are tools of this repository. The emulator does not have them.

## Check

```sh
blood check && blood lint && blood test
blood run -- examples/live.json examples/putemu.json
blood build compare.main --release -o "$COMPARE"
PUTEMU="$PUTEMU" COMPARE="$COMPARE" node --test capture/*.test.mjs
```

`PUTEMU` and `COMPARE` are absolute paths of the two built programs. The tests use emulators on this
machine and made-up tokens. A function takes the place of put.io, so no test can reach it.

## Compare two local emulators

```sh
node capture/main.mjs "$PUTEMU" "$FOLDER"
"$COMPARE" "$FOLDER/live.json" "$FOLDER/putemu.json"
```

This shows that the questions cover every `Live` answer and that the comparison works. One emulator
stands in for put.io, so a clean result never makes an answer `Live`. The files hold no token, user
name or port of the run. An existing file is never replaced. Do not commit a capture.

## Compare with put.io

> [!WARNING]
> This changes the account of the token. Use a test account.

It keeps copies of the sample files in a folder named `putemu-fixture` and changes nothing else in the
account. It stops when that folder holds a file that it did not make.

Build both programs first. Use a secret manager to provide `PUTIO_TEST_TOKEN` only to
this command. Keep the value out of shell history and build environments.

```sh
node capture/live.mjs --ask-put.io "$PUTEMU" "$COMPARE"
```

- It is off without the switch and the token. It refuses to run in CI, and with a variable or an option
  of Node.js that can print a request or weaken TLS.
- It tries `COMPARE` with the example files before the first request.
- It sends only the requests in [`guard.mjs`](capture/guard.mjs), only to put.io over TLS, and follows no
  redirect. Storage hosts never get the token of the account.
- Before each change it asks the account where the file is, and refuses one that is not below the folder.
- The emulator gets the sort order of the account, never the other way around.
- `putemu` and `COMPARE` get no variable of yours. Replies stay in memory: `COMPARE` reads them through a
  pipe, with made-up tokens and a made-up user name. No file gets them.
- It prints no live value, also not in an error.

A run that stopped early leaves its files in the folder, and the next run goes on with them. After you
change or remove a sample file, move the old one out of the folder by hand.

## Result

| Exit code | Meaning |
| --- | --- |
| 0 | No new difference, and nothing unproven |
| 1 | A new difference, an unproven claim or a request that `putemu` did not know. `capture/main.mjs` also uses it for a failure |
| 2 | The sides were not compared |

The report has the place of a difference and how it differs, never a value of either side. A label, a
field or an option that can hold an ID, a token or an address is hidden. The last line says where the
replies of the live side come from. Only a clean run with put.io is evidence for `Live`.

Only operations that `putemu` calls `live` need proof. The report counts `documented` and `assumed` ones,
and never calls them proven. An error, or a reply that a known difference covers, proves nothing.

## Add a question

1. Ask it in its area in [`areas.mjs`](capture/areas.mjs).
2. Put a new request in [`guard.mjs`](capture/guard.mjs), with every file that it changes.
3. When only a part of the reply counts, give its label that part in
   [`question.blood`](question.blood). A label that is not there compares the whole reply.
4. A difference that stays, or an option that no question sends, goes into
   [`tables.blood`](tables.blood) with its reason. A reason that is not needed any more fails.

## The format

[`examples`](examples) has one file for each side. Use made-up names, tokens and files. A short name in
small letters looks like a field of the API, so take such names out of a file yourself.

| Name | Content |
| --- | --- |
| `format` | `putemu-capture-1` |
| `origin` | `synthetic` for made-up replies and for every emulator, or `sanitized` for a real reply with every value replaced. `put.io` is only for the live side on standard input: a file with it is refused |
| `side` | `live` for the first side, `putemu` for the second |
| `account` | `token`, `download_token` and `username`, each starting with `made-up-`. `root` is the ID of the folder that stands for the root folder, or 0. `names` gives each sample file one name on both sides |
| `questions` | In the same order on both sides: `question`, `method`, `path`, `form`, `status`, `headers` with small letters, `body` |
| `operations` | Only `putemu`: the lines of `putemu --json operations` |
| `log` | Only `putemu`: from the lines of `putemu --json log`, at least `method`, `path`, `unknown` and `unknown_options` |

A `body` is `{"json": ...}`, `{"text": "..."}` or
`{"bytes": {"length": 3, "crc32": 1, "first_byte": 71}}`. An empty one has the length 0 and no first
byte (`null`). With `-` in place of the two files, standard input is a list of the live side and the
`putemu` side.
