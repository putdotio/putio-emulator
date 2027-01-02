# Testing with putilator

Files, names, limits and dates are made up. Some answers are assumptions:
`putilator operations` says how each one was checked. Nobody compared the starting
states with put.io.

## Start a put.io for each test

`putilator start --json` starts the first one. `putilator world --json` adds another
with its own port, token and data. Both print the address, the token and a secret.

Each put.io takes these requests with `Authorization: Bearer SECRET`. Most are
also commands, which find the put.io by `--port`.

| Request | JSON body | What it does |
| --- | --- | --- |
| `POST /_putilator/world` | `{"situation": "one-503"}` or `{}` | Makes another put.io. `situation` is a name or the JSON of your file |
| `POST /_putilator/approve` | `{"code": "ABCDEF"}` | Signs in the device that shows this code. `mail_change` and `password_change` confirm a waiting change, as the link in a mail does |
| `POST /_putilator/fault` | `{"operation": "files.list", "effect": {"status": 503}, "times": 1}` | Breaks replies |
| `GET /_putilator/fault` | | Lists the faults, how many requests each one changed (`acted`) and how many wait |
| `POST /_putilator/fault/release` | `{"operation": "files.list"}` | Lets go of what `hold` or `hold_reply` stopped |
| `POST /_putilator/fault/clear` | | Removes every fault |
| `POST /_putilator/links/expire` | | Refuses every link to a file so far |
| `POST /_putilator/clock` | `{"now": "2026-01-05T12:00:00Z"}` | Stops the clock at this time |
| `POST /_putilator/reset` | | Starts this put.io again. Devices sign in again |
| `POST /_putilator/close` | | Ends this put.io and frees its port. The first one ends only with `putilator` |
| `GET /_putilator/log` | | Shows the requests |
| `GET /_putilator/records` | | Shows whole requests. The put.io needs `{"record": true}` |

A control that began before a reset gets an error and changes nothing in the new
put.io. This is also true for `POST /_putilator/world`.

## Choose a starting state

`--situation NAME` chooses one, and a reset restores it:

| Situation | What to expect |
| --- | --- |
| `expired-account` | The account is not active. Its files go away on a made-up date |
| `lost-file` | The video stays in lists, but playback returns 410 Gone |
| `multi-audio` | HLS has test tones labeled English (330 Hz) and Turkish (660 Hz) |
| `one-503` | The first request for an HLS stream fails |

To make your own, pass the path of a JSON file like [these](../situations).
Its `files` replace the sample files:

```json
{
  "files": [
    { "id": 10, "name": "Films", "files": [{ "id": 11, "name": "Dunes.mp4", "start_from": 30 }] },
    { "id": 12, "name": "Tide.mp4", "shared_by": "kim", "created_at": "2026-01-02T12:00:00" }
  ]
}
```

- An entry with its own `files` is a folder. It can have `sort_by`.
- A `.srt` file can have `text` and a `language`, such as
  `{ "code": "en", "name": "English", "default": true }`.
- `"multi_audio": true` adds both audio tracks to HLS streams.

- `feeds` adds RSS feeds. Only `title` and `url` are required, and the `title` of an
  item. `folder` and `file` are IDs of this world:

```json
{
  "feeds": [
    { "id": 71, "title": "Linux ISOs", "url": "https://example.com/linux.xml",
      "folder": 101, "keyword": "fedora", "unwanted_keywords": "beta",
      "paused": true, "error": "Not found",
      "items": [
        { "id": 401, "title": "Fedora", "failed": "Download failed" },
        { "id": 402, "title": "Ubuntu", "file": 1001 }
      ] }
  ]
}
```

putilator never fetches a feed. A new one has an empty log.

A situation can also describe friends and requests, and set the account flag that
opens the friend invitation screen:

```json
{
  "account": { "is_eligible_for_friend_invitation": true },
  "friends": [
    { "name": "dana", "state": "waiting" },
    { "name": "erin", "state": "asked" },
    { "name": "kim", "state": "friend" }
  ]
}
```

- `state` is `friend`, `waiting` or `asked`. It defaults to `friend`.
- `friends` replaces the sample friends and requests. A file that a friend shares
  names the friend in its `shared_by`. With `friends`, a `shared_by` that is no
  friend is refused. Without `friends`, each sharer becomes a friend too.

