//! Build, test and check tasks for shoji, behind `cargo xtask`.
//!
//! [`Workspace`] is the entry point: each task is one method on it. Tasks resolve the
//! pinned toolchain first and stop with [`Error::Prerequisites`] if anything is missing,
//! so a build never fails halfway for a reason `cargo xtask doctor` could have named.
//!
//! The rules this crate implements are written down in `docs/workflow/build.md`.

mod build_id;
mod bundle;
mod codegen;
mod error;
mod output;
mod process;
mod shaders;
mod toolchain;
mod vendored;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub use build_id::{Channel, Profile};
pub use error::Error;
pub use output::report_failure;

use build_id::BuildId;
use bundle::BundleSpec;
use process::Invocation;
use toolchain::{CargoTool, SANITIZER_TOOLCHAIN, Toolchain};

/// How long the Swift tests may run before they count as hung and are stopped.
///
/// They take about a second; a test blocked in a system call would otherwise stall
/// the check forever. Rust tests get the same protection per test from nextest's
/// `slow-timeout` in `.config/nextest.toml`.
const SWIFT_TEST_LIMIT: Duration = Duration::from_mins(5);

/// The environment variable that gives the Swift tests the `shojid` to run, so the
/// client's tests talk to a real daemon.
const DAEMON_ENV: &str = "SHOJI_DAEMON_EXECUTABLE";

/// What to build: which installation the build belongs to, and how to optimize it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuildOptions {
    /// The installation the build belongs to.
    pub channel: Channel,
    /// The compiler optimization profile.
    pub profile: Profile,
}

/// The shoji repository, and every task that can be run on it.
pub struct Workspace {
    root: PathBuf,
}

impl Workspace {
    /// Returns the workspace this `xtask` binary was built from.
    ///
    /// # Panics
    ///
    /// Panics if the `xtask` crate has been moved out of the workspace root.
    pub fn locate() -> Self {
        let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let root = manifest_dir
            .parent()
            .expect("the xtask crate lives one level below the workspace root");
        Self {
            root: root.to_path_buf(),
        }
    }

    /// Checks every prerequisite and prints a report, with a fix for each problem.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Prerequisites`] if any check failed.
    pub fn doctor(&self) -> Result<(), Error> {
        let diagnosis = Toolchain::diagnose();
        output::diagnosis(&diagnosis);
        if diagnosis.is_healthy() {
            Ok(())
        } else {
            Err(Error::Prerequisites)
        }
    }

    /// Installs the pinned build tools into `.tools/`, skipping any already installed, and
    /// fetches the pinned Swift packages, so builds after it need no network.
    ///
    /// Xcode is the one prerequisite this can't install; `doctor` explains how.
    ///
    /// # Errors
    ///
    /// Returns an error if an installation fails.
    pub fn setup(&self) -> Result<(), Error> {
        toolchain::install_pinned_tools(&self.root)?;
        self.doctor()?;
        let toolchain = Toolchain::resolve()?;
        output::step("Fetching the pinned Swift packages");
        toolchain
            .xcrun("swift")
            .args(["package", "resolve"])
            .args(swift_package_args(&self.root, Profile::Debug))
            .run()
    }

    /// Regenerates every committed generated file, such as the libghostty bindings.
    ///
    /// # Errors
    ///
    /// Returns an error if a prerequisite is missing or a generator fails.
    pub fn codegen(&self) -> Result<(), Error> {
        let toolchain = Toolchain::resolve()?;
        codegen::regenerate(&toolchain, &self.root)
    }

    /// Builds the app bundle and returns its path.
    ///
    /// The bundle is assembled next to its final location and moved into place only
    /// once it's complete and signed, so a failed build never leaves a broken bundle.
    ///
    /// # Errors
    ///
    /// Returns an error if a prerequisite is missing or any build step fails.
    pub fn build(&self, options: BuildOptions) -> Result<PathBuf, Error> {
        let toolchain = Toolchain::resolve()?;
        self.build_bundle(&toolchain, options)
    }

    /// Builds the app bundle, then launches it.
    ///
    /// # Errors
    ///
    /// Returns an error if the build fails or the app can't be opened.
    pub fn run(&self, options: BuildOptions) -> Result<(), Error> {
        let bundle = self.build(options)?;
        Invocation::new("open").arg(&bundle).run()
    }

    /// Runs every Rust and Swift test.
    ///
    /// # Errors
    ///
    /// Returns an error if a prerequisite is missing or any test fails.
    pub fn test(&self) -> Result<(), Error> {
        let toolchain = Toolchain::resolve()?;
        self.run_tests(&toolchain)
    }

