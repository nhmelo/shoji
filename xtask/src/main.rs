//! `cargo xtask`: the command-line entry point for building, testing and checking shoji.
//!
//! Run `cargo xtask --help` for the list of tasks. All logic lives in the `xtask`
//! library; this binary only parses arguments and reports the outcome.

use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};
use xtask::{BuildOptions, Channel, Profile, Workspace};

/// Builds, tests and checks shoji. See docs/workflow/build.md.
#[derive(Parser)]
#[command(name = "cargo xtask", version, about)]
struct Cli {
    #[command(subcommand)]
    task: Task,
}

#[derive(Subcommand)]
enum Task {
    /// Checks every prerequisite and prints how to fix each problem.
    Doctor,
    /// Installs the pinned build tools into `.tools/`.
    Setup,
    /// Builds and signs the app bundle.
    Build(BuildArgs),
    /// Builds the app bundle, then launches it.
    Run(BuildArgs),
    /// Regenerates committed generated code, such as the libghostty bindings.
    Codegen,
    /// Runs every Rust and Swift test.
    Test,
    /// Runs the tests under sanitizers: Rust and Swift under AddressSanitizer, Swift under
    /// ThreadSanitizer (for changes to unsafe code, FFI, concurrency or the renderer).
    Sanitize,
    /// Fuzzes every target in `fuzz/` (for changes to code that parses outside bytes).
    Fuzz {
        /// How long to fuzz each target.
        #[arg(long, default_value_t = 60)]
        seconds: u32,
    },
    /// Runs everything in the definition of done: formatting, lints, tests and a build.
    Check,
    /// Removes all build output.
    Clean,
}

#[derive(Args)]
struct BuildArgs {
    /// Build with optimizations.
    #[arg(long)]
    release: bool,

    /// Which installation the build belongs to: `dev` or `release`.
    #[arg(long, default_value_t = Channel::Dev)]
    channel: Channel,
}

impl BuildArgs {
    fn options(&self) -> BuildOptions {
        BuildOptions {
            channel: self.channel,
            profile: if self.release {
                Profile::Release
            } else {
                Profile::Debug
            },
        }
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let workspace = Workspace::locate();
    let outcome = match cli.task {
        Task::Doctor => workspace.doctor(),
        Task::Setup => workspace.setup(),
        Task::Build(args) => workspace.build(args.options()).map(|_| ()),
        Task::Run(args) => workspace.run(args.options()),
        Task::Codegen => workspace.codegen(),
        Task::Test => workspace.test(),
        Task::Sanitize => workspace.sanitize(),
        Task::Fuzz { seconds } => workspace.fuzz(seconds),
        Task::Check => workspace.check(),
        Task::Clean => workspace.clean(),
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            xtask::report_failure(&error);
            ExitCode::FAILURE
        }
    }
}