The sample world has `kim` as a friend and `alex` as a person that search finds.
`alex-accepts` is there too. Requests to `alex` or to a name ending in `-accepts`
become friendships at once; other requests stay in the sent list. The sample has
no waiting requests and no shared files.

`account` can also give the account a plan and its payment fields:

```json
{
  "account": {
    "plan": {
      "type": "subscription",
      "subscription": { "status": "ACTIVE", "next_billing_date": "2027-02-01" }
    },
    "expiration_date": "2027-02-01"
  },
  "payments": [
    { "id": 1, "amount": "15.00", "date": "2027-01-02", "plan": { "name": "Shelf" } }
  ]
}
```

A plan needs only what a screen reads. `type` is `subscription` or `onetime`;
`subscription.status` is `ACTIVE`, `CANCELED`, `PAST_DUE` or `TRIALING`. An
expired plan is a `onetime` plan with an old `expiration_date` and
`"status": "inactive"` in `account`. `payments` is the payment history, oldest
first. A plan without an `expiration_date` gets one `period_days` from now, and
a plan without a `last_payment` leaves that field out. Every other field has a
made-up default.

`account` also sets `can_create_sub_account`, `is_sub_account` and
`family_owner`. `family` gives the owner, plan, members and invite codes of the
family that the account owns or joins:

```json
{
  "account": { "can_create_sub_account": true },
  "family": {
    "owner": "robin",
    "plan": "family",
    "members": [{ "id": 1, "name": "robin", "is_owner": true }],
    "invites": [{ "code": "JOIN1", "user_id": null }]
  }
}
```

The account is `robin`, so `can_create_sub_account` needs `robin` as the family
owner. `account.family_owner` goes with `is_sub_account`.

## Break replies

`putilator fault --help` lists the effects. Some examples:

```bash
# Ask the client to wait a minute, once
putilator fault files.list status=429 --retry-after-seconds 60 --times 1
# Make one video unavailable: 503 with FILE_NOT_REACHABLE
putilator fault files.hls file_not_reachable --file 1001
# Lose the third segment of a stream, once
putilator fault media.hls.segment status=404 --file 1001 --segment 3 --times 1
```

The JSON body uses the same names, with `retry_after_seconds`, `file`, `segment` and
`times` next to `effect`.

- A status is 400 to 599. Only a status fault can send `Retry-After`.
- For `files.list`, `file` is the folder.
- A request uses at most one fault, chosen when it arrives. A fault that names a file
  or segment comes before one that does not.
- Guests of a public link get video from the same addresses as the owner. Break
  `media.content` for the player, `media.download` for the file address and
  `files.mp4.stream` for an MP4 copy. They replace `sharing.public.stream` and
  `sharing.public.mp4`, which 0.14.1 removed. Such a fault also reaches the owner.
- A new fault replaces the earlier ones it covers. One for all of `files.list` replaces
  one for a single folder, so set the general fault first.
- A starting state can give one operation several faults. Each waits until the one
  before has used its `times`.
- A fault counts only when it acts. A cut beyond the end of a reply waits for the
  next request.
- `hold` stops a request before its work. `hold_reply` does the work and stops the reply.
- `stop_upload_after` works on uploads only. It counts the bytes of the whole request.

## Read the requests

- `fault` in the log names what a fault did. `status` is then the reply that
  `putilator` had ready, even if it got lost.
- A request without a status got no reply: its client left first, or
  `stop_upload_after` ended the connection.
- A request that `putilator` does not know gets 501 and the name of the missing part.
- An unknown option is left out of the answer and named as `ignored` in the log. `files.move` refuses an unknown form field with 501 instead.
- Records hide real tokens in `oauth_token`, `access_token` and the `Authorization`
  header. They show every other field as sent, including passwords.

## How it behaves

The times below follow the clock, so a test can move it instead of waiting.

### Uploads

- A web app uploads with `tus` to `/files/`. After a lost connection it asks how many
  bytes arrived and goes on from there.
- `Upload-Metadata` takes `no-torrent` and `overwrite`, each `true` or `false`: `no-torrent=true`
  keeps a `.torrent` upload a file, and `overwrite=true` replaces the same-name file in the folder
  when the upload finishes. `DELETE /files/{upload}` cancels an upload with 204; its address then
  answers 404, its bytes count no more, and a finished upload keeps its file.
