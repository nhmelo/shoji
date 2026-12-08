//! The user the daemon runs as, and what a pane starts with when a client leaves it to
//! the daemon: the user's login shell, their home directory, and a basic environment.

#![allow(
    unsafe_code,
    reason = "reads the user's entry from the user database with getpwuid_r; the block has a safety argument"
)]

use std::ffi::{CStr, OsStr, OsString};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr;

use crate::PaneSpec;

/// The shell to run when the user database names none.
const FALLBACK_SHELL: &str = "/bin/zsh";

/// The search path a pane starts with: the system default. A login shell extends it
/// from `/etc/paths` and the user's own configuration.
const DEFAULT_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";

/// The user the daemon runs as, from the user database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Account {
    name: OsString,
    home: PathBuf,
    shell: PathBuf,
}

/// A working directory that isn't an absolute path.
#[derive(Debug, thiserror::Error)]
#[error("the working directory {0:?} isn't an absolute path")]
pub(crate) struct RelativeDirectory(pub(crate) String);

impl Account {
    /// The account of the user the daemon runs as.
    ///
    /// # Errors
    ///
    /// Returns an error if the user database can't be read or has no entry for the user.
    pub(crate) fn current() -> io::Result<Self> {
        let uid = rustix::process::geteuid().as_raw();
        let mut buffer = vec![0_u8; 4096];
        loop {
            // SAFETY: an all-zero `passwd` is a valid value of the plain C struct;
            // getpwuid_r fills it in.
            let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
            let mut found: *mut libc::passwd = ptr::null_mut();
            // SAFETY: `entry`, `buffer` (for `buffer.len()` bytes) and `found` are valid
            // for writes. On success `entry`'s strings point into `buffer`, which
            // outlives every read of them below.
            let error = unsafe {
                libc::getpwuid_r(
                    uid,
                    &raw mut entry,
                    buffer.as_mut_ptr().cast(),
                    buffer.len(),
                    &raw mut found,
                )
            };
            match error {
                0 if found.is_null() => {
                    return Err(io::Error::new(
                        io::ErrorKind::NotFound,
                        format!("the user database has no entry for user {uid}"),
                    ));
                }
                // SAFETY: getpwuid_r succeeded, so `entry`'s strings are null or
                // NUL-terminated strings in `buffer`, which is still alive.
                0 => return Ok(unsafe { Self::from_entry(&entry) }),
                libc::ERANGE if buffer.len() < 1 << 20 => buffer.resize(buffer.len() * 2, 0),
                error => return Err(io::Error::from_raw_os_error(error)),
            }
        }
    }

    /// # Safety
    ///
    /// Each of `entry`'s string fields must be null or point to a NUL-terminated string.
    unsafe fn from_entry(entry: &libc::passwd) -> Self {
        let string = |field: *const libc::c_char| {
            if field.is_null() {
                OsString::new()
            } else {
                // SAFETY: the caller guarantees `field` is a NUL-terminated string.
                let bytes = unsafe { CStr::from_ptr(field) }.to_bytes();
                OsStr::from_bytes(bytes).to_owned()
            }
        };
        let shell = string(entry.pw_shell);
        Self {
            name: string(entry.pw_name),
            home: string(entry.pw_dir).into(),
            shell: if shell.is_empty() {
                FALLBACK_SHELL.into()
            } else {
                shell.into()
            },
        }
    }

