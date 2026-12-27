use std::fmt;
use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use crate::area::{AREAS, NOT_COMPARED, NOT_SENT};
use crate::fixture::{self, CREATE_FOLDER};
use crate::putemu::{LIVE_TOKEN, Putemu, unknown};
use crate::side::{Answer, Body, Result, Side, Token, fits, key, path_shape};

/// Every form of a flag that clients and people use.
pub const FLAG_VALUES: [&str; 7] = ["1", "true", "True", "yes", "0", "false", ""];
/// Longer than every made-up limit of `putemu` for a text.
pub const LONG_TEXT: usize = 300;
/// What a reply has around its content.
const FRAME: [&str; 5] = ["breadcrumbs", "cursor", "parent", "status", "total"];
const LIVE: &str = "https://api.put.io";

type Snapshots = Vec<(String, Value)>;

/// Differences that stay for now: the question, the exact fields and the reason.
pub const OWN_WORDS: (&[&str], &str) = (
    &["body error_message"],
    "putemu says it in its own words, because this program never prints live text",
);

pub type Known = (&'static str, &'static [&'static str], &'static str);

#[derive(Debug, PartialEq, Eq)]
struct Difference {
    question: String,
    field: String,
    /// How the field differs. It never has a live value.
    what: String,
}

impl fmt::Display for Difference {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "{}: {} {}", self.question, self.field, self.what)
    }
}

pub fn live(root: &Path) -> Result<()> {
    let token = std::env::var(LIVE_TOKEN)
        .map_err(|_| "set PUTIO_TEST_TOKEN to the token of a test account")?;
    let mut live = Side::new(LIVE, &token)?;
    {
        let source = Putemu::start(root)?;
        fixture::copy(&Side::new(&source.base, &source.token)?, &mut live)?;
    }
    let putemu = Putemu::start(root)?;
    let mut ours = Side::new(&putemu.base, &putemu.token)?;
    fixture::name_files(&mut ours, 0)?;
    ours.sort_like(&live)?;

    let operations = putemu.run("operations")?;
    let (live, asked_live) = journey(&live, &operations)?;
    let (ours, mut asked) = journey(&ours, &operations)?;
    keep_answered(&mut asked, &asked_live);
    let (known, new): (Vec<_>, Vec<_>) = differences(&live, &ours)
        .into_iter()
        .partition(|difference| reason(difference).is_some());
    for difference in &known {
        println!(
            "known  {difference}: {}",
            reason(difference).unwrap_or_default()
        );
    }
    for difference in &new {
        println!("NEW    {difference}");
    }
    for (operation, option, reason) in NOT_SENT.iter().chain(NOT_COMPARED) {
        println!("not sent  {operation} {option}: {reason}");
    }
    let mut unproven = unknown(&putemu.run("log")?);
    unproven.extend(self::unproven(&operations, &asked));
    for problem in &unproven {
        println!("NEW    {problem}");
    }
    println!(
        "{} questions, {} known and {} new differences",
        live.len(),
        known.len(),
        new.len()
    );
    if new.is_empty() && unproven.is_empty() {
        Ok(())
    } else {
        Err("putemu differs".into())
    }
}

fn reason(difference: &Difference) -> Option<&'static str> {
    AREAS
        .iter()
        .flat_map(|area| area.known)
        .find(|(question, fields, _)| {
            difference.question == *question && fields.contains(&difference.field.as_str())
        })
        .map(|(_, _, reason)| *reason)
}

/// A question proves something only when both sides answered it.
fn keep_answered(asked: &mut [Asked], live: &[Asked]) {
    let mut remaining: Vec<_> = live.iter().collect();
    for ours in asked {
        let matching = remaining
            .iter()
            .position(|live| live.question == ours.question && live.method == ours.method);
        ours.answered &= matching.is_some_and(|index| remaining.remove(index).answered);
    }
}