    /// Runs every Rust test under AddressSanitizer, with the pinned nightly toolchain, then
    /// every Swift test under AddressSanitizer and again under ThreadSanitizer.
    ///
    /// Slower than `test`, so it isn't part of `check`. Run it for any change to `unsafe`
    /// code, FFI, Swift concurrency or the renderer (docs/rust/unsafe-and-ffi.md,
    /// docs/swift/tooling.md).
    ///
    /// # Errors
    ///
    /// Returns an error if a prerequisite is missing or any test fails.
    pub fn sanitize(&self) -> Result<(), Error> {
        let toolchain = Toolchain::resolve()?;
        output::step("Testing Rust under AddressSanitizer");
        Invocation::new("rustup")
            .args(["run", SANITIZER_TOOLCHAIN, "cargo", "test", "--workspace", "--locked"])
            // An explicit target keeps the sanitizer flags off build scripts and proc macros.
            .args(["--target", "aarch64-apple-darwin", "--target-dir"])
            .arg(self.root.join("target/asan"))
            .env("RUSTFLAGS", "-Zsanitizer=address")
            .env("RUSTDOCFLAGS", "-Zsanitizer=address")
            .current_dir(&self.root)
            .run()?;
        let build_id = BuildId::read(&self.root)?;
        for sanitizer in [SwiftSanitizer::Address, SwiftSanitizer::Thread] {
            self.test_swift(&toolchain, &build_id, Some(sanitizer))?;
        }
        output::success("No memory errors or data races found");
        Ok(())
    }

    /// Fuzzes every target in `fuzz/` for `seconds` each, with debug assertions on.
    ///
    /// Each target's corpus grows in `target/fuzz/corpus/` across runs. An input that
    /// crashes is saved in `target/fuzz/artifacts/` and should become a regression test.
    ///
    /// # Errors
    ///
    /// Returns an error if a prerequisite is missing or a target crashes.
    pub fn fuzz(&self, seconds: u32) -> Result<(), Error> {
        let toolchain = Toolchain::resolve()?;
        let fuzz_dir = self.root.join("fuzz");
        let out_dir = self.root.join("target/fuzz");
        let targets = toolchain
            .cargo_tool(CargoTool::Fuzz)
            .arg("list")
            .arg("--fuzz-dir")
            .arg(&fuzz_dir)
            .current_dir(&self.root)
            .read()?;
        for target in targets.lines() {
            output::step(&format!("Fuzzing {target} for {seconds} s"));
            let corpus = out_dir.join("corpus").join(target);
            let artifacts = out_dir.join("artifacts").join(target);
            for dir in [&corpus, &artifacts] {
                fs::create_dir_all(dir).map_err(|source| Error::Io {
                    action: "creating",
                    path: dir.clone(),
                    source,
                })?;
            }
            toolchain
                .cargo_tool(CargoTool::Fuzz)
                .args(["run", target, "--debug-assertions"])
                // Without AddressSanitizer: libghostty, most of the code under test, isn't
                // instrumented, and shoji-vt's unsafe code runs under it in `sanitize`.
                // ASan also slows a run about 17-fold, and on macOS its memory grows with
                // every input until libFuzzer stops the run as out of memory.
                .args(["--sanitizer", "none", "--fuzz-dir"])
                .arg(&fuzz_dir)
                .arg("--target-dir")
                .arg(&out_dir)
                .arg(&corpus)
                .arg("--")
                .arg(format!("-max_total_time={seconds}"))
                // libFuzzer takes the last value, so this overrides cargo-fuzz's own.
                .arg(format!("-artifact_prefix={}/", artifacts.display()))
                .current_dir(&self.root)
                .run()?;
        }
        output::success("No crashes found");
        Ok(())
    }

