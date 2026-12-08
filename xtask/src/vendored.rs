//! Third-party toolchains and sources that `cargo xtask setup` downloads into `.tools/`.
//!
//! Each one is pinned by version and SHA-256, verified before it's unpacked, and swapped
//! into place only once it's complete. The layout under `.tools/` is a contract with
//! `crates/shoji-vt-sys/build.rs`, which finds Zig and libghostty there; it's documented
//! in docs/workflow/build.md#tools-layout.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::output;
use crate::process::Invocation;
use crate::{Error, create_dir_all, remove_dir_if_present};

/// A pinned download.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Vendored {
    /// The Zig compiler, which builds libghostty. libghostty-vt 1.0.x needs Zig 0.17.x.
    Zig,
    /// The libghostty-vt source tarball. Unlike a git checkout, it builds only the library.
    LibghosttySource,
    /// Every Zig package libghostty-vt needs, so its build never touches the network.
    LibghosttyDeps,
}

/// Name of the stamp file written into each unpacked download, recording what it is.
const STAMP_FILE: &str = ".shoji-pin";

impl Vendored {
    /// Every pinned download, in the order `setup` installs them.
    pub(crate) const ALL: [Self; 3] = [Self::Zig, Self::LibghosttySource, Self::LibghosttyDeps];

    /// The name shown by `doctor`.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Zig => "zig",
            Self::LibghosttySource => "libghostty-vt",
            Self::LibghosttyDeps => "libghostty-vt deps",
        }
    }

    /// The pinned version. Bump deliberately, in its own change.
    pub(crate) fn version(self) -> &'static str {
        match self {
            Self::Zig => "0.17.1",
            Self::LibghosttySource | Self::LibghosttyDeps => "1.0.2",
        }
    }

    fn url(self) -> String {
        let version = self.version();
        match self {
            Self::Zig => {
                format!("https://ziglang.org/download/{version}/zig-aarch64-macos-{version}.tar.xz")
            }
            Self::LibghosttySource => format!(
                "https://release.files.ghostty.org/libghostty-vt/{version}/libghostty-vt-{version}.tar.gz"
            ),
            Self::LibghosttyDeps => format!(
                "https://release.files.ghostty.org/libghostty-vt/{version}/libghostty-vt-{version}-deps.tar.gz"
            ),
        }
    }

    /// The expected SHA-256 of the downloaded archive, from the publisher's checksums
    /// (ziglang.org's download index; libghostty's signed `SHA256SUMS`).
    fn sha256(self) -> &'static str {
        match self {
            Self::Zig => "75f1bc7a1e9852f17ec9a0c1895f767c4ec56d46bc8a834920eece1d0359dd8d",
            Self::LibghosttySource => {
                "1dcafa8a3357f3a6bbf4f2696e61de611400c5469518716793dfffd35f008b3e"
            }
            Self::LibghosttyDeps => {
                "c56156dbea82fdf71f13bf0d704cdf4393b6a04208d7f9691e0d7f60c7f9ca4d"
            }
        }
    }

    /// Where the archive is unpacked, without its top-level directory.
    pub(crate) fn install_dir(self, tools_dir: &Path) -> PathBuf {
        tools_dir.join(match self {
            Self::Zig => "zig",
            Self::LibghosttySource => "libghostty-vt/src",
            Self::LibghosttyDeps => "libghostty-vt/deps",
        })
    }

    /// What the stamp file of a correct installation contains.
    fn stamp(self) -> String {
        format!("{} {}\n", self.version(), self.sha256())
    }

    /// The version installed in `tools_dir`, if any. Only a version whose stamp matches
    /// the pinned checksum counts as the pinned one.
    pub(crate) fn installed(self, tools_dir: &Path) -> Installed {
        let stamp = fs::read_to_string(self.install_dir(tools_dir).join(STAMP_FILE));
        match stamp {
            Ok(stamp) if stamp == self.stamp() => Installed::Pinned,
            Ok(stamp) => Installed::Other(stamp.split_whitespace().next().unwrap_or("?").into()),
            Err(_) => Installed::Missing,
        }
    }

    /// Downloads (or reuses a verified earlier download of), verifies and unpacks this
    /// archive into `tools_dir`, replacing whatever was installed there.
    ///
    /// # Errors
    ///
    /// Returns [`Error::ChecksumMismatch`] if the download isn't the pinned archive, and
    /// other errors if downloading, unpacking or a file operation fails.
    pub(crate) fn install(self, tools_dir: &Path) -> Result<(), Error> {
        output::step(&format!("Installing {} {}", self.name(), self.version()));
        let archive = self.download(tools_dir)?;

        let install_dir = self.install_dir(tools_dir);
        let staging = install_dir.with_extension("partial");
        remove_dir_if_present(&staging)?;
        create_dir_all(&staging)?;
        Invocation::new("tar")
            .args(["-x", "--strip-components", "1", "-f"])
            .arg(&archive)
            .arg("-C")
            .arg(&staging)
            .run()?;
        write_file(&staging.join(STAMP_FILE), &self.stamp())?;

        remove_dir_if_present(&install_dir)?;
        fs::rename(&staging, &install_dir).map_err(|source| Error::Io {
            action: "moving into place",
            path: install_dir,
            source,
        })
    }

    /// Returns the path of the verified archive in `.tools/downloads`, downloading it
    /// unless a verified copy is already there.
    fn download(self, tools_dir: &Path) -> Result<PathBuf, Error> {
        let downloads = tools_dir.join("downloads");
        create_dir_all(&downloads)?;
        let url = self.url();
        let file_name = url
            .rsplit('/')
            .next()
            .expect("every pinned URL names a file");
        let archive = downloads.join(file_name);
        if archive.is_file() && sha256_of(&archive)? == self.sha256() {
            return Ok(archive);
        }

        let partial = downloads.join(format!("{file_name}.partial"));
        Invocation::new("curl")
            .args(["--fail", "--location", "--silent", "--show-error"])
            .args(["--proto", "=https", "--tlsv1.2", "--output"])
            .arg(&partial)
            .arg(&url)
            .run()?;
        let actual = sha256_of(&partial)?;
        if actual != self.sha256() {
            // A mismatched file is never kept, so it can't be mistaken for the real one.
            let _ = fs::remove_file(&partial);
            return Err(Error::ChecksumMismatch {
                url,
                expected: self.sha256().into(),
                actual,
            });
        }
        fs::rename(&partial, &archive).map_err(|source| Error::Io {
            action: "moving into place",
            path: archive.clone(),
            source,
        })?;
        Ok(archive)
    }
}