/// What `putemu` says it can do, but the questions did not prove.
fn unproven(operations: &[Value], asked: &[Asked]) -> Vec<String> {
    let mut found = Vec::new();
    let mut not_sent = Vec::new();
    let mut unanswered = Vec::new();
    for operation in operations {
        if operation["evidence"] != "live" {
            continue;
        }
        let name = operation["name"].as_str().unwrap_or_default();
        let shape = operation["path"].as_str().unwrap_or_default();
        let proofs: Vec<_> = asked
            .iter()
            .filter(|asked| {
                asked.answered && operation["method"] == *asked.method && fits(shape, &asked.path)
            })
            .collect();
        if proofs.is_empty() {
            found.push(format!("no question covers {name}"));
            unanswered.push(name);
            continue;
        }
        for place in ["query", "form"] {
            let sent = |asked: &Asked| -> Vec<(String, String)> {
                let text = if place == "query" {
                    &asked.query
                } else {
                    &asked.form
                };
                text.split('&')
                    .map(|pair| pair.split_once('=').unwrap_or((pair, "")))
                    .map(|(name, value)| (name.to_owned(), value.to_owned()))
                    .collect()
            };
            let sent: Vec<_> = proofs.iter().map(|asked| sent(asked)).collect();
            let options = operation[place].as_object().into_iter().flatten();
            for (option, _) in options.filter(|(_, kind)| is_flag(kind)) {
                if !sent
                    .iter()
                    .any(|all| all.iter().all(|(name, _)| name != option))
                {
                    found.push(format!("no question covers {name} without {option}"));
                }
                for value in FLAG_VALUES {
                    let pair = (option.clone(), value.to_owned());
                    if !sent.iter().any(|all| all.contains(&pair)) {
                        found.push(format!("no question covers {name} with {option}={value}"));
                    }
                }
            }
            let options = operation[place].as_object().into_iter().flatten();
            for (option, kind) in options.filter(|(_, kind)| !is_flag(kind)) {
                let has = |value: Option<&str>| {
                    sent.iter().flatten().any(|(name, sent)| {
                        name == option && value.is_none_or(|value| value == sent)
                    })
                };
                if !has(None) {
                    not_sent.push(format!("{name} {option}"));
                    continue;
                }
                let values = kind["one_of"].as_array().into_iter().flatten();
                for value in values.filter_map(Value::as_str) {
                    if !has(Some(value)) {
                        not_sent.push(format!("{name} {option}={value}"));
                    }
                }
            }
        }
    }
    let excused: Vec<_> = NOT_SENT
        .iter()
        .filter(|(operation, ..)| !unanswered.contains(operation))
        .map(|(operation, option, _)| format!("{operation} {option}"))
        .collect();
    for option in not_sent.iter().filter(|option| !excused.contains(option)) {
        found.push(format!("no question covers {option}"));
    }
    for option in excused.iter().filter(|option| !not_sent.contains(option)) {
        found.push(format!("a question covers {option}, so its reason must go"));
    }
    found
}

fn is_flag(kind: &Value) -> bool {
    *kind == "flag" || *kind == "strict_flag"
}

/// Whether the known differences of a question cover all content of the reply.
fn is_excused(question: &str, reply: &Value) -> bool {
    let is_known = |field: &str| {
        let mut known = AREAS.iter().flat_map(|area| area.known);
        known.any(|(known, fields, _)| *known == question && fields.contains(&field))
    };
    let names = reply["body"].as_object().into_iter().flatten();
    let mut content = names
        .map(|(name, _)| name)
        .filter(|name| !FRAME.contains(&name.as_str()))
        .peekable();
    is_known("body")
        || content.peek().is_some() && content.all(|name| is_known(&format!("body {name}")))
}

