use axum::body::Bytes;
use jiff::{SignedDuration, Timestamp};
use serde_json::{Value, json};

use super::files::{ROOT, page_size, time_text};
use super::organize::{folder, ids, number, post};
use crate::api::{ApiError, Call, Reply, ok};
use crate::media;
use crate::operation::{Access, Evidence, Operation, OptionKind, Options, get};
use crate::world::State;

/// These keep a test short. They say nothing about put.io.
const DOWNLOADS_AFTER: i64 = 2;
const DOWNLOAD_SECONDS: i64 = 10;
const COMPLETING_SECONDS: i64 = 2;
const MADE_UP_URL_LIMIT: usize = 77;
/// Every download from this host fails.
const FAILING_HOST: &str = "fail.example";
const FAILS_AT_PERCENT: i64 = 50;

const URL_OPTIONS: Options = &[
    ("url", OptionKind::Text),
    ("save_parent_id", OptionKind::Number),
    ("callback_url", OptionKind::Text),
];
const ID: Options = &[("id", OptionKind::Number)];

pub const OPERATIONS: &[Operation] = &[
    get(
        "transfers.list",
        "/v2/transfers/list",
        Access::Account,
        &[("per_page", OptionKind::Number)],
        Evidence::Documented,
        list,
    ),
    post(
        "transfers.list.continue",
        "/v2/transfers/list/continue",
        &[("per_page", OptionKind::Number)],
        &[
            ("cursor", OptionKind::Text),
            ("per_page", OptionKind::Number),
        ],
        Evidence::Documented,
        list_continue,
    ),
    get(
        "transfers.count",
        "/v2/transfers/count",
        Access::Account,
        &[],
        Evidence::Live,
        count,
    ),
    get(
        "transfers.details",
        "/v2/transfers/{id}",
        Access::Account,
        &[],
        Evidence::Documented,
        details,
    ),
    post(
        "transfers.add",
        "/v2/transfers/add",
        &[],
        URL_OPTIONS,
        Evidence::Documented,
        add,
    ),
    post(
        "transfers.add-multi",
        "/v2/transfers/add-multi",
        &[],
        &[("urls", OptionKind::Text)],
        Evidence::Documented,
        add_multi,
    ),
    post(
        "transfers.cancel",
        "/v2/transfers/cancel",
        &[],
        &[("transfer_ids", OptionKind::Text)],
        Evidence::Documented,
        cancel,
    ),
    post(
        "transfers.clean",
        "/v2/transfers/clean",
        &[],
        &[("transfer_ids", OptionKind::Text)],
        Evidence::Documented,
        clean,
    ),
    post(
        "transfers.retry",
        "/v2/transfers/retry",
        &[],
        ID,
        Evidence::Documented,
        retry,
    ),
    post(
        "transfers.reannounce",
        "/v2/transfers/reannounce",
        &[],
        ID,
        Evidence::Documented,
        reannounce,
    ),
];

/// The oldest first.
#[derive(Debug, Default)]
pub struct Transfers {
    transfers: Vec<Transfer>,
    count: u64,
}

#[derive(Debug)]
struct Transfer {
    id: u64,
    source: String,
    /// An uploaded torrent file, until the transfer ends.
    torrent: Option<Bytes>,
    name: String,
    is_torrent: bool,
    parent: u64,
    /// Only for the reply. `putemu` never calls it.
    callback_url: Option<String>,
    created_at: Timestamp,
    /// The time of the last retry, or of the start.
    begins_at: Timestamp,
    end: Option<End>,
}

/// A new transfer, like a client asks for it.
struct Wanted<'a> {
    url: &'a str,
    parent: Option<u64>,
    callback_url: Option<&'a str>,
}

/// An end stays, also when a test turns the clock back.
#[derive(Debug)]
enum End {
    File { id: u64, at: Timestamp },
    Failed,
}

/// Where a transfer is at one moment.
enum Step {
    InQueue,
    Downloading { percent: i64 },
    Completing { percent: i64 },
    Ended,
}

