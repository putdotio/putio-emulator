<div align="center">
  <p>
    <img src="https://static.put.io/images/putio-boncuk.png" width="72">
  </p>

  <h1>Putilator</h1>

  <p>An offline put.io API emulator for building and testing clients</p>
</div>

> [!NOTE]
> In development. You can sign in, manage and upload files, add transfers and play a video.

Putilator is one program that behaves like the put.io API, so you can build and
test a put.io client without an account or a network connection.

## Use it

[Build Putilator locally](CONTRIBUTING.md#run-locally) and run `putilator start`.
To putilate a test, point the client at the address it prints.

The last published version is 0.12.0, and its name is still `putemu`. Wherever
this page says `putilator`, use `putemu` with it: in commands, addresses, the
token, the password and the reset key. Its error codes start with `PUTEMU`.

```bash
brew install putdotio/tap/putemu
putemu start
```

Putilator targets Linux and Apple silicon Macs running macOS 26 or newer.
For an older Apple silicon Mac, use the
[putemu 0.12.0 archive](https://github.com/putdotio/homebrew-tap/releases/tag/putemu-v0.12.0).

It prints a link to a video that plays in your browser. Point your client at
`http://127.0.0.1:7888`. You can sign in with a device
code, use the token `putilator-token`, or type these made-up values:

| Field | Value |
| --- | --- |
| Username or mail | `robin` or `robin@example.com` |
| Password | `putilator-password` |
| Two-factor code, when it is on | `123456` |
| Key of the password reset link | `putilator-reset-key`. `putilator` sends no mail |

| Command | What it does |
| --- | --- |
| `putilator start` | Starts put.io and shows each request |
| `putilator world` | Makes another put.io in the running `putilator`, with its own port, token and data |
| `putilator fault OPERATION EFFECT` | Breaks the replies of one operation. `--file` and `--segment` choose one file, folder or HLS segment |
| `putilator expire-links` | Refuses every link to a file so far. A client must get new ones |
| `putilator reset` | Starts this put.io again with the same address and token. Devices sign in again |
| `putilator close --port PORT` | Ends a put.io that `putilator world` made, and frees its port |
| `putilator approve CODE` | Signs in the device that shows this code |
| `putilator log --unknown` | Shows requests and options that `putilator` does not know |
| `putilator operations` | Lists what it can answer and how each answer was checked |

`putilator start --situation NAME` chooses a starting state. A reset restores it:

| Situation | What to expect |
| --- | --- |
| `expired-account` | The account is not active. Its files go away on a made-up date |
| `lost-file` | The video stays in lists, but playback returns 410 Gone |
| `multi-audio` | Switch between HLS test tones labeled English (330 Hz) and Turkish (660 Hz) |
| `one-503` | The first request for an HLS stream fails |

You can also write your own [JSON file](situations) and use its path.
Set `"multi_audio": true` to include both audio tracks in HLS streams.
`files` in it replaces the sample files. One with `files` of its own is a folder:

```json
{
  "files": [
    { "id": 10, "name": "Films", "files": [{ "id": 11, "name": "Dunes.mp4", "start_from": 30 }] },
    { "id": 12, "name": "Tide.mp4", "shared_by": "kim", "created_at": "2026-01-02T12:00:00" }
  ]
}
```

A folder can have `sort_by`. A `.srt` file can have its own `text` and a `language`,
such as `{ "code": "en", "name": "English", "default": true }`.

Situations follow the put.io clients. Nobody compared their answers with put.io.

- Every command has `--json` and `--port`. The port chooses the put.io.
- A request that it does not know gets status 501 and the name of the missing part.
- Files, names and videos are made up. Nothing leaves your machine.

## Use it in tests

`putilator start --json` and `putilator world --json` print the address, the token and
a secret. A test sends the secret as `Authorization: Bearer SECRET`:

| Request | JSON body | What it does |
| --- | --- | --- |
| `POST /_putilator/world` | `{"situation": "one-503"}` or `{}` | Makes another put.io. A situation is a name or the JSON of your file |
| `POST /_putilator/approve` | `{"code": "ABCDEF"}` | Signs in the device that shows this code |
| `POST /_putilator/fault` | `{"operation": "files.list", "effect": {"status": 503}, "times": 1}` | Breaks replies. `putilator fault --help` lists the effects |
| `GET /_putilator/fault` | | Lists the faults, how many requests each one changed (`acted`) and how many wait |
| `POST /_putilator/fault/release` | `{"operation": "files.list"}` | Lets the requests go on that `"effect": "hold"` stopped, and the replies that `hold_reply` stopped after their work |
| `POST /_putilator/fault/clear` | | Removes every fault |
| `POST /_putilator/links/expire` | | Refuses every link to a file so far |
| `POST /_putilator/clock` | `{"now": "2026-01-05T12:00:00Z"}` | Stops the clock at this time |
| `POST /_putilator/reset` | | Starts this put.io again |
| `POST /_putilator/close` | | Ends this put.io and frees its port. The first one ends only with `putilator` |
| `GET /_putilator/log` | | Shows the requests |
| `GET /_putilator/records` | | Shows whole requests with their fields. The world needs `{"record": true}` |

- A situation can give one operation several faults. They act in their order: the
  next one waits until the one before has used its `times`.
- To test a player when one file is unavailable, run
  `putilator fault files.hls file_not_reachable --file 1001`.
  The HLS request returns 503 with `FILE_NOT_REACHABLE`. Use `status=503`
  for a generic outage.
- A `status` fault (400–599) can send `Retry-After`. Set `retry_after_seconds` to a
  whole number of seconds, including zero. For example,
  `{"operation": "files.list", "effect": {"status": 429}, "retry_after_seconds": 60, "times": 1}`
  is `putilator fault files.list status=429 --retry-after-seconds 60 --times 1`.
- A fault can name a `file` and a `segment`, and leaves the others alone. This breaks
  one segment of a stream once:
  `{"operation": "media.hls.segment", "file": 1001, "segment": 3, "effect": {"status": 404}, "times": 1}`.
  For `files.list`, `file` is the folder. A fault that names more comes first.
- A request uses at most one fault, chosen when it arrives. The fault counts in `times`
  and `acted` only when it acts. A cut that the reply never reaches waits for the next
  request.
- `fault` in the log names what a fault did to a request. `status` is then the reply
  that `putilator` had ready, also when it got lost.
- After `expire-links`, old links to videos, streams, segments, subtitles and uploaded
  torrents answer 401. The account stays signed in and gets its new token from
  `/v2/account/info?download_token=1`. A reply that already began goes on.
- `stop_upload_after` counts the bytes of the whole request and ends the connection
  there. It works on uploads only.
- A web app uploads with `tus` to `/files/`. A client that lost its connection asks
  how many bytes arrived and goes on from there.
- An upload keeps its own bytes in memory, up to 64 MB for each put.io. Only the
  sample video has an HLS stream, also when you upload it.
- A transfer ends after 14 seconds of the clock with a copy of the sample video.
  A link to `fail.example` fails after 7 seconds. Move the clock to skip the wait.
  Use `https://fail.example/sample.mkv?reason=Source%20offline` to set
  `error_message` to `Source offline`. A retry clears it until the next failure.
- Each successful transfer adds one `transfer_completed` event to `GET /v2/events/list`
  if `history_enabled` is on when it finishes. Turning history off clears past events.
  Turning it back on records only future completions. These rules are assumptions.
- For an uploaded `.torrent`, `GET /v2/events/{id}/torrent` returns the original
  bytes with an account or download token. `putilator` assumes the event's `source`
  URL includes the current download token. Read History again for a fresh link.
  Clearing finished transfers keeps the torrent. Removing the event frees its bytes.
- Public links expire after 48 hours on the emulator clock. They stay listed
  until the owner revokes them. To test a guest page, send the link's `token`
  as a bearer token to `GET /v2/public_share` and `GET /v2/public_share/files/list`.
  `GET /v2/public_share/files/{id}/url` returns a local download URL.
  After expiry or revocation, requests to saved URLs return 401.
- A video that is not an MP4, such as `film.mkv`, needs a conversion first. It takes
  12 seconds of the clock. If the name starts with `fail-start`, the video stays
  out of the queue. The start reply is HTTP 200 with `"status": "OK"` and
  `mp4.status` set to `ERROR`. Other names starting with `fail` fail after 7
  seconds. Remove the `fail` prefix and start again to get a copy.
- The web app hears of changes to files, transfers and conversions over SockJS at
  `/socket/sockjs`, without a WebSocket. Two changes that come close together can
  arrive as one state. A cut or a stall of `updates.open` breaks its connection.
- A request whose client left before the reply is in the log without a status.
- A record hides a token from elsewhere in `oauth_token`, `access_token` and the
  `Authorization` header. All other fields show as sent, also passwords.
- A control that began before a reset does not change the new put.io and gets an
  error. `POST /_putilator/world` still makes its own.

## Links

- [Contributing](CONTRIBUTING.md)
- [Security policy](https://github.com/putdotio/.github/blob/main/SECURITY.md)
- [License](LICENSE)