fn differences(live: &Snapshots, ours: &Snapshots) -> Vec<Difference> {
    let mut found = Vec::new();
    for ((question, live), (other, ours)) in live.iter().zip(ours) {
        if question != other {
            found.push(Difference {
                question: question.clone(),
                field: "question".to_owned(),
                what: "is not the same on both sides".to_owned(),
            });
            continue;
        }
        let mut fields = Vec::new();
        compare("", live, ours, &mut fields);
        found.extend(fields.into_iter().map(|(field, what)| Difference {
            question: question.clone(),
            field,
            what,
        }));
    }
    if live.len() != ours.len() {
        found.push(Difference {
            question: "all questions".to_owned(),
            field: "number".to_owned(),
            what: "is not the same on both sides".to_owned(),
        });
    }
    found
}

fn compare(field: &str, live: &Value, ours: &Value, found: &mut Vec<(String, String)>) {
    let below = |name: &str| format!("{field} {name}").trim_start().to_owned();
    match (live, ours) {
        (Value::Object(live), Value::Object(ours)) => {
            for name in live
                .keys()
                .chain(ours.keys().filter(|name| !live.contains_key(*name)))
            {
                match (live.get(name), ours.get(name)) {
                    (Some(live), Some(ours)) => compare(&below(name), live, ours, found),
                    (Some(_), None) => found.push((below(name), "is missing in putemu".to_owned())),
                    _ => found.push((below(name), "is only in putemu".to_owned())),
                }
            }
        }
        (Value::Array(live), Value::Array(ours)) => {
            if live.len() != ours.len() {
                found.push((
                    field.to_owned(),
                    format!("has {} items, putemu has {}", live.len(), ours.len()),
                ));
            }
            for (index, (live, ours)) in live.iter().zip(ours).enumerate() {
                compare(&below(&index.to_string()), live, ours, found);
            }
        }
        _ if live == ours => {}
        // Our own words for a time, a file or a key hold nothing of the account.
        (Value::String(text), _) if is_own_word(text) => {
            found.push((field.to_owned(), format!("is {text}, putemu has {ours}")));
        }
        (Value::String(url), _) if url.starts_with("<put.io>/") => {
            found.push((
                field.to_owned(),
                format!("is like {}, putemu has {ours}", url_shape(url)),
            ));
        }
        _ if kind(live) == kind(ours) => found.push((
            field.to_owned(),
            format!("has another value, putemu has {ours}"),
        )),
        _ => found.push((
            field.to_owned(),
            format!("is {} live and {} in putemu", kind(live), kind(ours)),
        )),
    }
}

/// Numbers the keys again, because a question can leave a part of the reply out.
fn number_keys(value: &mut Value, keys: &mut Vec<String>) {
    match value {
        Value::Object(object) => object
            .values_mut()
            .for_each(|value| number_keys(value, keys)),
        Value::Array(items) => items.iter_mut().for_each(|value| number_keys(value, keys)),
        Value::String(text) => {
            let Some((before, rest)) = text.split_once("<key ") else {
                return;
            };
            let Some((old, after)) = rest.split_once('>') else {
                return;
            };
            *text = format!("{before}{}{after}", key(old, keys));
        }
        _ => {}
    }
}

fn is_own_word(text: &str) -> bool {
    let known = ["<time ", "<key ", "<Films", "<Shows", "<Scratch"];
    known.iter().any(|start| text.starts_with(start)) && text.find('>') == Some(text.len() - 1)
}

/// The path without keys, and the names of the options without their values.
fn url_shape(url: &str) -> String {
    let (path, query) = url.split_once('?').unwrap_or((url, ""));
    let names: Vec<_> = query
        .split('&')
        .filter_map(|pair| Some(pair.split_once('=')?.0))
        .collect();
    format!("{} with {names:?}", path_shape(path))
}

fn kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "text",
        Value::Array(_) => "a list",
        Value::Object(_) => "an object",
    }
}

/// Keeps the names and types of account data, never the data.
pub fn types(value: &Value) -> Value {
    match value {
        Value::Object(object) => object
            .iter()
            .map(|(name, value)| (name.clone(), types(value)))
            .collect(),
        Value::Array(items) => items.first().map_or(json!([]), |item| json!([types(item)])),
        other => json!(kind(other)),
    }
}