impl Transfer {
    fn after(&self, seconds: i64) -> Timestamp {
        let end = self
            .begins_at
            .checked_add(SignedDuration::from_secs(seconds));
        end.unwrap_or(Timestamp::MAX)
    }

    fn fails(&self) -> bool {
        let (_, rest) = self.source.split_once("://").unwrap_or_default();
        rest.split(['/', ':', '?']).next() == Some(FAILING_HOST)
    }

    fn failure_text(&self) -> String {
        let url = self.source.split('#').next().unwrap_or_default();
        let (_, query) = url.split_once('?').unwrap_or_default();
        let reason = form_urlencoded::parse(query.as_bytes())
            .find(|(name, _)| name == "reason")
            .map(|(_, reason)| reason.trim().to_owned())
            .filter(|reason| !reason.is_empty());
        reason.unwrap_or_else(|| format!("putemu fails every download from {FAILING_HOST}"))
    }

    /// When it gets its end, if nobody cancels it.
    fn ends_at(&self) -> Timestamp {
        self.after(if self.fails() {
            DOWNLOADS_AFTER + DOWNLOAD_SECONDS * FAILS_AT_PERCENT / 100
        } else {
            DOWNLOADS_AFTER + DOWNLOAD_SECONDS + COMPLETING_SECONDS
        })
    }

    fn step(&self, now: Timestamp) -> Step {
        if self.end.is_some() {
            return Step::Ended;
        }
        let elapsed = now.duration_since(self.begins_at).as_millis();
        let elapsed = i64::try_from(elapsed).unwrap_or(0);
        let percent = |start: i64, seconds: i64| (elapsed - start * 1000) / (seconds * 10);
        let downloaded = DOWNLOADS_AFTER + DOWNLOAD_SECONDS;
        if elapsed < DOWNLOADS_AFTER * 1000 {
            Step::InQueue
        } else if elapsed < downloaded * 1000 {
            let percent = percent(DOWNLOADS_AFTER, DOWNLOAD_SECONDS);
            Step::Downloading { percent }
        } else {
            let percent = percent(downloaded, COMPLETING_SECONDS).min(99);
            Step::Completing { percent }
        }
    }

    /// A download is always the sample video, so its name says that it is a video.
    fn file_name(&self) -> String {
        let name = self.name.to_lowercase();
        if [".mp4", ".mkv"].iter().any(|end| name.ends_with(end)) {
            self.name.clone()
        } else {
            format!("{}.mp4", self.name)
        }
    }

    fn json(&self, state: &State, now: Timestamp) -> Value {
        let size = media::VIDEO.len() as i64;
        let step = self.step(now);
        let (status, percent) = match (&self.end, &step) {
            (Some(End::Failed), _) => ("ERROR", FAILS_AT_PERCENT),
            (Some(End::File { .. }), _) => ("COMPLETED", 100),
            (None, Step::Downloading { percent }) => ("DOWNLOADING", *percent),
            (None, Step::Completing { .. }) => ("COMPLETING", 100),
            (None, _) => ("IN_QUEUE", 0),
        };
        let (file, finished_at) = match self.end {
            Some(End::File { id, at }) => (Some(id), Some(time_text(at))),
            _ => (None, None),
        };
        let completed = match step {
            Step::Completing { percent } => percent,
            _ if file.is_some() => 100,
            _ => 0,
        };
        let is_downloading = matches!(step, Step::Downloading { .. });
        let left = DOWNLOAD_SECONDS * (100 - percent) / 100;
        let error = matches!(self.end, Some(End::Failed)).then(|| self.failure_text());
        let of_torrent = |value: i64| self.is_torrent.then_some(value);
        json!({
            "availability": of_torrent(100),
            "callback_url": self.callback_url,
            "client_ip": null,
            "completion_percent": completed,
            "created_at": time_text(self.created_at),
            "created_torrent": false,
            "current_ratio": of_torrent(0),
            "down_speed": if is_downloading { size / DOWNLOAD_SECONDS } else { 0 },
            "download_id": self.id,
            "downloaded": size * percent / 100,
            "error_message": error,
            "estimated_time": is_downloading.then_some(left),
            "file_id": file,
            "finished_at": finished_at,
            "hash": null,
            "id": self.id,
            "is_private": false,
            "links": [],
            "name": self.name,
            "peers_connected": 0,
            "peers_getting_from_us": 0,
            "peers_sending_to_us": 0,
            "percent_done": percent,
            "save_parent_id": self.parent,
            "seconds_seeding": of_torrent(0),
            "simulated": false,
            "size": size,
            "source": self.source,
            "started_at": time_text(self.begins_at),
            "status": status,
            "subscription_id": null,
            "torrent_link": null,
            "tracker": null,
            "tracker_message": null,
            "type": if self.is_torrent { "TORRENT" } else { "URL" },
            "up_speed": 0,
            "uploaded": 0,
            "userfile_exists": file.is_some_and(|file| state.files.get(file).is_some()),
        })
    }
}

