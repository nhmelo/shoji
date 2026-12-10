//! The tools the build depends on: where they are, and whether they're the pinned
//! versions.
//!
//! The Rust toolchain is pinned by `rust-toolchain.toml` and enforced by rustup, so it
//! isn't checked here. Everything else is: the host, Xcode (which can't be installed for
//! the user), and everything `cargo xtask setup` installs: the Cargo tools in `.tools/bin`,
//! the [`Vendored`] downloads, and the nightly toolchain used for sanitizer runs.

use std::path::{Path, PathBuf};

use crate::Error;
use crate::output;
use crate::process::Invocation;
use crate::vendored::{Installed, Vendored};

/// The nightly Rust used only by `cargo xtask sanitize`, because sanitizers are unstable.
/// Bump deliberately, in its own change.
pub(crate) const SANITIZER_TOOLCHAIN: &str = "nightly-2026-12-01";

/// The oldest Xcode the build supports.
///
/// The app targets macOS 26; shoji is developed and tested with this
/// Xcode and newer.
const MIN_XCODE: XcodeVersion = XcodeVersion {
    major: 27,
    minor: 0,
};

/// Tools built from crates.io, each installed at an exact version into `.tools/bin`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CargoTool {
    /// Runs Rust tests, each in its own process.
    Nextest,
    /// Checks dependency licenses, advisories and sources.
    Deny,
    /// Generates the libghostty bindings in `shoji-vt-sys`.
    Bindgen,
    /// Builds and runs the fuzz targets in `fuzz/`.
    Fuzz,
}

impl CargoTool {
    const ALL: [Self; 4] = [Self::Nextest, Self::Deny, Self::Bindgen, Self::Fuzz];

    /// The crate that provides the tool.
    fn package(self) -> &'static str {
        match self {
            Self::Nextest => "cargo-nextest",
            Self::Deny => "cargo-deny",
            Self::Bindgen => "bindgen-cli",
            Self::Fuzz => "cargo-fuzz",
        }
    }

    /// The installed binary's name, which is also the first word of its `--version` report.
    fn binary(self) -> &'static str {
        match self {
            Self::Nextest => "cargo-nextest",
            Self::Deny => "cargo-deny",
            Self::Bindgen => "bindgen",
            Self::Fuzz => "cargo-fuzz",
        }
    }

    /// The pinned version. Bump deliberately, in its own change.
    fn version(self) -> &'static str {
        match self {
            Self::Nextest => "0.9.152",
            Self::Deny => "0.22.3",
            Self::Bindgen => "0.73.2",
            Self::Fuzz => "0.13.2",
        }
    }

    /// For Cargo subcommands, the subcommand name the binary expects first when it isn't
    /// launched through `cargo`.
    fn subcommand(self) -> Option<&'static str> {
        match self {
            Self::Nextest => Some("nextest"),
            Self::Deny => Some("deny"),
            Self::Bindgen => None,
            Self::Fuzz => Some("fuzz"),
        }
    }
}

/// The resolved, verified toolchain. Only exists when every prerequisite is met.
pub(crate) struct Toolchain {
    /// The active Xcode's `Contents/Developer` directory.
    developer_dir: PathBuf,
    /// That Xcode's macOS SDK. Set explicitly because `xcrun` can otherwise pick the
    /// Command Line Tools SDK even when Xcode is selected.
    sdk_path: PathBuf,
    /// The `.tools/` directory holding everything `setup` installs.
    tools_dir: PathBuf,
}

impl Toolchain {
    /// Checks every prerequisite of the workspace.
    pub(crate) fn diagnose() -> Diagnosis {
        let mut checks = vec![check_host()];
        let (xcode, developer_dir) = check_xcode();
        checks.push(xcode);
        if let Some(dir) = &developer_dir {
            checks.push(check_swift_format(dir));
            checks.push(check_metal(dir));
        }
        let tools_dir = tools_dir();
        checks.extend(
            CargoTool::ALL
                .iter()
                .map(|&tool| check_cargo_tool(&tools_dir, tool)),
        );
        checks.extend(
            Vendored::ALL
                .iter()
                .map(|&vendored| check_vendored(&tools_dir, vendored)),
        );
        checks.push(check_sanitizer_toolchain());
        Diagnosis {
            checks,
            developer_dir,
        }
    }

