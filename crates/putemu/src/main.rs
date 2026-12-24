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
use std::io::Write;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use clap::{Parser, Subcommand};
use serde_json::{Value, json};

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
        /// stall_after=1000, change_byte=1000, lose_reply or hold.
        /// For an upload also stop_upload_after=1000
        #[arg(verbatim_doc_comment)]
        effect: String,
        /// How many requests it acts on. Without it, all of them
        #[arg(long)]
        times: Option<u32>,
    },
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
            times,
        } => fault(&cli, operation, effect, *times),
        Command::Reset => reset(&cli),
        Command::Close => close(&cli),
        Command::Approve { code } => approve(&cli, code),
        Command::Log { unknown } => show_log(&cli, *unknown),
        Command::Operations => {
            show_operations(cli.json);
            Ok(())
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("putemu: {error}");
            ExitCode::FAILURE
        }
    }
}

#[tokio::main]
async fn start(cli: &Cli, options: &world::Options) -> Result<(), Box<dyn Error>> {
    let mut secret = [0; 32];
    getrandom::fill(&mut secret)?;
    let secret: String = secret.iter().map(|byte| format!("{byte:02x}")).collect();
    let unknown = Arc::new(AtomicU64::new(0));
    let app = App::new(secret, watcher(cli.json, Arc::clone(&unknown)));
    let started = control::open(&app, cli.port, options.clone())?;
    if cli.json {
        println!("{started}");
    } else {
        show_world(&started);
        if !options.approve_codes {
            println!("Sign in a device with: putemu approve CODE");
        }
        println!();
    }
    stopped().await;
    let _ = tokio::time::timeout(LAST_REPLIES, app.close()).await;
    let unknown = unknown.load(Ordering::Relaxed);
    if unknown > 0 && !cli.json {
        println!("\n{unknown} requests had a part that putemu does not know.");
    }
    Ok(())
}

/// Prints each request, with the port of its world when it is not the first one.
fn watcher(json: bool, unknown: Arc<AtomicU64>) -> Watcher {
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
        // Nobody has to read the output. A closed pipe must not break a request.
        let _ = writeln!(std::io::stdout(), "{text}");
    })
}

fn show_world(started: &Value) {
    let text = |name: &str| started[name].as_str().unwrap_or_default().to_owned();
    println!("put.io API emulator runs at {}", text("url"));
    println!("Signed-in token: {}", text("token"));
    println!("Play a video in your browser: {}", text("video"));
}

fn make_world(cli: &Cli, options: &world::Options) -> Result<(), Box<dyn Error>> {
    let started = Running::find(cli.port)?.call("POST", "world", &json!(options).to_string())?;
    if cli.json {
        println!("{started}");
    } else {
        show_world(&started);
    }
    Ok(())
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

fn fault(
    cli: &Cli,
    operation: &str,
    effect: &str,
    times: Option<u32>,
) -> Result<(), Box<dyn Error>> {
    let effect = match effect.split_once('=') {
        Some((name, value)) => json!({ name: value.parse::<u64>()? }),
        None => json!(effect),
    };
    let fault = json!({ "operation": operation, "effect": effect, "times": times });
    let reply = Running::find(cli.port)?.call("POST", "fault", &fault.to_string())?;
    if cli.json {
        println!("{reply}");
    } else {
        println!("{operation} is broken now. End it with: putemu reset");
    }
    Ok(())
}

fn reset(cli: &Cli) -> Result<(), Box<dyn Error>> {
    let reply = Running::find(cli.port)?.call("POST", "reset", "")?;
    if cli.json {
        println!("{reply}");
    } else {
        println!("The emulator on port {} is new again", cli.port);
    }
    Ok(())
}

fn close(cli: &Cli) -> Result<(), Box<dyn Error>> {
    let reply = Running::find(cli.port)?.call("POST", "close", "")?;
    if cli.json {
        println!("{reply}");
    } else {
        println!("The emulator on port {} is closed", cli.port);
    }
    Ok(())
}

fn approve(cli: &Cli, code: &str) -> Result<(), Box<dyn Error>> {
    let reply =
        Running::find(cli.port)?.call("POST", "approve", &json!({ "code": code }).to_string())?;
    if cli.json {
        println!("{reply}");
    } else {
        println!("Signed in the device with code {code}");
    }
    Ok(())
}

fn show_log(cli: &Cli, only_unknown: bool) -> Result<(), Box<dyn Error>> {
    let reply = Running::find(cli.port)?.call("GET", "log", "")?;
    let requests = reply["requests"].as_array().map_or(&[][..], Vec::as_slice);
    for entry in requests {
        if only_unknown && entry["unknown"] != true {
            continue;
        }
        if cli.json {
            println!("{entry}");
        } else {
            println!("{}", line(entry));
        }
    }
    let dropped = reply["dropped"].as_u64().unwrap_or(0);
    if dropped > 0 {
        eprintln!("putemu: {dropped} older requests are gone from the log");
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
    line
}

fn show_operations(json: bool) {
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
            println!("{entry}");
        } else {
            let evidence = format!("{:?}", operation.evidence).to_lowercase();
            println!(
                "{evidence:10} {:28} {method:6} {}",
                operation.name, operation.path
            );
        }
    }
}
