//! `shojid`, the shoji daemon.

use std::path::PathBuf;

use anyhow::Context;
use clap::Parser;
use shoji_daemon::{Daemon, DaemonLock, init_logging, mark_inherited_fds_cloexec};
use shoji_protocol::{BUILD_ID, Channel, DEFAULT_CHANNEL, DaemonPaths};
use tokio::signal::unix::{SignalKind, signal};
use tracing::info;
use tracing::level_filters::LevelFilter;

/// The shoji daemon: it owns every pane's program and terminal state.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Which installation this daemon serves: dev or release.
    #[arg(long, default_value = DEFAULT_CHANNEL)]
    channel: Channel,
    /// Keep the lock and socket here instead of the channel's usual place.
    #[arg(long, requires = "log_dir")]
    state_dir: Option<PathBuf>,
    /// Write logs here instead of the channel's usual place.
    #[arg(long, requires = "state_dir")]
    log_dir: Option<PathBuf>,
    /// The least severe level logged: error, warn, info, debug or trace.
    #[arg(long, default_value = "info")]
    log_level: LevelFilter,
}

fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    mark_inherited_fds_cloexec().context("can't make inherited descriptors close-on-exec")?;
    let paths = match (args.state_dir, args.log_dir) {
        (Some(state_dir), Some(log_dir)) => DaemonPaths::new(state_dir, log_dir),
        _ => DaemonPaths::for_channel(args.channel),
    }?;
    // The lock comes first, so a daemon that isn't going to run never touches the log.
    let _lock = DaemonLock::acquire(&paths)?;
    let _log = init_logging(&paths, args.log_level)?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("shojid-worker")
        .build()
        .context("can't start the async runtime")?;
    runtime.block_on(run(args.channel, &paths))
}

async fn run(channel: Channel, paths: &DaemonPaths) -> anyhow::Result<()> {
    let mut terminate = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    info!(%channel, pid = std::process::id(), build = BUILD_ID, "daemon started");
    let daemon = Daemon::bind(paths)?;
    daemon
        .run(async {
            tokio::select! {
                _ = terminate.recv() => {}
                _ = interrupt.recv() => {}
            }
        })
        .await;
    info!("daemon stopped");
    Ok(())
}
