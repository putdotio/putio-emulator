mod api;
mod area;
mod control;
mod fault;
mod log;
mod media;
mod operation;
mod server;
mod situation;
mod updates;
mod upload;
mod visitor;
mod world;

use std::error::Error;
use std::fmt::{self, Display, Formatter};
use std::io::{self, Write};
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use clap::{Parser, Subcommand};
use serde_json::{Value, json};
use tokio::sync::oneshot;

use control::Running;
use operation::Options;
use server::{App, Watcher};

/// A release sets its version when it is built.
const VERSION: &str = match option_env!("PUTEMU_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};
const DEFAULT_PORT: u16 = 7888;
/// A video that still streams must not keep a stopped putemu alive.
const LAST_REPLIES: Duration = Duration::from_secs(1);
/// For a reader that is slow. One that sleeps gets no more.
const LAST_LINES: Duration = Duration::from_secs(1);

/// An offline put.io API emulator for building and testing clients
#[derive(Parser)]
#[command(version = VERSION, arg_required_else_help = true)]
#[command(after_help = "Limits, sizes and dates are made up.")]
struct Cli {
    /// Print JSON, one object per line
    #[arg(long, global = true)]
    json: bool,
    /// The port that putemu uses
    #[arg(long, global = true, default_value_t = DEFAULT_PORT)]
    port: u16,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Start the emulator on this machine and show its requests
    Start(world::Options),
    /// Make another emulator in the running putemu, with its own port and token
    World(world::Options),
    /// Break the replies of one operation, for example: fault files.list status=503
    Fault {
        /// A name from `putemu operations`
        operation: String,
        /// status=503, delay_ms=500, bytes_per_second=50000, cut_after=1000,
        /// stall_after=1000, change_byte=1000, lose_reply, hold or hold_reply.
        /// For files.hls, file_not_reachable returns 503 with FILE_NOT_REACHABLE.
        /// For an upload also stop_upload_after=1000
        #[arg(verbatim_doc_comment)]
        effect: String,
        /// Send Retry-After with a status fault, in whole seconds (0 or more)
        #[arg(long)]
        retry_after_seconds: Option<u32>,
        /// Act only on this file, or on the list of this folder
        #[arg(long)]
        file: Option<u64>,
        /// Act only on this HLS video, audio or subtitle segment. The first one is 1
        #[arg(long)]
        segment: Option<usize>,
        /// How many requests it acts on. Without it, all of them
        #[arg(long)]
        times: Option<u32>,
    },
    /// Refuse every link to a file so far, and give the account a new download token
    ExpireLinks,
    /// End every open reply and start this emulator again
    Reset,
    /// End an emulator that `putemu world` made, and free its port
    Close,
    /// Sign in the device that shows this code
    Approve { code: String },
    /// Show the requests so far
    Log {
        /// Show only requests and options that putemu does not know
        #[arg(long)]
        unknown: bool,
    },
    /// List what putemu can answer and how each answer was checked
    ///
    /// live        Compared with the answers of put.io
    /// documented  Written from public documentation, not compared
    /// assumed     Not checked
    #[command(verbatim_doc_comment)]
    Operations,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match &cli.command {
        Command::Start(options) => start(&cli, options),
        Command::World(options) => make_world(&cli, options),
        Command::Fault {
            operation,
            effect,
            retry_after_seconds,
            file,
            segment,
            times,
        } => {
            let target = json!({
                "file": file, "segment": segment, "times": times,
                "retry_after_seconds": retry_after_seconds
            });
            fault(&cli, operation, effect, target)
        }
        Command::ExpireLinks => expire_links(&cli),
        Command::Reset => reset(&cli),
        Command::Close => close(&cli),
        Command::Approve { code } => approve(&cli, code),
        Command::Log { unknown } => show_log(&cli, *unknown),
        Command::Operations => show_operations(cli.json),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) if error.is::<ReaderLeft>() => ExitCode::SUCCESS,
        Err(error) => {
            warn(&error);
            ExitCode::FAILURE
        }
    }
}

/// Whoever read the output closed it, as `head` does. That is no failure.
#[derive(Debug)]
struct ReaderLeft;

impl Display for ReaderLeft {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str("nobody reads the output")
    }
}

impl Error for ReaderLeft {}

/// Prints a line. `println!` would panic when the reader has left.
fn say(text: impl Display) -> Result<(), Box<dyn Error>> {
    match writeln!(io::stdout(), "{text}") {
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Err(ReaderLeft.into()),
        other => Ok(other?),
    }
}

/// A warning that nobody can read is lost.
fn warn(text: impl Display) {
    let _ = writeln!(io::stderr(), "putemu: {text}");
}