    /// Returns the toolchain if every prerequisite is met; otherwise prints the
    /// diagnosis and fails.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Prerequisites`] if any check fails.
    pub(crate) fn resolve() -> Result<Self, Error> {
        let diagnosis = Self::diagnose();
        if !diagnosis.is_healthy() {
            output::diagnosis(&diagnosis);
            return Err(Error::Prerequisites);
        }
        let developer_dir = diagnosis
            .developer_dir
            .expect("a healthy diagnosis has found Xcode's developer directory");
        let sdk_path = Invocation::new("xcrun")
            .env("DEVELOPER_DIR", &developer_dir)
            .args(["--sdk", "macosx", "--show-sdk-path"])
            .read()?
            .into();
        Ok(Self {
            developer_dir,
            sdk_path,
            tools_dir: tools_dir(),
        })
    }

    /// Prepares to run an Xcode tool (`swift`, `metal`, …) from the verified Xcode and its
    /// macOS SDK, whatever `xcode-select` currently points at.
    pub(crate) fn xcrun(&self, tool: &str) -> Invocation {
        Invocation::new("xcrun")
            .env("DEVELOPER_DIR", &self.developer_dir)
            .env("SDKROOT", &self.sdk_path)
            .arg(tool)
    }

    /// The verified Xcode's macOS SDK.
    pub(crate) fn sdk_path(&self) -> &Path {
        &self.sdk_path
    }

    /// Prepares to run a pinned Cargo tool. Bindgen gets the verified Xcode's libclang.
    pub(crate) fn cargo_tool(&self, tool: CargoTool) -> Invocation {
        let invocation = Invocation::new(tools_bin(&self.tools_dir).join(tool.binary()));
        match tool {
            CargoTool::Bindgen => invocation.env("LIBCLANG_PATH", self.libclang_dir()),
            CargoTool::Nextest | CargoTool::Deny | CargoTool::Fuzz => invocation,
        }
        .args(tool.subcommand())
    }

    /// The directory a [`Vendored`] download is unpacked into.
    pub(crate) fn vendored_dir(&self, vendored: Vendored) -> PathBuf {
        vendored.install_dir(&self.tools_dir)
    }

    fn libclang_dir(&self) -> PathBuf {
        self.developer_dir
            .join("Toolchains/XcodeDefault.xctoolchain/usr/lib")
    }
}

/// Installs everything pinned that is missing or at the wrong version: the Cargo tools,
/// the [`Vendored`] downloads, and the sanitizer toolchain.
///
/// # Errors
///
/// Returns an error if any installation fails.
pub(crate) fn install_pinned_tools(root: &Path) -> Result<(), Error> {
    let tools_dir = tools_dir();
    install_cargo_tools(root, &tools_dir)?;
    for vendored in Vendored::ALL {
        if vendored.installed(&tools_dir) != Installed::Pinned {
            vendored.install(&tools_dir)?;
        }
    }
    if !sanitizer_toolchain_installed() {
        output::step(&format!("Installing Rust {SANITIZER_TOOLCHAIN}"));
        Invocation::new("rustup")
            .args(["toolchain", "install", SANITIZER_TOOLCHAIN])
            .args(["--profile", "minimal"])
            // Installing a toolchain must not update rustup itself behind the user's back.
            .arg("--no-self-update")
            .run()?;
    }
    Ok(())
}

fn install_cargo_tools(root: &Path, tools_dir: &Path) -> Result<(), Error> {
    let tools_bin = tools_bin(tools_dir);
    for tool in CargoTool::ALL {
        if installed_version(&tools_bin, tool).as_deref() == Some(tool.version()) {
            continue;
        }
        output::step(&format!("Installing {} {}", tool.package(), tool.version()));
        let cargo = cargo_path();
        // `.tools/bin` goes on the child's PATH only to stop `cargo install` advising the
        // user to add it: xtask always runs these tools by path.
        let path = std::env::var_os("PATH").unwrap_or_default();
        let path = std::env::join_paths(
            std::iter::once(tools_bin.clone()).chain(std::env::split_paths(&path)),
        )
        .unwrap_or(path);
        Invocation::new(cargo)
            .current_dir(root)
            .env("PATH", path)
            .args(["install", "--locked", "--force", "--root"])
            .arg(tools_dir)
            .args(["--version", &format!("={}", tool.version()), tool.package()])
            .run()?;
    }
    Ok(())
}

/// The result of checking every prerequisite.
pub(crate) struct Diagnosis {
    checks: Vec<Check>,
    developer_dir: Option<PathBuf>,
}

impl Diagnosis {
    /// Whether every check passed.
    pub(crate) fn is_healthy(&self) -> bool {
        self.checks.iter().all(Check::passed)
    }

    /// Every check, in the order they ran.
    pub(crate) fn checks(&self) -> &[Check] {
        &self.checks
    }
}

