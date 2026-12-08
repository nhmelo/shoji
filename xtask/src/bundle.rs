//! Assembling and signing `shoji.app`.
//!
//! The bundle layout is fixed here, in one place:
//!
//! ```text
//! shoji.app/Contents/
//!   Info.plist     identity, version and build id
//!   MacOS/shoji     the app
//! ```
//!
//! The daemon, CLI and shader library join it under `Helpers/` and `Resources/` in the
//! work items that create them.

use std::fs;
use std::path::{Path, PathBuf};

use crate::build_id::{BuildId, Channel};
use crate::process::Invocation;
use crate::{Error, create_dir_all};

/// The bundle identifier of the release channel. The dev channel appends `.dev`, so
/// the two installations never share preferences or Launch Services registrations.
const BUNDLE_IDENTIFIER: &str = "io.shoji.app";

/// The oldest macOS the app runs on (ADR 0004). Must match `platforms` in `app/Package.swift`.
const MINIMUM_MACOS: &str = "26.0";

/// The name of the app's executable inside `Contents/MacOS`.
const EXECUTABLE: &str = "shoji";

/// Everything that goes into one bundle.
pub(crate) struct BundleSpec {
    /// The installation the bundle belongs to.
    pub(crate) channel: Channel,
    /// The build identity stamped into `Info.plist`.
    pub(crate) build_id: BuildId,
    /// The app executable produced by SwiftPM.
    pub(crate) app_executable: PathBuf,
}

impl BundleSpec {
    fn identifier(&self) -> String {
        match self.channel {
            Channel::Release => BUNDLE_IDENTIFIER.to_owned(),
            Channel::Dev => format!("{BUNDLE_IDENTIFIER}.dev"),
        }
    }

    fn display_name(&self) -> &'static str {
        match self.channel {
            Channel::Release => "shoji",
            Channel::Dev => "shoji Dev",
        }
    }

    /// Renders `Contents/Info.plist`.
    fn info_plist(&self) -> String {
        let entries = [
            ("CFBundleIdentifier", Value::Text(self.identifier())),
            ("CFBundleName", Value::Text(self.display_name().into())),
            (
                "CFBundleDisplayName",
                Value::Text(self.display_name().into()),
            ),
            ("CFBundleExecutable", Value::Text(EXECUTABLE.into())),
            ("CFBundlePackageType", Value::Text("APPL".into())),
            ("CFBundleInfoDictionaryVersion", Value::Text("6.0".into())),
            (
                "CFBundleShortVersionString",
                Value::Text(self.build_id.version().into()),
            ),
            (
                "CFBundleVersion",
                Value::Text(self.build_id.version().into()),
            ),
            ("LSMinimumSystemVersion", Value::Text(MINIMUM_MACOS.into())),
            ("NSPrincipalClass", Value::Text("NSApplication".into())),
            ("NSHighResolutionCapable", Value::Bool(true)),
            ("ShojiBuildID", Value::Text(self.build_id.to_string())),
            ("ShojiChannel", Value::Text(self.channel.name().into())),
        ];
        let mut plist = String::from(concat!(
            r#"<?xml version="1.0" encoding="UTF-8"?>"#,
            "\n",
            r#"<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">"#,
            "\n",
            r#"<plist version="1.0">"#,
            "\n<dict>\n",
        ));
        for (key, value) in entries {
            plist.push_str("\t<key>");
            plist.push_str(&escape_xml(key));
            plist.push_str("</key>\n");
            match value {
                Value::Text(text) => {
                    plist.push_str("\t<string>");
                    plist.push_str(&escape_xml(&text));
                    plist.push_str("</string>\n");
                }
                Value::Bool(true) => plist.push_str("\t<true/>\n"),
                Value::Bool(false) => plist.push_str("\t<false/>\n"),
            }
        }
        plist.push_str("</dict>\n</plist>\n");
        plist
    }
}

enum Value {
    Text(String),
    Bool(bool),
}

/// Assembles, validates and ad-hoc signs the bundle described by `spec` as
/// `out_dir/shoji.app`, and returns its path.
///
/// The bundle is built in a staging directory and only replaces the previous one
/// once it's complete and signed.
///
/// # Errors
///
/// Returns an error if a file operation fails, `Info.plist` doesn't validate, or
/// signing fails.
pub(crate) fn assemble(spec: &BundleSpec, out_dir: &Path) -> Result<PathBuf, Error> {
    let staging_dir = out_dir.join(".staging");
    let staged = staging_dir.join("shoji.app");
    let bundle = out_dir.join("shoji.app");

    remove_dir_if_present(&staging_dir)?;
    let macos_dir = staged.join("Contents/MacOS");
    create_dir_all(&macos_dir)?;

    let executable = macos_dir.join(EXECUTABLE);
    fs::copy(&spec.app_executable, &executable).map_err(|source| Error::Io {
        action: "copying the app executable to",
        path: executable.clone(),
        source,
    })?;

    let plist = staged.join("Contents/Info.plist");
    fs::write(&plist, spec.info_plist()).map_err(|source| Error::Io {
        action: "writing",
        path: plist.clone(),
        source,
    })?;
    Invocation::new("plutil").arg("-lint").arg(&plist).run()?;

    Invocation::new("codesign")
        .args(["--force", "--sign", "-", "--timestamp=none"])
        .arg(&staged)
        .run()?;

    remove_dir_if_present(&bundle)?;
    fs::rename(&staged, &bundle).map_err(|source| Error::Io {
        action: "moving the finished bundle to",
        path: bundle.clone(),
        source,
    })?;
    remove_dir_if_present(&staging_dir)?;

    Invocation::new("codesign")
        .args(["--verify", "--strict"])
        .arg(&bundle)
        .run()?;
    Ok(bundle)
}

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

/// Escapes the characters XML gives meaning to.
fn escape_xml(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            other => escaped.push(other),
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build_id::tests::sample_build_id;

    fn spec(channel: Channel) -> BundleSpec {
        BundleSpec {
            channel,
            build_id: sample_build_id(),
            app_executable: PathBuf::from("ShojiApp"),
        }
    }

    #[test]
    fn dev_and_release_bundles_have_different_identities() {
        assert_eq!(spec(Channel::Release).identifier(), "io.shoji.app");
        assert_eq!(spec(Channel::Dev).identifier(), "io.shoji.app.dev");
    }

    #[test]
    fn info_plist_carries_build_id_and_channel() {
        let plist = spec(Channel::Dev).info_plist();
        assert!(plist.contains("<key>ShojiBuildID</key>\n\t<string>0.1.0+3f2a9c1b7d04</string>"));
        assert!(plist.contains("<key>ShojiChannel</key>\n\t<string>dev</string>"));
    }

    #[test]
    fn info_plist_is_accepted_by_plutil() {
        let dir = std::env::temp_dir().join(format!("xtask-plist-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Info.plist");
        fs::write(&path, spec(Channel::Release).info_plist()).unwrap();

        let outcome = Invocation::new("plutil").arg("-lint").arg(&path).read();

        fs::remove_dir_all(&dir).unwrap();
        outcome.unwrap();
    }

    #[test]
    fn escapes_xml_special_characters() {
        assert_eq!(escape_xml(r#"a<b>&"c'"#), "a&lt;b&gt;&amp;&quot;c&apos;");
    }
}