#[tokio::main]
async fn start(cli: &Cli, options: &world::Options) -> Result<(), Box<dyn Error>> {
    let mut secret = [0; 32];
    getrandom::fill(&mut secret)?;
    let secret: String = secret.iter().map(|byte| format!("{byte:02x}")).collect();
    let unknown = Arc::new(AtomicU64::new(0));
    let (lines, waiting) = mpsc::channel();
    let app = App::new(
        secret,
        watcher(cli.json, Arc::clone(&unknown), lines.clone()),
    );
    let (port, started) = control::open(&app, cli.port, options.clone())?;
    let shown = show_start(cli, options, port, &started);
    let mut printed = print_all(waiting);
    let mut has_reader = shown.is_ok();
    if has_reader {
        tokio::select! {
            () = stopped() => {}
            _ = &mut printed => has_reader = false,
        }
    }
    let _ = tokio::time::timeout(LAST_REPLIES, app.close()).await;
    shown?;
    let _ = lines.send(None);
    if !has_reader || tokio::time::timeout(LAST_LINES, printed).await.is_err() {
        return Ok(());
    }
    let unknown = unknown.load(Ordering::Relaxed);
    if unknown > 0 && !cli.json {
        say(format_args!(
            "\n{unknown} requests had a part that putemu does not know."
        ))?;
    }
    Ok(())
}

fn show_start(
    cli: &Cli,
    options: &world::Options,
    port: u16,
    started: &Value,
) -> Result<(), Box<dyn Error>> {
    if cli.json {
        return say(started);
    }
    show_world(started)?;
    if !options.approve_codes {
        say(format_args!(
            "Sign in a device with: putemu approve CODE --port {port}"
        ))?;
    }
    say("")
}

/// Prints lines on a thread of its own, because a reader that is slow or asleep must not hold
/// back the replies. It ends after the last line, or when nobody reads the output anymore.
fn print_all(lines: mpsc::Receiver<Option<String>>) -> oneshot::Receiver<()> {
    let (end, ended) = oneshot::channel();
    thread::spawn(move || {
        while let Ok(Some(line)) = lines.recv() {
            if say(line).is_err_and(|error| error.is::<ReaderLeft>()) {
                break;
            }
        }
        let _ = end.send(());
    });
    ended
}

/// Prints each request, with the port of its world when it is not the first one.
fn watcher(json: bool, unknown: Arc<AtomicU64>, lines: mpsc::Sender<Option<String>>) -> Watcher {
    Box::new(move |setup, entry| {
        unknown.fetch_add(u64::from(entry.unknown), Ordering::Relaxed);
        let mut entry = json!(entry);
        let text = if json {
            entry["url"] = json!(setup.url());
            entry.to_string()
        } else if setup.number == 1 {
            line(&entry)
        } else {
            format!("[{}] {}", setup.address.port(), line(&entry))
        };
        let _ = lines.send(Some(text));
    })
}

fn show_world(started: &Value) -> Result<(), Box<dyn Error>> {
    let text = |name: &str| started[name].as_str().unwrap_or_default().to_owned();
    say(format_args!("put.io API emulator runs at {}", text("url")))?;
    say(format_args!("Signed-in token: {}", text("token")))?;
    say(format_args!(
        "Play a video in your browser: {}",
        text("video")
    ))
}

fn make_world(cli: &Cli, options: &world::Options) -> Result<(), Box<dyn Error>> {
    let started = Running::find(cli.port)?.call("POST", "world", &json!(options).to_string())?;
    if cli.json {
        say(started)
    } else {
        show_world(&started)
    }
}

async fn stopped() {
    let interrupt = tokio::signal::ctrl_c();
    #[cfg(unix)]
    {
        let terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate());
        if let Ok(mut terminate) = terminate {
            tokio::select! {
                _ = interrupt => {}
                _ = terminate.recv() => {}
            }
            return;
        }
    }
    let _ = interrupt.await;
}

fn fault(cli: &Cli, operation: &str, effect: &str, mut fault: Value) -> Result<(), Box<dyn Error>> {
    let effect = match effect.split_once('=') {
        Some((name, value)) => json!({ name: value.parse::<u64>()? }),
        None => json!(effect),
    };
    fault["operation"] = json!(operation);
    fault["effect"] = effect;
    let reply = Running::find(cli.port)?.call("POST", "fault", &fault.to_string())?;
    if cli.json {
        say(reply)
    } else {
        say(format_args!(
            "{operation} is broken now. End it with: putemu reset --port {}",
            cli.port
        ))
    }
}

fn expire_links(cli: &Cli) -> Result<(), Box<dyn Error>> {
    let reply = Running::find(cli.port)?.call("POST", "links/expire", "")?;
    if cli.json {
        say(reply)
    } else {
        say(format_args!(
            "The links to files on port {} no longer work",
            cli.port
        ))
    }
}