impl Transfers {
    fn add(
        &mut self,
        source: &str,
        torrent: Option<Bytes>,
        name: &str,
        parent: u64,
        callback_url: Option<&str>,
        now: Timestamp,
    ) -> u64 {
        self.count += 1;
        let id = 3000 + self.count;
        self.transfers.push(Transfer {
            id,
            source: source.to_owned(),
            torrent,
            name: name.to_owned(),
            is_torrent: !source.contains("://"),
            parent,
            callback_url: callback_url.map(str::to_owned),
            created_at: now,
            begins_at: now,
            end: None,
        });
        id
    }

    fn get(&self, id: u64) -> Result<&Transfer, ApiError> {
        let mut transfers = self.transfers.iter();
        transfers
            .find(|transfer| transfer.id == id)
            .ok_or_else(ApiError::not_found)
    }

    /// The bytes of the uploaded torrent files.
    pub fn stored(&self) -> usize {
        let torrents = self
            .transfers
            .iter()
            .filter_map(|transfer| transfer.torrent.as_ref());
        torrents.map(Bytes::len).sum()
    }

    pub fn clear(&mut self, active: bool, finished: bool) {
        self.remove(|transfer| {
            if transfer.end.is_some() {
                finished
            } else {
                active
            }
        });
    }

    fn remove(&mut self, is_chosen: impl Fn(&Transfer) -> bool) -> Vec<u64> {
        let removed = self
            .transfers
            .extract_if(.., |transfer| is_chosen(transfer));
        removed.map(|transfer| transfer.id).collect()
    }
}

impl State {
    /// Starts a transfer from an uploaded torrent file.
    pub fn add_torrent(&mut self, name: &str, parent: u64, torrent: Bytes, now: Timestamp) -> u64 {
        self.transfers
            .add("", Some(torrent), name, parent, None, now)
    }

    pub fn transfers_json(&self, now: Timestamp) -> impl Iterator<Item = (u64, Value)> {
        let transfers = self.transfers.transfers.iter();
        transfers.map(move |transfer| (transfer.id, transfer.json(self, now)))
    }

    pub fn transfer_json(&self, id: u64, now: Timestamp) -> Value {
        let transfer = self.transfers.get(id);
        transfer.map_or(Value::Null, |transfer| transfer.json(self, now))
    }

    /// Ends every transfer whose time has come, in the order of their ends.
    pub fn settle_transfers(&mut self, now: Timestamp) {
        let transfers = &mut self.transfers.transfers;
        let mut due: Vec<_> = transfers
            .iter_mut()
            .filter(|transfer| transfer.end.is_none() && transfer.ends_at() <= now)
            .collect();
        due.sort_by_key(|transfer| transfer.ends_at());
        for transfer in due {
            let at = transfer.ends_at();
            transfer.end = Some(if transfer.fails() {
                End::Failed
            } else {
                let parent = self.files.get(transfer.parent).map_or(ROOT, |file| file.id);
                let id = self.files.create_video(parent, &transfer.file_name(), at);
                let torrent = transfer.torrent.take();
                if self.account.is_on("history_enabled") {
                    self.history
                        .completed(id, &transfer.name, &transfer.source, torrent, at);
                }
                End::File { id, at }
            });
        }
    }
}

