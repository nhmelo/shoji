//! Assembling and signing `shoji.app`.
//!
//! The bundle layout is fixed here, in one place:
//!
//! ```text
//! shoji.app/Contents/
//!   Info.plist                  identity, version and build id
//!   MacOS/shoji                  the app
//!   Helpers/shojid               the daemon, which the app and CLI start on demand
//!   Helpers/shoji                the CLI, which finds the daemon beside it
//!   Resources/default.metallib  the app's shaders, compiled ahead of time
//! ```

use std::fs;
use std::path::{Path, PathBuf};

use crate::build_id::{BuildId, Channel};
use crate::process::Invocation;
use crate::shaders::LIBRARY_NAME;
use crate::{Error, create_dir_all, remove_dir_if_present};

/// The bundle identifier of the release channel. The dev channel appends `.dev`, so
/// the two installations never share preferences or Launch Services registrations.
const BUNDLE_IDENTIFIER: &str = "io.shoji.app";

/// The oldest macOS the app runs on, set once in `.cargo/config.toml`.
const MINIMUM_MACOS: &str = env!("MACOSX_DEPLOYMENT_TARGET");

/// The name of the app's executable inside `Contents/MacOS`.
const EXECUTABLE: &str = "shoji";

/// The names of the daemon's and the CLI's executables inside `Contents/Helpers`. The
/// CLI looks for the daemon by this name, beside itself.
const DAEMON_EXECUTABLE: &str = "shojid";
const CLI_EXECUTABLE: &str = "shoji";

/// Everything that goes into one bundle.
pub(crate) struct BundleSpec {
    /// The installation the bundle belongs to.
    pub(crate) channel: Channel,
    /// The build identity stamped into `Info.plist`.
    pub(crate) build_id: BuildId,
    /// The app executable produced by SwiftPM.
    pub(crate) app_executable: PathBuf,
    /// The daemon executable produced by Cargo.
    pub(crate) daemon_executable: PathBuf,
    /// The CLI executable produced by Cargo.
    pub(crate) cli_executable: PathBuf,
    /// The compiled shader library.
    pub(crate) shader_library: PathBuf,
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

    copy(&spec.app_executable, &macos_dir.join(EXECUTABLE))?;
    let helpers_dir = staged.join("Contents/Helpers");
    create_dir_all(&helpers_dir)?;
    // Nested code is signed before the bundle that seals it.
    for (executable, name) in [
        (&spec.daemon_executable, DAEMON_EXECUTABLE),
        (&spec.cli_executable, CLI_EXECUTABLE),
    ] {
        let helper = helpers_dir.join(name);
        copy(executable, &helper)?;
        Invocation::new("codesign")
            .args(["--force", "--sign", "-", "--timestamp=none", "--identifier"])
            .arg(format!("{}.{name}", spec.identifier()))
            .arg(&helper)
            .run()?;
    }
    let resources_dir = staged.join("Contents/Resources");
    create_dir_all(&resources_dir)?;
    copy(&spec.shader_library, &resources_dir.join(LIBRARY_NAME))?;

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

/// Copies the file `from` to `to`.
fn copy(from: &Path, to: &Path) -> Result<(), Error> {
    fs::copy(from, to).map(|_| ()).map_err(|source| Error::Io {
        action: "copying a bundle file to",
        path: to.to_path_buf(),
        source,
    })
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
            daemon_executable: PathBuf::from("shojid"),
            cli_executable: PathBuf::from("shoji"),
            shader_library: PathBuf::from("default.metallib"),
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
    fn assembled_bundle_carries_its_helpers_and_shaders_and_is_signed() {
        let dir = std::env::temp_dir().join(format!("xtask-bundle-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let shader_library = dir.join("shaders.metallib");
        fs::write(&shader_library, b"shaders").unwrap();
        let spec = BundleSpec {
            shader_library,
            // Any executables will do; codesign re-signs the copies.
            app_executable: PathBuf::from("/usr/bin/true"),
            daemon_executable: PathBuf::from("/usr/bin/true"),
            cli_executable: PathBuf::from("/usr/bin/false"),
            ..spec(Channel::Dev)
        };

        let outcome = assemble(&spec, &dir);
        let contents = dir.join("shoji.app/Contents");
        let resource = fs::read(contents.join("Resources/default.metallib"));
        let helpers = ["Helpers/shojid", "Helpers/shoji"].map(|path| contents.join(path).is_file());

        fs::remove_dir_all(&dir).unwrap();
        outcome.unwrap();
        assert_eq!(resource.unwrap(), b"shaders");
        assert_eq!(helpers, [true, true]);
    }

    #[test]
    fn escapes_xml_special_characters() {
        assert_eq!(escape_xml(r#"a<b>&"c'"#), "a&lt;b&gt;&amp;&quot;c&apos;");
    }
}