/// A request whose reply was compared.
#[derive(Clone, Debug)]
struct Asked {
    question: String,
    method: String,
    path: String,
    query: String,
    form: String,
    /// Whether the reply was a success with content that no known difference
    /// covers. An error proves only the error.
    answered: bool,
}

pub struct Questions<'a> {
    pub side: &'a Side,
    /// What `putemu operations` says.
    operations: &'a [Value],
    pub answers: Snapshots,
    asked: Vec<Asked>,
}

impl Questions<'_> {
    /// Every value that `putemu` knows for an option.
    pub fn values(&self, operation: &str, option: &str) -> Result<Vec<String>> {
        let known = self.operations.iter().find(|one| one["name"] == operation);
        let known = known.ok_or("no such operation")?;
        let kind = [&known["query"][option], &known["form"][option]]
            .into_iter()
            .find_map(|kind| kind["one_of"].as_array());
        let values = kind.ok_or("the option has no list of values")?;
        let values = values.iter().filter_map(Value::as_str);
        Ok(values.map(str::to_owned).collect())
    }

    fn add(
        &mut self,
        question: &str,
        (method, path, form): (&str, &str, &str),
        answer: &Answer,
        change: impl FnOnce(&mut Value),
    ) {
        let (address, query) = path.split_once('?').unwrap_or((path, ""));
        let path = match address.split_once("://") {
            Some((_, rest)) => rest.find('/').map_or("", |start| &rest[start..]),
            None => address,
        };
        let mut plain = self.side.plain(answer);
        change(&mut plain);
        self.asked.push(Asked {
            question: question.to_owned(),
            method: method.to_owned(),
            path: path.to_owned(),
            query: query.to_owned(),
            form: form.to_owned(),
            answered: (200..400).contains(&answer.status) && !is_excused(question, &plain),
        });
        number_keys(&mut plain, &mut Vec::new());
        self.answers.push((question.to_owned(), plain));
    }

    pub fn get(&mut self, question: &str, path: &str) -> Result<Answer> {
        self.send(question, "GET", path, Token::Account, &[])
    }

    pub fn send(
        &mut self,
        question: &str,
        method: &str,
        path: &str,
        token: Token<'_>,
        headers: &[(&str, &str)],
    ) -> Result<Answer> {
        let answer = self.side.send(method, path, token, headers, Body::None)?;
        self.add(question, (method, path, ""), &answer, |_| {});
        Ok(answer)
    }

    pub fn post(&mut self, question: &str, path: &str, form: &str) -> Result<Answer> {
        let answer = self.side.post(path, form)?;
        self.add(question, ("POST", path, form), &answer, |_| {});
        Ok(answer)
    }

    pub fn upload(
        &mut self,
        question: &str,
        parent: u64,
        name: &str,
        change: impl FnOnce(&mut Value),
    ) -> Result<()> {
        let url = self.side.upload_url();
        let content = include_bytes!("../../crates/putemu/assets/counter.srt");
        let body = Body::Upload {
            parent,
            name,
            content,
        };
        let answer = self.side.send("POST", &url, Token::Account, &[], body)?;
        if let Ok(sent) = answer.json() {
            self.side.name(fixture::id(&sent["file"])?, name);
        }
        let form = format!("parent_id={parent}&filename={name}&file={name}");
        self.add(question, ("POST", &url, &form), &answer, change);
        Ok(())
    }

    /// Uploads a copy of a sample in two pieces, and asks in between how far it came.
    pub fn tus(&mut self, parent: u64, name: &str) -> Result<()> {
        let content = include_bytes!("../../crates/putemu/assets/counter.srt");
        let length = content.len();
        let (start, end) = content.split_at(length / 2);
        let begun = self.tus_part(
            "begin a tus upload",
            ("POST", &self.side.tus_url()),
            Body::Begin {
                parent,
                name,
                length,
            },
        )?;
        let address = begun.headers.get("location").ok_or("no upload began")?;
        let rest = |offset, content| Body::Rest { offset, content };
        for (question, method, body) in [
            ("send half of a tus upload", "PATCH", rest(0, start)),
            ("ask how far a tus upload came", "HEAD", Body::None),
            ("send a wrong part of a tus upload", "PATCH", rest(1, b"x")),
            (
                "send the rest of a tus upload",
                "PATCH",
                rest(start.len(), end),
            ),
        ] {
            let answer = self.tus_part(question, (method, address), body)?;
            if let Some(id) = answer.headers.get("putio-file-id") {
                self.side.name(id.parse()?, name);
                self.get("the file of a tus upload", &format!("/v2/files/{id}"))?;
            }
        }
        Ok(())
    }

    fn tus_part(
        &mut self,
        question: &str,
        (method, url): (&str, &str),
        body: Body<'_>,
    ) -> Result<Answer> {
        let answer = self.side.send(method, url, Token::Account, &[], body)?;
        let form = if method == "PATCH" { "body=x" } else { "" };
        self.add(question, (method, url, form), &answer, |plain| {
            let has = |name| answer.headers.contains_key(name);
            plain["headers"]["location"] = json!(has("location"));
            plain["body"] = json!({ "makes_a_file": has("putio-file-id") });
        });
        Ok(answer)
    }

    /// Makes a folder, and calls it by its path on both sides.
    pub fn create(&mut self, question: &str, parent: u64, path: &str) -> Result<u64> {
        let name = path.rsplit('/').next().unwrap_or(path);
        let form = format!("name={name}&parent_id={parent}");
        let answer = self.side.post(CREATE_FOLDER, &form)?;
        let id = fixture::id(&answer.json()?["file"])?;
        self.side.name(id, path);
        self.add(question, ("POST", CREATE_FOLDER, &form), &answer, |_| {});
        Ok(id)
    }

    /// put.io sorts files of the same second by name, so a question about the
    /// order of dates must not depend on the speed of the network.
    pub fn next_second(&self) {
        std::thread::sleep(Duration::from_millis(1100));
    }

    /// Compares only what `change` leaves of the reply.
    pub fn part(
        &mut self,
        question: &str,
        path: &str,
        change: impl FnOnce(&mut Value),
    ) -> Result<()> {
        let answer = self.side.get(path)?;
        self.add(question, ("GET", path, ""), &answer, change);
        Ok(())
    }

    pub fn post_part(
        &mut self,
        question: &str,
        path: &str,
        form: &str,
        change: impl FnOnce(&mut Value),
    ) -> Result<()> {
        let answer = self.side.post(path, form)?;
        self.add(question, ("POST", path, form), &answer, change);
        Ok(())
    }

    /// For replies with account data: compares the shape of the body.
    pub fn shape(&mut self, question: &str, path: &str) -> Result<()> {
        self.part(question, path, |plain| {
            plain["body"] = types(&plain["body"])
        })
    }
}