/// What `Vendored::installed` found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Installed {
    /// The pinned version, verified by checksum.
    Pinned,
    /// Some other version.
    Other(String),
    /// Nothing usable.
    Missing,
}

/// Computes the lowercase hex SHA-256 of a file.
fn sha256_of(path: &Path) -> Result<String, Error> {
    let io_error = |source| Error::Io {
        action: "reading",
        path: path.to_path_buf(),
        source,
    };
    let mut file = fs::File::open(path).map_err(io_error)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 1 << 16];
    loop {
        let read = file.read(&mut buffer).map_err(io_error)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex(&hasher.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        text.push(char::from(DIGITS[usize::from(byte >> 4)]));
        text.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    text
}

fn write_file(path: &Path, contents: &str) -> Result<(), Error> {
    fs::write(path, contents).map_err(|source| Error::Io {
        action: "writing",
        path: path.to_path_buf(),
        source,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("xtask-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn sha256_matches_known_digest() {
        let dir = temp_dir("sha");
        let file = dir.join("abc");
        fs::write(&file, "abc").unwrap();

        let digest = sha256_of(&file).unwrap();

        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            digest,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn installation_without_stamp_is_missing() {
        let tools = temp_dir("missing");
        fs::create_dir_all(Vendored::Zig.install_dir(&tools)).unwrap();

        let installed = Vendored::Zig.installed(&tools);

        fs::remove_dir_all(&tools).unwrap();
        assert_eq!(installed, Installed::Missing);
    }

    #[test]
    fn installation_with_another_stamp_reports_its_version() {
        let tools = temp_dir("other");
        let dir = Vendored::Zig.install_dir(&tools);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(STAMP_FILE), "0.16.0 0000\n").unwrap();

        let installed = Vendored::Zig.installed(&tools);

        fs::remove_dir_all(&tools).unwrap();
        assert_eq!(installed, Installed::Other("0.16.0".into()));
    }

    #[test]
    fn installation_with_pinned_stamp_is_pinned() {
        let tools = temp_dir("pinned");
        let dir = Vendored::LibghosttyDeps.install_dir(&tools);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(STAMP_FILE), Vendored::LibghosttyDeps.stamp()).unwrap();

        let installed = Vendored::LibghosttyDeps.installed(&tools);

        fs::remove_dir_all(&tools).unwrap();
        assert_eq!(installed, Installed::Pinned);
    }
}