fn reset(cli: &Cli) -> Result<(), Box<dyn Error>> {
    let reply = Running::find(cli.port)?.call("POST", "reset", "")?;
    if cli.json {
        say(reply)
    } else {
        say(format_args!(
            "The emulator on port {} is new again",
            cli.port
        ))
    }
}

fn close(cli: &Cli) -> Result<(), Box<dyn Error>> {
    let reply = Running::find(cli.port)?.call("POST", "close", "")?;
    if cli.json {
        say(reply)
    } else {
        say(format_args!("The emulator on port {} is closed", cli.port))
    }
}

fn approve(cli: &Cli, code: &str) -> Result<(), Box<dyn Error>> {
    let reply =
        Running::find(cli.port)?.call("POST", "approve", &json!({ "code": code }).to_string())?;
    if cli.json {
        say(reply)
    } else {
        say(format_args!("Signed in the device with code {code}"))
    }
}

fn show_log(cli: &Cli, only_unknown: bool) -> Result<(), Box<dyn Error>> {
    let reply = Running::find(cli.port)?.call("GET", "log", "")?;
    let requests = reply["requests"].as_array().map_or(&[][..], Vec::as_slice);
    for entry in requests {
        if only_unknown && entry["unknown"] != true {
            continue;
        }
        if cli.json {
            say(entry)?;
        } else {
            say(line(entry))?;
        }
    }
    let dropped = reply["dropped"].as_u64().unwrap_or(0);
    if dropped > 0 {
        warn(format_args!(
            "{dropped} older requests are gone from the log"
        ));
    }
    Ok(())
}

fn line(entry: &Value) -> String {
    let text = |name: &str| entry[name].as_str().unwrap_or_default().to_owned();
    let status = entry["status"].as_u64();
    let status = status.map_or("---".to_owned(), |status| status.to_string());
    let mut line = format!("{status} {:4} ", text("method"));
    match entry["operation"].as_str() {
        Some(operation) => line += operation,
        None => line += &format!("{}  <- putemu does not know this request", text("path")),
    }
    if let Some(file) = entry["file"].as_u64() {
        line += &format!(" {file}");
    }
    if let Some(segment) = entry["segment"].as_u64() {
        line += &format!(" segment {segment}");
    }
    let options: Vec<_> = entry["unknown_options"]
        .as_array()
        .map_or(&[][..], Vec::as_slice)
        .iter()
        .filter_map(Value::as_str)
        .collect();
    if !options.is_empty() {
        line += &format!("  <- putemu ignored {}", options.join(", "));
    } else if entry["unknown"] == true && !entry["operation"].is_null() {
        line += "  <- putemu does not know a part of this request";
    }
    match &entry["fault"] {
        Value::Null => {}
        Value::String(fault) => line += &format!("  <- fault {fault}"),
        fault => {
            for (name, value) in fault.as_object().into_iter().flatten() {
                line += &format!("  <- fault {name}={value}");
            }
        }
    }
    line
}

fn show_operations(json: bool) -> Result<(), Box<dyn Error>> {
    for operation in area::operations() {
        let method = operation.method.name();
        if json {
            let options = |options: Options| -> serde_json::Map<_, _> {
                options
                    .iter()
                    .map(|(name, kind)| ((*name).to_owned(), json!(kind)))
                    .collect()
            };
            let entry = json!({
                "name": operation.name,
                "query": options(operation.query),
                "form": options(operation.form),
                "method": method,
                "path": operation.path,
                "evidence": operation.evidence,
            });
            say(entry)?;
        } else {
            let evidence = format!("{:?}", operation.evidence).to_lowercase();
            say(format_args!(
                "{evidence:10} {:28} {method:6} {}",
                operation.name, operation.path
            ))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use clap::CommandFactory;
    use serde_json::json;

    use super::Cli;
    use crate::fault::Effect;

    #[test]
    fn the_help_of_fault_names_every_effect() {
        let mut cli = Cli::command();
        let help = cli.find_subcommand_mut("fault").unwrap();
        let help = help.render_long_help().to_string();
        let words: HashSet<_> = help
            .split(|letter: char| !letter.is_ascii_lowercase() && letter != '_')
            .collect();
        // The error for a wrong name lists the names that fit.
        let error = serde_json::from_value::<Effect>(json!("nope")).unwrap_err();
        let error = error.to_string();
        let effects: Vec<_> = error.split('`').skip(3).step_by(2).collect();
        assert!(effects.contains(&"hold"), "{error}");
        for effect in effects {
            assert!(words.contains(effect), "the help does not name {effect}");
        }
    }
}
