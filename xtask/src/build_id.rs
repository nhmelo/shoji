//! The identity of a build: which installation it's for, how it's optimized, and
//! exactly which source it came from.

use std::fmt;
use std::path::Path;
use std::str::FromStr;

use crate::process::Invocation;
use crate::{BuildOptions, Error};

/// Which installation a build belongs to.
///
/// The channel keeps development builds away from the installation that holds the
/// user's real sessions: it decides the app's bundle identity, and, stamped into the
/// daemon and CLI as `SHOJI_CHANNEL`, the daemon's socket, lock and log locations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    /// Builds made while working on shoji, and the default for `build` and `run`.
    Dev,
    /// The installation used day to day.
    Release,
}

impl Channel {
    /// The name used in paths and on the command line.
    pub fn name(self) -> &'static str {
        match self {
            Self::Dev => "dev",
            Self::Release => "release",
        }
    }
}

impl fmt::Display for Channel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The error for a channel name that isn't `dev` or `release`.
#[derive(Debug, thiserror::Error)]
#[error("unknown channel '{0}'; expected 'dev' or 'release'")]
pub struct UnknownChannel(String);

impl FromStr for Channel {
    type Err = UnknownChannel;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        match name {
            "dev" => Ok(Self::Dev),
            "release" => Ok(Self::Release),
            other => Err(UnknownChannel(other.to_owned())),
        }
    }
}

/// How the compilers optimize a build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Profile {
    /// Fast to compile, with debug assertions.
    Debug,
    /// Optimized.
    Release,
}

impl fmt::Display for Profile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Debug => "debug",
            Self::Release => "release",
        })
    }
}

impl fmt::Display for BuildOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} channel, {}", self.channel, self.profile)
    }
}

/// The version and source revision stamped into every binary of one build.
///
/// Displayed as a semantic version with build metadata: `0.1.0+3f2a9c1b7d04`, with
/// `.dirty` appended when the working tree had uncommitted changes, or
/// `0.1.0+uncommitted` before the repository's first commit. The app and daemon
/// compare these to detect a mismatched pair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BuildId {
    version: &'static str,
    revision: Revision,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Revision {
    Commit { hash: String, dirty: bool },
    Uncommitted,
}

impl BuildId {
    /// Reads the current revision of the repository at `root`.
    ///
    /// # Errors
    ///
    /// Returns an error if `git` can't be run.
    pub(crate) fn read(root: &Path) -> Result<Self, Error> {
        let git = || Invocation::new("git").current_dir(root);
        let head = git().args(["rev-parse", "--verify", "--quiet", "--short=12", "HEAD"]);
        let revision = match head.read() {
            Ok(hash) => {
                let status = git().args(["status", "--porcelain"]).read()?;
                Revision::Commit {
                    hash,
                    dirty: !status.is_empty(),
                }
            }
            // Before the first commit there is no HEAD to name.
            Err(Error::CommandFailed { .. }) => Revision::Uncommitted,
            Err(other) => return Err(other),
        };
        Ok(Self {
            version: env!("CARGO_PKG_VERSION"),
            revision,
        })
    }

    /// The version without the revision: `0.1.0`.
    pub(crate) fn version(&self) -> &'static str {
        self.version
    }
}

impl fmt::Display for BuildId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}+", self.version)?;
        match &self.revision {
            Revision::Commit { hash, dirty: false } => f.write_str(hash),
            Revision::Commit { hash, dirty: true } => write!(f, "{hash}.dirty"),
            Revision::Uncommitted => f.write_str("uncommitted"),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A fixed build id for tests elsewhere in the crate.
    pub(crate) fn sample_build_id() -> BuildId {
        BuildId {
            version: "0.1.0",
            revision: Revision::Commit {
                hash: "3f2a9c1b7d04".into(),
                dirty: false,
            },
        }
    }

    #[test]
    fn clean_commit_displays_as_version_plus_hash() {
        assert_eq!(sample_build_id().to_string(), "0.1.0+3f2a9c1b7d04");
    }

    #[test]
    fn dirty_tree_is_marked() {
        let id = BuildId {
            version: "0.1.0",
            revision: Revision::Commit {
                hash: "3f2a9c1b7d04".into(),
                dirty: true,
            },
        };
        assert_eq!(id.to_string(), "0.1.0+3f2a9c1b7d04.dirty");
    }

    #[test]
    fn repository_without_commits_is_uncommitted() {
        let id = BuildId {
            version: "0.1.0",
            revision: Revision::Uncommitted,
        };
        assert_eq!(id.to_string(), "0.1.0+uncommitted");
    }

    #[test]
    fn channel_round_trips_through_its_name() {
        for channel in [Channel::Dev, Channel::Release] {
            assert_eq!(channel.name().parse::<Channel>().unwrap(), channel);
        }
    }

    #[test]
    fn unknown_channel_is_rejected() {
        assert!("staging".parse::<Channel>().is_err());
    }
}
