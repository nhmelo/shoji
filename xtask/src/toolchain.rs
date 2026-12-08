//! The tools the build depends on: where they are, and whether they're the pinned
//! versions.
//!
//! The Rust toolchain is pinned by `rust-toolchain.toml` and enforced by rustup, so it
//! isn't checked here. Everything else is: Xcode (which can't be installed for the
//! user) and the Cargo tools that `cargo xtask setup` installs into `.tools/`.

use std::path::{Path, PathBuf};

use crate::Error;
use crate::output;
use crate::process::Invocation;

/// The oldest Xcode the build supports.
///
/// The app targets macOS 26 (see ADR 0004); shoji is developed and tested with this
/// Xcode and newer.
const MIN_XCODE: XcodeVersion = XcodeVersion {
    major: 27,
    minor: 0,
};

/// Cargo subcommands the build runs, each installed at an exact version into `.tools/`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CargoTool {
    /// Runs Rust tests, each in its own process.
    Nextest,
    /// Checks dependency licenses, advisories and sources.
    Deny,
}

impl CargoTool {
    const ALL: [Self; 2] = [Self::Nextest, Self::Deny];

    /// The crate that provides the tool, which is also its binary name.
    fn package(self) -> &'static str {
        match self {
            Self::Nextest => "cargo-nextest",
            Self::Deny => "cargo-deny",
        }
    }

    /// The pinned version. Bump deliberately, in its own change.
    fn version(self) -> &'static str {
        match self {
            Self::Nextest => "0.9.152",
            Self::Deny => "0.22.3",
        }
    }

    /// The subcommand name the binary expects first when it isn't launched through `cargo`.
    fn subcommand(self) -> &'static str {
        match self {
            Self::Nextest => "nextest",
            Self::Deny => "deny",
        }
    }
}

/// The resolved, verified toolchain. Only exists when every prerequisite is met.
pub(crate) struct Toolchain {
    /// The active Xcode's `Contents/Developer` directory.
    developer_dir: PathBuf,
    /// Where the pinned Cargo tools are installed.
    tools_bin: PathBuf,
}

impl Toolchain {
    /// Checks every prerequisite of the workspace at `root`.
    pub(crate) fn diagnose(root: &Path) -> Diagnosis {
        let (xcode, developer_dir) = check_xcode();
        let mut checks = vec![xcode];
        if let Some(dir) = &developer_dir {
            checks.push(check_swift_format(dir));
        }
        let tools_bin = tools_bin(root);
        checks.extend(
            CargoTool::ALL
                .iter()
                .map(|&tool| check_cargo_tool(&tools_bin, tool)),
        );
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
    pub(crate) fn resolve(root: &Path) -> Result<Self, Error> {
        let diagnosis = Self::diagnose(root);
        if !diagnosis.is_healthy() {
            output::diagnosis(&diagnosis);
            return Err(Error::Prerequisites);
        }
        let developer_dir = diagnosis
            .developer_dir
            .expect("a healthy diagnosis has found Xcode's developer directory");
        Ok(Self {
            developer_dir,
            tools_bin: tools_bin(root),
        })
    }

    /// Prepares to run an Xcode tool (`swift`, `metal`, …) from the verified Xcode,
    /// whatever `xcode-select` currently points at.
    pub(crate) fn xcrun(&self, tool: &str) -> Invocation {
        Invocation::new("xcrun")
            .env("DEVELOPER_DIR", &self.developer_dir)
            .arg(tool)
    }

    /// Prepares to run a pinned Cargo tool.
    pub(crate) fn cargo_tool(&self, tool: CargoTool) -> Invocation {
        Invocation::new(self.tools_bin.join(tool.package())).arg(tool.subcommand())
    }
}

/// Installs every pinned Cargo tool that is missing or at the wrong version.
///
/// # Errors
///
/// Returns an error if `cargo install` fails.
pub(crate) fn install_pinned_tools(root: &Path) -> Result<(), Error> {
    let tools_root = root.join(".tools");
    let tools_bin = tools_bin(root);
    for tool in CargoTool::ALL {
        if installed_version(&tools_bin, tool).as_deref() == Some(tool.version()) {
            continue;
        }
        output::step(&format!("Installing {} {}", tool.package(), tool.version()));
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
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
            .arg(&tools_root)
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

fn check_cargo_tool(tools_bin: &Path, tool: CargoTool) -> Check {
    match installed_version(tools_bin, tool) {
        Some(version) if version == tool.version() => Check::ok(tool.package(), version),
        Some(version) => Check::problem(
            tool.package(),
            format!("{version}, but {} is pinned", tool.version()),
            "run `cargo xtask setup`",
        ),
        None => Check::problem(
            tool.package(),
            "not installed".into(),
            "run `cargo xtask setup`",
        ),
    }
}

/// The version of `tool` installed in `tools_bin`, if it's installed and runs.
fn installed_version(tools_bin: &Path, tool: CargoTool) -> Option<String> {
    let binary = tools_bin.join(tool.package());
    if !binary.is_file() {
        return None;
    }
    let report = Invocation::new(binary)
        .args([tool.subcommand(), "--version"])
        .read()
        .ok()?;
    parse_tool_version(&report, tool.package())
}

/// Extracts the version from a report like `cargo-nextest 0.9.152 (8a1c… 2026-11-13)`.
fn parse_tool_version(report: &str, package: &str) -> Option<String> {
    let mut words = report.split_whitespace();
    if words.next()? != package {
        return None;
    }
    words.next().map(str::to_owned)
}

fn tools_bin(root: &Path) -> PathBuf {
    root.join(".tools/bin")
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
