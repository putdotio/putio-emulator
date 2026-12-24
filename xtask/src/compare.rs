use std::collections::BTreeSet;
use std::fmt;
use std::path::Path;

use serde_json::{Value, json};

use crate::area::AREAS;
use crate::fixture;
use crate::putemu::{LIVE_TOKEN, Putemu};
use crate::side::{Answer, Result, Side, Token, fits};

/// Every form of a flag that clients and people use.
pub const FLAG_VALUES: [&str; 7] = ["1", "true", "True", "yes", "0", "false", ""];
const LIVE: &str = "https://api.put.io";

type Snapshots = Vec<(String, Value)>;

/// Differences that stay for now: the question, the exact fields and the reason.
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

    let (live, _) = journey(&live)?;
    let (ours, asked) = journey(&ours)?;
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
    let unproven = unproven(&putemu, &asked)?;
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

/// What `putemu` says it can do, but the questions did not prove.
fn unproven(putemu: &Putemu, asked: &[String]) -> Result<Vec<String>> {
    let log = putemu.run("log")?;
    let mut found = Vec::new();
    for entry in &log {
        if entry["operation"].is_null() || entry["unknown_options"] != json!([]) {
            found.push(format!(
                "{} {} has unknown options {}",
                entry["method"], entry["path"], entry["unknown_options"]
            ));
        }
    }
    let seen: BTreeSet<_> = log
        .iter()
        .filter_map(|entry| entry["operation"].as_str())
        .collect();
    for operation in putemu.run("operations")? {
        if operation["evidence"] != "live" {
            continue;
        }
        let name = operation["name"].as_str().unwrap_or_default();
        if !seen.contains(name) {
            found.push(format!("no question covers {name}"));
        }
        let shape = operation["path"].as_str().unwrap_or_default();
        let options = operation["query"].as_object().into_iter().flatten();
        for (option, _) in options.filter(|(_, kind)| *kind == "flag" || *kind == "strict_flag") {
            for value in FLAG_VALUES {
                let pair = format!("{option}={value}");
                let covered = asked.iter().any(|path| {
                    path.split_once('?').is_some_and(|(path, query)| {
                        fits(shape, path) && query.split('&').any(|other| other == pair)
                    })
                });
                if !covered {
                    found.push(format!("no question covers {name} with {pair}"));
                }
            }
        }
    }
    Ok(found)
}

fn differences(live: &Snapshots, ours: &Snapshots) -> Vec<Difference> {
    let mut found = Vec::new();
    for ((question, live), (_, ours)) in live.iter().zip(ours) {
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

pub struct Questions<'a> {
    pub side: &'a Side,
    pub answers: Snapshots,
    /// Every path that a question asked with `GET`.
    asked: Vec<String>,
}

impl Questions<'_> {
    pub fn add(&mut self, question: &str, answer: &Answer) {
        self.answers
            .push((question.to_owned(), self.side.plain(answer)));
    }

    pub fn get(&mut self, question: &str, path: &str) -> Result<Answer> {
        let answer = self.side.get(path)?;
        self.asked.push(path.to_owned());
        self.add(question, &answer);
        Ok(answer)
    }

    pub fn send(
        &mut self,
        question: &str,
        method: &str,
        path: &str,
        token: Token<'_>,
        headers: &[(&str, &str)],
    ) -> Result<Answer> {
        let answer = self.side.send(method, path, token, headers, None)?;
        self.add(question, &answer);
        Ok(answer)
    }

    pub fn post(&mut self, question: &str, path: &str, form: &str) -> Result<Answer> {
        let answer = self.side.post(path, form)?;
        self.add(question, &answer);
        Ok(answer)
    }

    /// For replies with account data: compares the shape of the body.
    pub fn shape(&mut self, question: &str, path: &str) -> Result<()> {
        let mut plain = self.side.plain(&self.side.get(path)?);
        plain["body"] = types(&plain["body"]);
        self.asked.push(path.to_owned());
        self.answers.push((question.to_owned(), plain));
        Ok(())
    }
}

fn journey(side: &Side) -> Result<(Snapshots, Vec<String>)> {
    let mut ask = Questions {
        side,
        answers: Vec::new(),
        asked: Vec::new(),
    };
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
        let (answers, asked) = journey(&side).unwrap();
        assert_eq!(unproven(&putemu, &asked).unwrap(), Vec::<String>::new());
        let fewer: Vec<_> = asked
            .into_iter()
            .filter(|path| !path.ends_with("breadcrumbs=yes"))
            .collect();
        assert_eq!(
            unproven(&putemu, &fewer).unwrap(),
            ["no question covers files.list with breadcrumbs=yes"]
        );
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
