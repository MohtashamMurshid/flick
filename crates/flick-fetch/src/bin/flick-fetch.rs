//! Development diagnostic for link downloads: video pages through yt-dlp and
//! files over HTTPS, using the same adapter as the desktop. No GUI or libmpv.

use anyhow::{Context, Result};
use clap::{Parser, Subcommand, ValueEnum};
use flick_fetch::{self as fetch, FetchUpdate, WebLink, archive, ytdlp::Tools};
use serde::Serialize;
use std::{io::Write, path::PathBuf};
use tokio_util::sync::CancellationToken;

#[derive(Parser)]
#[command(
    name = "flick-fetch",
    version,
    about = "Flick link-download diagnostic: video pages via yt-dlp, files over HTTPS"
)]
struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Show the yt-dlp and FFmpeg that page downloads would use.
    Tools,
    /// Install yt-dlp or FFmpeg into Flick's tools folder as the desktop app
    /// does (`FLICK_DATA_DIR` picks the data folder), printing the path.
    Install { program: Program },
    /// List an Internet Archive item's video files and default selection.
    Archive { identifier: String },
    /// Download a link into a folder, printing one JSON update per line.
    /// Archive item pages download their default files. Ctrl+C cancels and
    /// removes partial files.
    Get {
        link: String,
        #[arg(long)]
        dest: PathBuf,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum Program {
    #[value(name = "yt-dlp")]
    Ytdlp,
    #[value(name = "ffmpeg")]
    Ffmpeg,
}

#[tokio::main(worker_threads = 2)]
async fn main() -> Result<()> {
    let args = Args::parse();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "error".into()),
        )
        .with_writer(std::io::stderr)
        .init();
    match args.command {
        Command::Tools => {
            let tools = Tools::discover()?;
            print(&serde_json::json!({"yt_dlp": tools.ytdlp, "ffmpeg": tools.ffmpeg}))
        }
        Command::Install { program } => {
            let cancel = CancellationToken::new();
            // A line per tenth downloaded, on stderr.
            let mut tenth = None;
            let progress = |done: u64, total: Option<u64>| {
                let now = total
                    .filter(|total| *total > 0)
                    .map(|total| done * 10 / total);
                if now.is_some() && now != tenth {
                    tenth = now;
                    eprintln!("{done} of {} bytes", total.unwrap_or_default());
                }
            };
            let path = match program {
                Program::Ytdlp => fetch::ytdlp::install(&cancel, progress).await?,
                Program::Ffmpeg => fetch::ffmpeg::install(&cancel, progress).await?,
            };
            print(&serde_json::json!({ "installed": path }))
        }
        Command::Archive { identifier } => print(&archive::resolve(&identifier).await?),
        Command::Get { link, dest } => {
            let link = fetch::web_link(&link).context("Enter an http or https link")??;
            let source = match link {
                WebLink::Archive(identifier) => {
                    let item = archive::resolve(&identifier).await?;
                    item.source(item.preferred())?
                }
                link => link.source().context("Unsupported link")?,
            };
            let cancel = CancellationToken::new();
            let interrupt = cancel.clone();
            tokio::spawn(async move {
                if tokio::signal::ctrl_c().await.is_ok() {
                    interrupt.cancel();
                }
            });
            let mut output = Ok(());
            let result = fetch::fetch(source, &dest, &cancel, |update| {
                if output.is_ok() {
                    output = print(&update);
                }
            })
            .await;
            output?;
            match result {
                Ok(_) => print(&FetchUpdate::Done),
                Err(_) if cancel.is_cancelled() => {
                    print(&FetchUpdate::Cancelled)?;
                    std::process::exit(130);
                }
                Err(error) => Err(error),
            }
        }
    }
}

fn print(value: &impl Serialize) -> Result<()> {
    let mut stdout = std::io::stdout().lock();
    serde_json::to_writer(&mut stdout, value)?;
    writeln!(stdout)?;
    stdout.flush()?;
    Ok(())
}