fn list(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let total = state.transfers.transfers.len();
    let Some(size) = page_size(call) else {
        let transfers: Vec<_> = state
            .transfers
            .transfers
            .iter()
            .map(|transfer| transfer.json(state, call.now))
            .collect();
        return ok(json!({ "transfers": transfers }));
    };
    let mut body = page(state, call, 0, size);
    body["total"] = json!(total);
    ok(body)
}

fn list_continue(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let cursor = call.form.get("cursor");
    let (start, size) = cursor
        .and_then(|cursor| cursor.strip_prefix("putemu-transfers:")?.split_once(':'))
        .and_then(|(start, size)| Some((start.parse().ok()?, size.parse().ok()?)))
        .ok_or_else(|| ApiError::not_understood(400, "BadRequest"))?;
    ok(page(state, call, start, page_size(call).unwrap_or(size)))
}

fn page(state: &State, call: &Call<'_>, start: usize, size: usize) -> Value {
    let transfers = &state.transfers.transfers;
    let end = start.saturating_add(size);
    let cursor = (end < transfers.len()).then(|| format!("putemu-transfers:{end}:{size}"));
    let newest_first = transfers.iter().rev().skip(start).take(size);
    let transfers: Vec<_> = newest_first
        .map(|transfer| transfer.json(state, call.now))
        .collect();
    json!({ "cursor": cursor, "transfers": transfers })
}

fn count(state: &mut State, _: &Call<'_>) -> Result<Reply, ApiError> {
    ok(json!({ "count": state.transfers.transfers.len() }))
}

fn details(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let transfer = state.transfers.get(call.path.id.unwrap_or_default())?;
    ok(json!({ "transfer": transfer.json(state, call.now) }))
}

fn add(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let url = call.form.get("url").map_or("", String::as_str);
    let parent = call.form.get("save_parent_id");
    let parent = parent.map(|_| number(call, "save_parent_id")).transpose()?;
    let callback_url = call.form.get("callback_url").map(String::as_str);
    let wanted = Wanted {
        url,
        parent,
        callback_url,
    };
    let id = start(state, &wanted, call.now)?;
    ok(json!({ "transfer": state.transfer_json(id, call.now) }))
}

fn add_multi(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let urls = call.form.get("urls").map_or("", String::as_str);
    let urls: Vec<Value> =
        serde_json::from_str(urls).map_err(|_| ApiError::invalid_value("urls"))?;
    if urls.len() > MADE_UP_URL_LIMIT {
        let message = "These are too many addresses at once";
        return Err(ApiError::new(403, "TOO_MANY_URLS", message));
    }
    let known = ["url", "save_parent_id", "callback_url"];
    let names = urls.iter().filter_map(Value::as_object).flatten();
    if let Some((name, _)) = names
        .into_iter()
        .find(|(name, _)| !known.contains(&&***name))
    {
        let message = format!("putemu does not know {name} of a new transfer yet");
        return Err(ApiError::unknown(message));
    }
    let wanted: Vec<_> = urls
        .iter()
        .map(|wanted| {
            let parent = &wanted["save_parent_id"];
            let callback_url = &wanted["callback_url"];
            let is_valid = (parent.is_null() || parent.is_u64())
                && (callback_url.is_null() || callback_url.is_string());
            is_valid.then(|| Wanted {
                url: wanted["url"].as_str().unwrap_or_default(),
                parent: parent.as_u64(),
                callback_url: callback_url.as_str(),
            })
        })
        .collect::<Option<_>>()
        .ok_or_else(|| ApiError::invalid_value("urls"))?;
    let (mut transfers, mut errors) = (Vec::new(), Vec::new());
    for wanted in wanted {
        match start(state, &wanted, call.now) {
            Ok(id) => transfers.push(state.transfer_json(id, call.now)),
            Err(error) => errors.push(json!({
                "error_type": error.error_type,
                "status_code": error.status,
                "url": wanted.url,
            })),
        }
    }
    ok(json!({ "errors": errors, "transfers": transfers }))
}

