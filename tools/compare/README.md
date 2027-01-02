# compare

Asks two sides every question of the comparison and lists each field that differs. [`ask`](ask) asks.
The rest compares. Both are in [Blood](https://github.com/anomalyco/blood).

| Command | Sides | Reaches put.io |
| --- | --- | --- |
| [`ask/local`](ask/local) | Two local emulators | Never: it has no TLS, and its code refuses every other host |
| [`ask/live`](ask/live) | put.io and a local emulator | Only when an operator starts it with `--ask-put.io` and a token |
| The comparison itself | Two files, or standard input | Never: [`package.blood`](package.blood) gives it no network access |

These are tools of this repository. The emulator does not have them.

## Build

```sh
blood build compare.main --release -o "$COMPARE"
cd ask
blood build local.main --release -o "$ASK_LOCAL"
blood build live.main --release -o "$ASK_LIVE"
```

Each variable is the absolute path of a program. [Fetch the packages](../../CONTRIBUTING.md#setup) first.

The tests of this folder and of `ask` are two of the [checks](../../CONTRIBUTING.md#checks). Start them in
their own folder. Those of `ask` use emulators on this machine and made-up tokens. A layer takes the
place of put.io, so no test can reach it.

## Compare two local emulators

```sh
"$ASK_LOCAL" "$PUTILATOR" "$FOLDER"
"$COMPARE" "$FOLDER/live.json" "$FOLDER/putilator.json"
```

This shows that the questions cover every `Live` answer and that the comparison works. One emulator
stands in for put.io, so a clean result never makes an answer `Live`. The files hold no token, user
name or port of the run. An existing file is never replaced. Do not commit a capture.

## Compare with put.io

> [!WARNING]
> This changes the account of the token. Use a test account.

It keeps copies of the sample files in a folder named `putilator-fixture`. It stops when that folder holds
a file that it did not make. Outside the folder its rules allow only these changes:

| What | Only |
| --- | --- |
| A config key | `putilator-compare` |
| An RSS feed | Titled `putilator-fixture`. A run stops if one is already there |
| A zip | Of files below the folder. The run cancels the one it made; a stopped run leaves it |
| A download link | Of files below the folder. put.io has no way to delete one |
| A public link or an event | Of a file below the folder |
| A missing event | The ID 2147483647, when every event of the account has a lower one |
| A login | With the client name `putilator-compare`, and never the login of the account token |
| A setting | `theater_mode`. The run puts it back |

Each upload also stays in the history of the account.

Use an account that nothing else uses: put.io cannot refuse a change when something else changed first.

Build the three programs first. Use a secret manager to provide `PUTIO_TEST_TOKEN` only to
this command. Keep the value out of shell history and build environments.

```sh
"$ASK_LIVE" --ask-put.io "$PUTILATOR" "$COMPARE"
```

- It is off without the switch and the token. It refuses to run in CI, and with a variable that is for
  saving keys or trusting other certificates.
- It tries `COMPARE` with a made-up example before the first request.
- It sends only the requests of `cap_rules` in [`guard.blood`](ask/capture/guard.blood), only to put.io,
  and follows no redirect. Storage hosts never get the token of the account or of a login. They get the token
  of the run's own public link only in an address that put.io gave.
- It needs TLS 1.3 and trusts the certificates of this machine. Blood has not had its TLS audited, so use
  an account that holds nothing of value.
- Before each change it asks the account where the file is, and refuses one that is not below the folder.
  It asks the same way for a link, an event and a login.
- The emulator gets the sort order of the account, never the other way around.
- `putilator` and `COMPARE` get no variable of yours. Replies stay in memory: `COMPARE` reads them through a
  pipe, with made-up tokens, codes and a made-up user name. No file gets them.
- It prints no live value, also not in an error. Of payment data it keeps only names and types.

Ctrl-C ends it: put.io gets no other request. A run that stopped early leaves its files in the folder,
and the next run goes on with them. It first removes the config key, the links and the logins that the
stopped run left. `theater_mode` can stay changed: put it back by hand. After you change or remove a sample
file, move the old one out of the folder by hand. A zip or a download link that a stopped run left stays in
the account until put.io drops it.

## Result

| Exit code | Meaning |
| --- | --- |
| 0 | No new difference, and nothing unproven |
| 1 | A new difference, an unproven claim or a request that `putilator` did not know. `ask/local` also uses it for a failure |
| 2 | The sides were not compared |

The report has the place of a difference and how it differs, never a value of either side. A label, a
field or an option that can hold an ID, a token or an address is hidden. The last line says where the
replies of the live side come from. Only a clean run with put.io is evidence for `Live`.

A question can need something that put.io does not give, such as the address of a picture that the rules
allow. The run goes on without it. The report says that it was not asked, and it proves nothing.

Only operations that `putilator` calls `live` need proof. The report counts `documented` and `assumed` ones,
and never calls them proven. An error, or a reply that a known difference covers, proves nothing.

## Add a question

1. Ask it in the file of its area, such as [`area_files.blood`](ask/capture/area_files.blood).
2. Put a new request in `cap_rules` in [`guard.blood`](ask/capture/guard.blood), with everything that it
   changes. [`own.blood`](ask/capture/own.blood) has what can change outside the folder.
3. When only a part of the reply counts, give its label that part in
   [`question.blood`](question.blood). A label that is not there compares the whole reply.
4. A difference that stays, or an option that no question sends, goes into
   [`tables.blood`](tables.blood) with its reason. A reason that is not needed any more fails.

## The format

[`examples`](examples) has one file for each side. Use made-up names, tokens and files. A short name in
small letters looks like a field of the API, so take such names out of a file yourself.

| Name | Content |
| --- | --- |
| `format` | `putilator-capture-1` |
| `origin` | `synthetic` for made-up replies and for every emulator, or `sanitized` for a real reply with every value replaced. `put.io` is only for the live side on standard input: a file with it is refused |
| `side` | `live` for the first side, `putilator` for the second |
| `account` | `token`, `download_token` and `username`, each starting with `made-up-`. `root` is the ID of the folder that stands for the root folder, or 0. `names` gives each sample file one name on both sides |
| `questions` | In the same order on both sides: `question`, `method`, `path`, `form`, `status`, `headers` with small letters, `body`. The status 0, without headers and with an empty body, stands for a question that was not asked. `form` has only the names of a JSON body. Every other token or code starts with `made-up-` too, and counts as a key |
| `operations` | Only `putilator`: the lines of `putilator --json operations` |
| `log` | Only `putilator`: from the lines of `putilator --json log`, at least `method`, `path`, `unknown` and `unknown_options` |

A `body` is `{"json": ...}`, `{"text": "..."}` or
`{"bytes": {"length": 3, "crc32": 1, "first_byte": 71}}`. An empty one has the length 0 and no first
byte (`null`). With `-` in place of the two files, standard input is a list of the live side and the
`putilator` side.