    /// What to run in a pane, from a client's request.
    ///
    /// An empty `command` runs the user's login shell, and an empty `working_directory`
    /// is the user's home. The environment starts with the user's `HOME`, `USER`,
    /// `LOGNAME` and `SHELL`, the system's default `PATH`, and `LC_CTYPE=UTF-8` unless
    /// the client sets a locale; then come `environment`'s variables, which win.
    ///
    /// # Errors
    ///
    /// Returns [`RelativeDirectory`] if `working_directory` isn't absolute.
    pub(crate) fn pane_spec(
        &self,
        command: &[String],
        working_directory: &str,
        environment: impl IntoIterator<Item = (String, String)>,
    ) -> Result<PaneSpec, RelativeDirectory> {
        let cwd = if working_directory.is_empty() {
            self.home.clone()
        } else if Path::new(working_directory).is_absolute() {
            PathBuf::from(working_directory)
        } else {
            return Err(RelativeDirectory(working_directory.to_owned()));
        };
        let (program, arg0, arguments) = match command.split_first() {
            None => (
                self.shell.clone().into_os_string(),
                Some(self.login_name()),
                vec![],
            ),
            Some((program, args)) => (
                program.into(),
                None,
                args.iter().map(OsString::from).collect(),
            ),
        };

        let mut env: Vec<(OsString, OsString)> = vec![
            ("HOME".into(), self.home.clone().into_os_string()),
            ("USER".into(), self.name.clone()),
            ("LOGNAME".into(), self.name.clone()),
            ("SHELL".into(), self.shell.clone().into_os_string()),
            ("PATH".into(), DEFAULT_PATH.into()),
        ];
        let mut locale_set = false;
        for (name, value) in environment {
            locale_set |= matches!(name.as_str(), "LANG" | "LC_ALL" | "LC_CTYPE");
            env.retain(|(existing, _)| *existing != *name);
            env.push((name.into(), value.into()));
        }
        if !locale_set {
            // Without a locale, shells treat every byte above ASCII as a character of
            // its own. This sets only the encoding, not a language.
            env.push(("LC_CTYPE".into(), "UTF-8".into()));
        }
        Ok(PaneSpec {
            program,
            arg0,
            args: arguments,
            cwd,
            env,
        })
    }

    /// The shell's name as a login shell sees it: its file name after a `-`.
    fn login_name(&self) -> OsString {
        let mut name = OsString::from("-");
        name.push(self.shell.file_name().unwrap_or(self.shell.as_os_str()));
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account() -> Account {
        Account {
            name: "ada".into(),
            home: "/Users/ada".into(),
            shell: "/opt/homebrew/bin/fish".into(),
        }
    }

    fn var<'a>(spec: &'a PaneSpec, name: &str) -> Option<&'a OsStr> {
        spec.env
            .iter()
            .find(|(existing, _)| existing == name)
            .map(|(_, value)| value.as_os_str())
    }

    #[test]
    fn current_account_is_the_user_running_the_tests() {
        let account = Account::current().expect("the test user has an entry");
        assert!(account.home.is_absolute(), "{account:?}");
        assert!(account.shell.is_absolute(), "{account:?}");
        assert!(!account.name.is_empty(), "{account:?}");
    }

    #[test]
    fn empty_request_is_a_login_shell_at_home() {
        let spec = account().pane_spec(&[], "", []).expect("valid");
        assert_eq!(spec.program, "/opt/homebrew/bin/fish");
        assert_eq!(spec.arg0.as_deref(), Some(OsStr::new("-fish")));
        assert_eq!(spec.args, [] as [OsString; 0]);
        assert_eq!(spec.cwd, Path::new("/Users/ada"));
        assert_eq!(var(&spec, "HOME"), Some(OsStr::new("/Users/ada")));
        assert_eq!(var(&spec, "USER"), Some(OsStr::new("ada")));
        assert_eq!(
            var(&spec, "SHELL"),
            Some(OsStr::new("/opt/homebrew/bin/fish"))
        );
        assert_eq!(var(&spec, "LC_CTYPE"), Some(OsStr::new("UTF-8")));
    }

    #[test]
    fn command_runs_as_given_with_the_clients_variables_winning() {
        let command = ["make".to_owned(), "-j8".to_owned()];
        let environment = [
            ("PATH".to_owned(), "/custom/bin".to_owned()),
            ("LANG".to_owned(), "pt_PT.UTF-8".to_owned()),
        ];
        let spec = account()
            .pane_spec(&command, "/src", environment)
            .expect("valid");
        assert_eq!(spec.program, "make");
        assert_eq!(spec.arg0, None);
        assert_eq!(spec.args, ["-j8"]);
        assert_eq!(spec.cwd, Path::new("/src"));
        assert_eq!(var(&spec, "PATH"), Some(OsStr::new("/custom/bin")));
        assert_eq!(var(&spec, "LANG"), Some(OsStr::new("pt_PT.UTF-8")));
        assert_eq!(var(&spec, "LC_CTYPE"), None, "the client chose a locale");
        assert_eq!(
            spec.env.iter().filter(|(name, _)| name == "PATH").count(),
            1
        );
    }

    #[test]
    fn relative_working_directory_is_refused() {
        assert!(account().pane_spec(&[], "src", []).is_err());
    }
}