    /// Runs every check in the definition of done, fastest first.
    ///
    /// CI, once there is one, runs exactly this and nothing else.
    ///
    /// # Errors
    ///
    /// Returns an error at the first check that fails.
    pub fn check(&self) -> Result<(), Error> {
        let toolchain = Toolchain::resolve()?;

        output::step("Checking formatting");
        self.cargo().args(["fmt", "--all", "--check"]).run()?;
        toolchain
            .xcrun("swift")
            .args(["format", "lint", "--strict", "--recursive"])
            .args(self.swift_sources())
            .run()?;

        output::step("Checking generated code is up to date");
        codegen::verify(&toolchain, &self.root)?;

        output::step("Linting Rust");
        self.cargo()
            .args(["clippy", "--workspace", "--all-targets", "--all-features"])
            .args(["--locked", "--", "-D", "warnings"])
            .run()?;

        output::step("Checking dependencies");
        toolchain
            .cargo_tool(CargoTool::Deny)
            .args(["--workspace", "check"])
            .current_dir(&self.root)
            .run()?;

        self.run_tests(&toolchain)?;

        let options = BuildOptions {
            channel: Channel::Dev,
            profile: Profile::Debug,
        };
        self.build_bundle(&toolchain, options)?;
        output::success("All checks passed");
        Ok(())
    }

    /// Builds, assembles and signs the bundle for `options` with a verified toolchain.
    fn build_bundle(&self, toolchain: &Toolchain, options: BuildOptions) -> Result<PathBuf, Error> {
        let build_id = BuildId::read(&self.root)?;
        output::step(&format!("Building shoji {build_id} ({options})"));

        let app_executable = self.build_swift_app(toolchain, options.profile)?;
        let (daemon_executable, cli_executable) =
            self.build_rust_helpers(&build_id, options.channel, options.profile)?;
        let shader_library = shaders::compile(toolchain, &self.root)?;
        let spec = BundleSpec {
            channel: options.channel,
            build_id,
            app_executable,
            daemon_executable,
            cli_executable,
            shader_library,
        };
        let bundle = bundle::assemble(&spec, &self.bundle_dir(options))?;
        output::success(&format!("Built {}", bundle.display()));
        Ok(bundle)
    }

    /// Removes all build output: Cargo's, SwiftPM's and the app bundles.
    ///
    /// The pinned tools in `.tools/` are kept.
    ///
    /// # Errors
    ///
    /// Returns an error if the build directory can't be removed.
    pub fn clean(&self) -> Result<(), Error> {
        output::step("Removing build output");
        self.cargo().arg("clean").run()
    }

    fn run_tests(&self, toolchain: &Toolchain) -> Result<(), Error> {
        // Tested with the stamp a dev build gets, so building the bundle afterwards
        // doesn't rebuild what the tests built.
        let build_id = BuildId::read(&self.root)?;
        output::step("Testing Rust");
        stamp(
            toolchain.cargo_tool(CargoTool::Nextest),
            &build_id,
            Channel::Dev,
        )
        .args(["run", "--workspace", "--locked"])
        .current_dir(&self.root)
        .run()?;
        stamp(self.cargo(), &build_id, Channel::Dev)
            .args(["test", "--doc", "--workspace", "--locked"])
            .run()?;

        self.test_swift(toolchain, &build_id, None)
    }

    /// Runs every Swift test, built with `sanitizer` if one is given, against a debug
    /// daemon stamped with `build_id`.
    fn test_swift(
        &self,
        toolchain: &Toolchain,
        build_id: &BuildId,
        sanitizer: Option<SwiftSanitizer>,
    ) -> Result<(), Error> {
        let shader_library = shaders::compile(toolchain, &self.root)?;
        let (daemon, _) = self.build_rust_helpers(build_id, Channel::Dev, Profile::Debug)?;
        let package_args = match sanitizer {
            None => {
                output::step("Testing Swift");
                swift_package_args(&self.root, Profile::Debug)
            }
            Some(sanitizer) => {
                output::step(&format!("Testing Swift under {}", sanitizer.title()));
                sanitized_swift_package_args(&self.root, sanitizer)
            }
        };
        // Building first keeps a slow cold build out of the tests' time limit.
        toolchain
            .xcrun("swift")
            .args(["build", "--build-tests"])
            .args(&package_args)
            .run()?;
        toolchain
            .xcrun("swift")
            .args(["test", "--skip-build"])
            .args(&package_args)
            .env(shaders::LIBRARY_ENV, shader_library)
            .env(DAEMON_ENV, daemon)
            .run_within(SWIFT_TEST_LIMIT)
    }

    /// Builds the Swift app executable and returns its path.
    fn build_swift_app(&self, toolchain: &Toolchain, profile: Profile) -> Result<PathBuf, Error> {
        const PRODUCT: &str = "ShojiApp";
        toolchain
            .xcrun("swift")
            .args(["build", "--product", PRODUCT])
            .args(swift_package_args(&self.root, profile))
            .run()?;
        let bin_dir = toolchain
            .xcrun("swift")
            .args(["build", "--show-bin-path"])
            .args(swift_package_args(&self.root, profile))
            .read()?;
        Ok(PathBuf::from(bin_dir).join(PRODUCT))
    }