fn start(state: &mut State, wanted: &Wanted<'_>, now: Timestamp) -> Result<u64, ApiError> {
    let url = wanted.url.trim();
    if url.is_empty() {
        return Err(ApiError::new(400, "EMPTY_URL", "The address is empty"));
    }
    let name = name_of(url).ok_or_else(|| {
        let message = "Only links and magnet links can start a transfer";
        ApiError::new(400, "UNSUPPORTED_URI_SCHEME", message)
    })?;
    let setting = &state.account.settings["default_download_folder"];
    let parent = wanted.parent.or_else(|| setting.as_u64()).unwrap_or(ROOT);
    let parent = folder(state, parent).map_err(|error| {
        let error_type = match error.error_type {
            "NotFolder" => "PARENT_NOT_A_FOLDER",
            _ => "PARENT_NOT_FOUND",
        };
        ApiError {
            error_type,
            ..error
        }
    })?;
    let parent = parent.id;
    let callback_url = wanted.callback_url.filter(|url| !url.is_empty());
    Ok(state
        .transfers
        .add(url, None, &name, parent, callback_url, now))
}

/// The last part of the path, or the name in a magnet link.
fn name_of(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once(':')?;
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    let name = match scheme.to_lowercase().as_str() {
        "magnet" => form_urlencoded::parse(query.as_bytes())
            .find(|(name, _)| name == "dn")
            .map(|(_, name)| name.into_owned()),
        "http" | "https" => {
            let address = path.strip_prefix("//")?.trim_end_matches('/');
            // This reads the codes of a path. A plus sign is a space only in a form.
            let last = address.rsplit('/').next()?.replace('+', "%2B");
            let mut names = form_urlencoded::parse(last.as_bytes());
            names.next().map(|(name, _)| name.into_owned())
        }
        _ => return None,
    };
    let name = name.map(|name| name.replace('/', "_"));
    Some(
        name.filter(|name| !name.is_empty())
            .unwrap_or_else(|| "Download".to_owned()),
    )
}

fn cancel(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let ids = ids(call, "transfer_ids")?;
    state
        .transfers
        .remove(|transfer| ids.contains(&transfer.id));
    ok(json!({}))
}

fn clean(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let ids = ids(call, "transfer_ids")?;
    let is_chosen = |transfer: &Transfer| {
        let is_done = matches!(transfer.end, Some(End::File { .. }));
        is_done && (ids.is_empty() || ids.contains(&transfer.id))
    };
    ok(json!({ "deleted_ids": state.transfers.remove(is_chosen) }))
}

fn retry(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let id = number(call, "id")?;
    if !matches!(state.transfers.get(id)?.end, Some(End::Failed)) {
        let message = "Only a failed transfer can start again";
        return Err(ApiError::new(403, "Forbidden", message));
    }
    for transfer in &mut state.transfers.transfers {
        if transfer.id == id {
            transfer.end = None;
            transfer.begins_at = call.now;
        }
    }
    ok(json!({ "transfer": state.transfer_json(id, call.now) }))
}

fn reannounce(state: &mut State, call: &Call<'_>) -> Result<Reply, ApiError> {
    let transfer = state.transfers.get(number(call, "id")?)?;
    let refuse = |error_type, message: &str| Err(ApiError::new(400, error_type, message));
    if !transfer.is_torrent {
        return refuse("NOT_TORRENT", "The transfer is not a torrent");
    }
    if transfer.end.is_some() {
        return refuse("TORRENT_NOT_ACTIVE", "The torrent is not active");
    }
    ok(json!({}))
}