fn journey(side: &Side, operations: &[Value]) -> Result<(Snapshots, Vec<Asked>)> {
    let mut ask = Questions {
        side,
        operations,
        answers: Vec::new(),
        asked: Vec::new(),
    };
    fixture::make_missing(side)?;
    for area in AREAS {
        (area.ask)(&mut ask)?;
    }
    Ok((ask.answers, ask.asked))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshots() -> Snapshots {
        let putemu = Putemu::start(crate::root()).unwrap();
        let mut side = Side::new(&putemu.base, &putemu.token).unwrap();
        fixture::name_files(&mut side, 0).unwrap();
        let operations = putemu.run("operations").unwrap();
        let (answers, asked) = journey(&side, &operations).unwrap();
        let log = putemu.run("log").unwrap();
        assert_eq!(unknown(&log), Vec::<String>::new());
        assert_eq!(unproven(&operations, &asked), Vec::<String>::new());
        for (drop, problem) in [
            (
                (|asked| asked.query.contains("breadcrumbs=yes")) as fn(&Asked) -> bool,
                "files.list with breadcrumbs=yes",
            ),
            (
                |asked| asked.path == "/v2/account/info" && !asked.query.contains("pas="),
                "account.info without pas",
            ),
            (|asked| asked.path == "/v2/config", "config"),
            (
                |asked| {
                    asked
                        .path
                        .strip_prefix("/v2/files/")
                        .is_some_and(|id| id.parse::<u64>().is_ok())
                },
                "files.details",
            ),
        ] {
            let mut fewer = asked.clone();
            for asked in fewer.iter_mut().filter(|asked| drop(asked)) {
                asked.answered = false;
            }
            let found = unproven(&operations, &fewer);
            let problem = format!("no question covers {problem}");
            assert!(found.contains(&problem), "{problem}: {found:?}");
        }
        let mut fewer = asked.clone();
        fewer.retain(|asked| asked.path != "/v2/files/move");
        assert_eq!(
            unproven(&operations, &fewer),
            ["no question covers files.move"]
        );
        let mut live = asked.clone();
        live.insert(0, asked[0].clone());
        live[0].question = "another page".to_owned();
        live.retain(|live| live.question != "config");
        let config = asked.iter().find(|item| item.question == "config").unwrap();
        let mut other = config.clone();
        other.method = "DELETE".to_owned();
        live.push(other);
        let mut both = asked;
        keep_answered(&mut both, &live);
        assert_eq!(unproven(&operations, &both), ["no question covers config"]);
        answers
    }

    fn answer<'a>(snapshots: &'a mut Snapshots, question: &str) -> &'a mut Value {
        &mut snapshots
            .iter_mut()
            .find(|(name, _)| name == question)
            .unwrap()
            .1
    }

    fn lines(live: &Snapshots, ours: &Snapshots) -> Vec<String> {
        differences(live, ours)
            .iter()
            .map(Difference::to_string)
            .collect()
    }

    #[test]
    fn finds_a_wrong_answer() {
        let good = snapshots();
        assert_eq!(lines(&good, &snapshots()), Vec::<String>::new());

        let mut renamed = good.clone();
        renamed[0].0 = "another question".to_owned();
        assert_eq!(differences(&good, &renamed)[0].field, "question");

        let mut value = good.clone();
        answer(&mut value, "list a folder")["body"]["files"][0]["file_type"] = json!("FILE");
        assert_eq!(
            lines(&good, &value),
            ["list a folder: body files 0 file_type has another value, putemu has \"FILE\""]
        );

        let mut missing = good.clone();
        let file = &mut answer(&mut missing, "list a folder")["body"]["files"][0];
        file.as_object_mut().unwrap().remove("crc32");
        assert_eq!(
            lines(&good, &missing),
            ["list a folder: body files 0 crc32 is missing in putemu"]
        );

        let mut ignored = good.clone();
        *answer(&mut ignored, "list a video + stream_url_parent=1") =
            answer(&mut ignored, "list a video").clone();
        assert_eq!(
            lines(&good, &ignored),
            ["list a video + stream_url_parent=1: body parent stream_url is missing in putemu"]
        );

        let mut order = good.clone();
        let files = &mut answer(&mut order, "list a folder")["body"]["files"];
        files.as_array_mut().unwrap().reverse();
        assert!(!differences(&good, &order).is_empty());
    }

    #[test]
    fn a_known_difference_covers_only_its_own_fields() {
        let ours = snapshots();
        let mut live = ours.clone();
        let last = answer(&mut live, "next video after the last one");
        last["status"] = json!(200);
        last["body"] = json!({ "status": "OK", "next_file": {} });
        let found = differences(&live, &ours);
        assert!(!found.is_empty());
        for difference in &found {
            assert!(reason(difference).is_some(), "{difference}");
        }

        let last = answer(&mut live, "next video after the last one");
        last["headers"]["content-type"] = json!("text/html");
        last["body"]["more"] = json!(1);
        let new: Vec<_> = differences(&live, &ours)
            .into_iter()
            .filter(|difference| reason(difference).is_none())
            .map(|difference| difference.field)
            .collect();
        assert_eq!(new, ["body more", "headers content-type"]);
    }
}