    /// Builds the daemon and CLI executables, stamped with `build_id` and `channel`, and
    /// returns their paths, in that order.
    fn build_rust_helpers(
        &self,
        build_id: &BuildId,
        channel: Channel,
        profile: Profile,
    ) -> Result<(PathBuf, PathBuf), Error> {
        let mut cargo = stamp(self.cargo(), build_id, channel).args([
            "build",
            "--locked",
            "--package",
            "shoji-daemon",
            "--package",
            "shoji-cli",
            "--bins",
        ]);
        if profile == Profile::Release {
            cargo = cargo.arg("--release");
        }
        cargo.run()?;
        let bin_dir = self.root.join("target").join(profile.to_string());
        Ok((bin_dir.join("shojid"), bin_dir.join("shoji")))
    }

    /// The Swift files and folders that formatting covers.
    fn swift_sources(&self) -> Vec<PathBuf> {
        ["app/Package.swift", "app/Sources", "app/Tests"]
            .iter()
            .map(|path| self.root.join(path))
            .collect()
    }

    fn bundle_dir(&self, options: BuildOptions) -> PathBuf {
        self.root
            .join("target/bundle")
            .join(format!("{}-{}", options.channel, options.profile))
    }

    /// The `cargo` that is running this task, in the workspace.
    fn cargo(&self) -> Invocation {
        Invocation::new(toolchain::cargo_path()).current_dir(&self.root)
    }
}

/// `cargo`, with the build id and channel that `shoji-protocol` compiles into the daemon
/// and CLI (its `BUILD_ID` and `DEFAULT_CHANNEL`).
fn stamp(cargo: Invocation, build_id: &BuildId, channel: Channel) -> Invocation {
    cargo
        .env("SHOJI_BUILD_ID", build_id.to_string())
        .env("SHOJI_CHANNEL", channel.name())
}

/// Removes `dir` and everything in it, if it exists.
fn remove_dir_if_present(dir: &Path) -> Result<(), Error> {
    match fs::remove_dir_all(dir) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(Error::Io {
            action: "removing",
            path: dir.to_path_buf(),
            source: error,
        }),
        _ => Ok(()),
    }
}

/// Creates `dir` and any missing parents.
fn create_dir_all(dir: &Path) -> Result<(), Error> {
    fs::create_dir_all(dir).map_err(|source| Error::Io {
        action: "creating",
        path: dir.to_path_buf(),
        source,
    })
}

/// Arguments that point SwiftPM at the app package in `root`, keep its output under
/// `target/`, and keep the packages it fetches in `.tools/`, where `setup` puts them and
/// `clean` leaves them.
pub(crate) fn swift_package_args(root: &Path, profile: Profile) -> Vec<String> {
    let configuration = match profile {
        Profile::Debug => "debug",
        Profile::Release => "release",
    };
    package_args(root, "target/swift", configuration)
}

/// A sanitizer the Swift tests can be built with. Each needs its own build: they can't
/// be combined, and instrumented objects can't be mixed with plain ones.
#[derive(Debug, Clone, Copy)]
enum SwiftSanitizer {
    Address,
    Thread,
}

impl SwiftSanitizer {
    /// The name `swift build --sanitize` takes.
    fn name(self) -> &'static str {
        match self {
            Self::Address => "address",
            Self::Thread => "thread",
        }
    }

    fn title(self) -> &'static str {
        match self {
            Self::Address => "AddressSanitizer",
            Self::Thread => "ThreadSanitizer",
        }
    }
}

/// Like [`swift_package_args`] for a debug build, but instrumented with `sanitizer` and
/// kept in its own directory under `target/`.
fn sanitized_swift_package_args(root: &Path, sanitizer: SwiftSanitizer) -> Vec<String> {
    let name = sanitizer.name();
    let mut args = package_args(root, &format!("target/swift-{name}"), "debug");
    args.push(format!("--sanitize={name}"));
    args
}

fn package_args(root: &Path, scratch: &str, configuration: &str) -> Vec<String> {
    vec![
        "--package-path".into(),
        root.join("app").display().to_string(),
        "--scratch-path".into(),
        root.join(scratch).display().to_string(),
        "--cache-path".into(),
        toolchain::tools_dir().join("swiftpm").display().to_string(),
        "--configuration".into(),
        configuration.into(),
    ]
}
