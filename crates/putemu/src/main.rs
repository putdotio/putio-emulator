mod api;
mod area;
mod control;
mod fault;
mod log;
mod media;
mod operation;
mod server;
mod world;

use std::error::Error;
use std::fs;
use std::io::Write;
use std::net::{Ipv4Addr, SocketAddr};
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use clap::{Parser, Subcommand};
use serde_json::{Value, json};
use tokio::net::TcpListener;

use area::files::SAMPLE_VIDEO;
use area::playback;
use control::Running;
use log::Log;
use operation::Options;
use server::App;
use world::{Setup, World};

const DEFAULT_PORT: u16 = 7888;
/// A video that still streams must not keep a stopped putemu alive.
const LAST_REPLIES: Duration = Duration::from_secs(1);

/// A put.io you can run on your own machine
#[derive(Parser)]
#[command(version, arg_required_else_help = true)]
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
    /// Start put.io on this machine and show its requests
    Start {
        /// Sign in every device without `putemu approve`
        #[arg(long)]
        approve_codes: bool,
    },
    /// Sign in the device that shows this code
    Approve { code: String },
    /// Show the requests so far
    Log {
        /// Show only requests and options that putemu does not know
        #[arg(long)]
        unknown: bool,
    },
    /// List what putemu can answer and how each answer was checked
    Operations,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let result = match &cli.command {
        Command::Start { approve_codes } => start(&cli, *approve_codes),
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
async fn start(cli: &Cli, approve_codes: bool) -> Result<(), Box<dyn Error>> {
    let wanted = SocketAddr::from((Ipv4Addr::LOCALHOST, cli.port));
    let listener = TcpListener::bind(wanted)
        .await
        .map_err(|error| format!("cannot use port {}: {error}", cli.port))?;
    let address = listener.local_addr()?;
    let mut secret = [0; 32];
    getrandom::fill(&mut secret)?;
    let secret: String = secret.iter().map(|byte| format!("{byte:02x}")).collect();
    let state = Running {
        address,
        secret: secret.clone(),
    }
    .save()?;

    let json = cli.json;
    let setup = Setup::new(address, approve_codes);
    let url = format!("http://{address}");
    let video = playback::content_url(&url, &setup, SAMPLE_VIDEO);
    if json {
        println!(
            "{}",
            json!({ "url": url, "token": setup.token, "video": video })
        );
    } else {
        println!("put.io runs at {url}");
        println!("Signed-in token: {}", setup.token);
        println!("Play a video in your browser: {video}");
        if !approve_codes {
            println!("Sign in a device with: putemu approve CODE");
        }
        println!();
    }
    let app = Arc::new(App {
        world: Mutex::new(World::new(setup)),
        log: Mutex::new(Log::default()),
        faults: Mutex::new(Vec::new()),
        secret,
        watcher: Box::new(move |entry| {
            let entry = json!(entry);
            let text = if json {
                entry.to_string()
            } else {
                line(&entry)
            };
            // Nobody has to read the output. A closed pipe must not break a request.
            let _ = writeln!(std::io::stdout(), "{text}");
        }),
    });
    let (stop, stopping) = tokio::sync::oneshot::channel::<()>();
    let serving = server::serve(listener, Arc::clone(&app), async {
        let _ = stopping.await;
    });
    let served = tokio::select! {
        served = serving => served,
        () = async {
            stopped().await;
            let _ = stop.send(());
            tokio::time::sleep(LAST_REPLIES).await;
        } => Ok(()),
    };
    fs::remove_file(state)?;
    served?;
    let unknown = server::lock(&app.log)
        .entries()
        .filter(|entry| entry.is_unknown())
        .count();
    if unknown > 0 && !json {
        println!("\n{unknown} requests had a path or an option that putemu does not know.");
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
        let options = entry["unknown_options"]
            .as_array()
            .is_some_and(|names| !names.is_empty());
        if only_unknown && !entry["operation"].is_null() && !options {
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
    let mut line = format!("{} {:4} ", entry["status"], text("method"));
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
