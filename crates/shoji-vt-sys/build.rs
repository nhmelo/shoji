//! Builds libghostty-vt from the pinned source with the pinned Zig, offline, and links it
//! statically.
//!
//! `cargo xtask setup` installs both under `SHOJI_TOOLS_DIR` (set in `.cargo/config.toml`).
//! The layout is a contract with `xtask/src/vendored.rs`; see
//! docs/workflow/build.md#tools-layout. Nothing is looked up on `PATH` and nothing is
//! downloaded: Zig reads every package from the deps directory.

use std::env;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    if let Err(message) = build_and_link() {
        cargo_instruction(&format!("error={message}"));
    }
}

/// Builds the library into `OUT_DIR` and tells Cargo how to link it.
fn build_and_link() -> Result<(), String> {
    let tools_dir = PathBuf::from(require_env("SHOJI_TOOLS_DIR")?);
    let zig = tools_dir.join("zig/zig");
    let source = tools_dir.join("libghostty-vt/src");
    let deps = tools_dir.join("libghostty-vt/deps");
    for path in [&zig, &source, &deps] {
        if !path.exists() {
            return Err(format!(
                "{} not found; run `cargo xtask setup`",
                path.display()
            ));
        }
    }

    cargo_instruction("rerun-if-env-changed=SHOJI_TOOLS_DIR");
    cargo_instruction("rerun-if-env-changed=MACOSX_DEPLOYMENT_TARGET");
    // Each install carries a stamp naming its version and checksum, written last by
    // `setup`; it changes exactly when a pin is bumped.
    for dir in [tools_dir.join("zig"), source.clone(), deps.clone()] {
        let stamp = dir.join(".shoji-pin");
        cargo_instruction(&format!("rerun-if-changed={}", stamp.display()));
    }

    let out_dir = PathBuf::from(require_env("OUT_DIR")?);
    let prefix = out_dir.join("libghostty");
    // libghostty's packaging guide requires an empty global cache for offline builds.
    let global_cache = out_dir.join("zig-global-cache");
    match fs::remove_dir_all(&global_cache) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            return Err(format!(
                "couldn't empty {}: {error}",
                global_cache.display()
            ));
        }
        _ => {}
    }

    let status = Command::new(&zig)
        .current_dir(&source)
        .env("ZIG_GLOBAL_CACHE_DIR", &global_cache)
        .arg("build")
        .arg("--prefix")
        .arg(&prefix)
        .arg("--system")
        .arg(&deps)
        .arg("--cache-dir")
        .arg(out_dir.join("zig-local-cache"))
        .arg(format!("-Doptimize={}", optimize_mode()?))
        .arg(format!("-Dtarget={}", zig_target()?))
        .status()
        .map_err(|error| format!("could not run {}: {error}", zig.display()))?;
    if !status.success() {
        return Err(format!("building libghostty-vt failed ({status})"));
    }

    let lib_dir = prefix.join("lib");
    require_file(&lib_dir.join("libghostty-vt.a"))?;
    cargo_instruction(&format!("rustc-link-search=native={}", lib_dir.display()));
    cargo_instruction("rustc-link-lib=static=ghostty-vt");
    Ok(())
}

/// Release builds get Zig's fastest mode. Debug builds keep libghostty's own safety
/// checks, so misuse of the C API is caught during development and testing.
fn optimize_mode() -> Result<&'static str, String> {
    Ok(match require_env("PROFILE")?.as_str() {
        "release" => "ReleaseFast",
        _ => "ReleaseSafe",
    })
}

/// The Zig target for the crate's target, e.g. `aarch64-macos.26.0`.
fn zig_target() -> Result<String, String> {
    let os = require_env("CARGO_CFG_TARGET_OS")?;
    if os != "macos" {
        return Err(format!("shoji builds libghostty for macOS only, not {os}"));
    }
    let arch = require_env("CARGO_CFG_TARGET_ARCH")?;
    let minimum = require_env("MACOSX_DEPLOYMENT_TARGET")?;
    Ok(format!("{arch}-macos.{minimum}"))
}

fn require_env(name: &str) -> Result<String, String> {
    env::var(name).map_err(|_| {
        format!("{name} is not set; build through Cargo in the shoji workspace, which sets it")
    })
}

fn require_file(path: &Path) -> Result<(), String> {
    if path.is_file() {
        Ok(())
    } else {
        Err(format!(
            "the libghostty build did not produce {}",
            path.display()
        ))
    }
}

/// Prints one instruction for Cargo, which reads a build script's standard output.
fn cargo_instruction(instruction: &str) {
    println!("cargo::{instruction}");
}