/// The outcome of checking one prerequisite.
pub(crate) struct Check {
    /// What was checked: "Xcode", "cargo-nextest".
    pub(crate) name: &'static str,
    /// What was found: a version, a path, or "not installed".
    pub(crate) found: String,
    /// How to fix it, if it failed.
    pub(crate) fix: Option<String>,
}

impl Check {
    fn passed(&self) -> bool {
        self.fix.is_none()
    }

    fn ok(name: &'static str, found: String) -> Self {
        Self {
            name,
            found,
            fix: None,
        }
    }

    fn problem(name: &'static str, found: String, fix: impl Into<String>) -> Self {
        Self {
            name,
            found,
            fix: Some(fix.into()),
        }
    }
}

/// An Xcode version, as `xcodebuild -version` reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct XcodeVersion {
    major: u32,
    minor: u32,
}

impl XcodeVersion {
    /// Parses the output of `xcodebuild -version`, whose first line is `Xcode 27.2`.
    fn parse(output: &str) -> Option<Self> {
        let number = output.lines().next()?.strip_prefix("Xcode ")?;
        let mut parts = number.split('.');
        let major = parts.next()?.parse().ok()?;
        let minor = parts.next().map_or(Some(0), |minor| minor.parse().ok())?;
        Some(Self { major, minor })
    }
}

/// Checks that the host is one the build supports. The pinned Zig is the Apple silicon
/// build, and shoji doesn't build for Intel Macs.
fn check_host() -> Check {
    const NAME: &str = "Mac";
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        Check::ok(NAME, "Apple silicon".into())
    } else {
        Check::problem(
            NAME,
            std::env::consts::ARCH.into(),
            "shoji builds only on Apple silicon Macs for now",
        )
    }
}

/// Checks that a full Xcode (not just the Command Line Tools) of a supported version is
/// active, and returns its developer directory if so.
fn check_xcode() -> (Check, Option<PathBuf>) {
    const NAME: &str = "Xcode";
    const SELECT_FIX: &str = "install Xcode, open it once, then run `sudo xcode-select --switch /Applications/Xcode.app` (or set DEVELOPER_DIR)";

    let developer_dir = match std::env::var_os("DEVELOPER_DIR") {
        Some(dir) if !dir.is_empty() => Ok(PathBuf::from(dir)),
        _ => Invocation::new("xcode-select")
            .arg("--print-path")
            .read()
            .map(PathBuf::from),
    };
    let developer_dir = match developer_dir {
        Ok(dir) if dir.ends_with("Contents/Developer") => dir,
        Ok(dir) => {
            let found = format!("Command Line Tools only ({})", dir.display());
            return (Check::problem(NAME, found, SELECT_FIX), None);
        }
        Err(_) => {
            return (
                Check::problem(NAME, "no developer tools".into(), SELECT_FIX),
                None,
            );
        }
    };

    let report = Invocation::new("xcodebuild")
        .env("DEVELOPER_DIR", &developer_dir)
        .arg("-version")
        .read();
    let Some(version) = report.ok().as_deref().and_then(XcodeVersion::parse) else {
        let fix =
            "open Xcode once to finish installing it, or run `sudo xcodebuild -license accept`";
        return (Check::problem(NAME, "xcodebuild failed".into(), fix), None);
    };
    let found = format!(
        "{}.{} at {}",
        version.major,
        version.minor,
        developer_dir.display()
    );
    if version < MIN_XCODE {
        let fix = format!(
            "install Xcode {}.{} or newer",
            MIN_XCODE.major, MIN_XCODE.minor
        );
        return (Check::problem(NAME, found, fix), None);
    }
    (Check::ok(NAME, found), Some(developer_dir))
}

fn check_swift_format(developer_dir: &Path) -> Check {
    const NAME: &str = "swift-format";
    let version = Invocation::new("xcrun")
        .env("DEVELOPER_DIR", developer_dir)
        .args(["swift", "format", "--version"])
        .read();
    match version {
        Ok(version) => Check::ok(NAME, version),
        Err(_) => Check::problem(
            NAME,
            "not found".into(),
            "reinstall Xcode; swift-format ships with it",
        ),
    }
}

/// Checks that Xcode's Metal toolchain (a separate download since Xcode 26) works.
fn check_metal(developer_dir: &Path) -> Check {
    const NAME: &str = "Metal toolchain";
    let version = Invocation::new("xcrun")
        .env("DEVELOPER_DIR", developer_dir)
        .args(["metal", "--version"])
        .read();
    match version {
        Ok(report) => Check::ok(NAME, report.lines().next().unwrap_or_default().into()),
        Err(_) => Check::problem(
            NAME,
            "not installed".into(),
            "run `xcodebuild -downloadComponent MetalToolchain`",
        ),
    }
}