- Uploads stay in memory, up to 64 MB for each put.io.
- Only the sample video has an HLS stream, including a copy that you upload.

### Conversions

A video that is not an MP4, such as `film.mkv`, needs a conversion. Its name decides
the result:

| Name starts with | Result |
| --- | --- |
| `fail-start` | Never enters the queue. The reply is 200 with `mp4.status` set to `ERROR` |
| `fail` | Fails after 7 seconds |
| Anything else | Ready after 12 seconds |

Rename the file and start again to get a copy.

### Friends and sharing

- A file can be shared with everyone or with friends. `shared-with-v2` shows who
  has it, and unsharing without `shares` removes the whole share.
- A friend's files appear in `GET /v2/friends/{name}/files` and in the folder of
  that friend. A copy of shared files finishes after 4 seconds.
- An account can make 5 friend invitations while `is_eligible_for_friend_invitation`
  is on. Without the flag, creating one answers 403.
- Unfriending or clearing friends also removes the files that they shared with you
  and your shares with them.

### Transfers and history

- A transfer ends after 14 seconds with a copy of the sample video.
- A link to `fail.example` fails after 7 seconds.
  `https://fail.example/sample.mkv?reason=Source%20offline` also sets `error_message`.
  A retry clears it until the next failure.
- A finished transfer adds a `transfer_completed` event to `GET /v2/events/list` if
  `history_enabled` is on. Turning history off clears the past events.
- `GET /v2/events/{id}/torrent` returns an uploaded `.torrent`. Its link in `source`
  has the current download token, so read History again after the links expire.
  Clearing finished transfers keeps the torrent. Removing the event deletes it.

### Links

- After `expire-links`, old links to videos, subtitles and torrents answer 401. The
  account stays signed in and gets its new token from
  `/v2/account/info?download_token=1`. A reply that already began goes on.
- Public links expire after 48 hours, and stay listed until the owner revokes them.
  Saved file links then return 401.
- To test a guest page, send the public link's `token` as a bearer token to
  `GET /v2/public_share`, `GET /v2/public_share/files/list` and
  `GET /v2/public_share/files/{id}/url`.

### Zips, extraction, download links and podcast feeds

- A zip takes 2 seconds on the clock. Its address answers a stored ZIP of the chosen files
  and folders, with the download token of now. The archive is built when the address is
  asked for.
- A zip holds at most 64 MB and 2000 files and folders, both made up. Each planned file counts
  once, and putilator checks the size again before it builds the archive. A chosen file
  whose content is lost makes the zip `ERROR`.
- Extracting a `.zip`, `.rar` or similar file makes a folder named after it with one
  `readme.txt` file. Folders are searched for archives, and other files are skipped. A finished extraction leaves
  `GET /v2/files/extract` after 3 seconds more.
- An archive whose name starts with `locked` answers `PASSWORD` until the same request
  carries `password=open-sesame`; another password keeps `PASSWORD`. A retry for the same
  file replaces its earlier extraction.
- Download links are ready after 2 seconds and hold the current download token. Podcast
  feeds filter by `all`, `audio`, `video` or `mp4` and their enclosures use the same token.

### Billing

The sample account has no plan. A situation can give it one, in the active,
cancelled or expired form. The plans, prices, dates and payment history are
made up. Reading plans, history, options, invites, a plan-change preview and
an invoice link all work. Checkout, changing a plan, vouchers and payment
providers are unknown requests. An invoice link exists only for a payment in
the history.

### Family

An owner can create up to three invitations. A new invitation appears in the
list, and joining its code adds the account to the family as a member. The
family has up to six members. Removing a member frees the invitation that the
member used. A member can leave the family and becomes independent again; the
family stays and the invitation can be looked up and used again. Somebody in no
family gets only its own member and no invitations, both still with 200. The
family's own members and invitations stay visible to a member or the owner. A
family member cannot preview a plan change. The sign-up form is an unknown
request.

### Live updates

The web app hears of changes to files, transfers and conversions over SockJS at
`/socket/sockjs`, without a WebSocket. Two changes close together can arrive as one.
A cut or stall of `updates.open` breaks its connection.