const SETUP_FIX: &str = "run `cargo xtask setup`";

fn check_cargo_tool(tools_dir: &Path, tool: CargoTool) -> Check {
    match installed_version(&tools_bin(tools_dir), tool) {
        Some(version) if version == tool.version() => Check::ok(tool.binary(), version),
        Some(version) => Check::problem(
            tool.binary(),
            format!("{version}, but {} is pinned", tool.version()),
            SETUP_FIX,
        ),
        None => Check::problem(tool.binary(), "not installed".into(), SETUP_FIX),
    }
}

fn check_vendored(tools_dir: &Path, vendored: Vendored) -> Check {
    match vendored.installed(tools_dir) {
        Installed::Pinned => Check::ok(vendored.name(), vendored.version().into()),
        Installed::Other(version) => Check::problem(
            vendored.name(),
            format!("{version}, but {} is pinned", vendored.version()),
            SETUP_FIX,
        ),
        Installed::Missing => Check::problem(vendored.name(), "not installed".into(), SETUP_FIX),
    }
}

fn check_sanitizer_toolchain() -> Check {
    const NAME: &str = "Rust (sanitizers)";
    if sanitizer_toolchain_installed() {
        Check::ok(NAME, SANITIZER_TOOLCHAIN.into())
    } else {
        Check::problem(NAME, "not installed".into(), SETUP_FIX)
    }
}

fn sanitizer_toolchain_installed() -> bool {
    Invocation::new("rustup")
        .args(["toolchain", "list"])
        .read()
        .is_ok_and(|list| {
            list.lines()
                .any(|line| line.starts_with(SANITIZER_TOOLCHAIN))
        })
}

/// The version of `tool` installed in `tools_bin`, if it's installed and runs.
fn installed_version(tools_bin: &Path, tool: CargoTool) -> Option<String> {
    let binary = tools_bin.join(tool.binary());
    if !binary.is_file() {
        return None;
    }
    let report = Invocation::new(binary)
        .args(tool.subcommand())
        .arg("--version")
        .read()
        .ok()?;
    parse_tool_version(&report, tool.binary())
}

/// Extracts the version from a report like `cargo-nextest 0.9.152 (8a1c… 2026-11-13)`.
fn parse_tool_version(report: &str, binary: &str) -> Option<String> {
    let mut words = report.split_whitespace();
    if words.next()? != binary {
        return None;
    }
    words.next().map(str::to_owned)
}

/// The directory holding everything `setup` installs: `SHOJI_TOOLS_DIR`, which
/// `.cargo/config.toml` sets for every build, `shoji-vt-sys`'s build script included.
pub(crate) fn tools_dir() -> PathBuf {
    PathBuf::from(env!("SHOJI_TOOLS_DIR"))
}

/// The `cargo` that is running this task, so nested builds use the pinned toolchain.
pub(crate) fn cargo_path() -> std::ffi::OsString {
    std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into())
}

fn tools_bin(tools_dir: &Path) -> PathBuf {
    tools_dir.join("bin")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_xcode_version_with_build_line() {
        let version = XcodeVersion::parse("Xcode 27.2\nBuild version 27B52").unwrap();
        assert_eq!(
            version,
            XcodeVersion {
                major: 27,
                minor: 2
            }
        );
    }

    #[test]
    fn parses_xcode_version_without_minor() {
        let version = XcodeVersion::parse("Xcode 28").unwrap();
        assert_eq!(
            version,
            XcodeVersion {
                major: 28,
                minor: 0
            }
        );
    }

    #[test]
    fn rejects_unexpected_xcode_report() {
        assert_eq!(XcodeVersion::parse("xcode-select: error"), None);
    }

    #[test]
    fn older_xcode_is_below_minimum() {
        let old = XcodeVersion {
            major: 26,
            minor: 4,
        };
        assert!(old < MIN_XCODE);
    }

    #[test]
    fn parses_tool_version_after_its_name() {
        let report = "cargo-nextest 0.9.152 (8a1c2e4 2026-11-13)";
        assert_eq!(
            parse_tool_version(report, "cargo-nextest").as_deref(),
            Some("0.9.152")
        );
    }

    #[test]
    fn rejects_tool_report_for_another_tool() {
        assert_eq!(
            parse_tool_version("cargo-deny 0.22.3", "cargo-nextest"),
            None
        );
    }
}
