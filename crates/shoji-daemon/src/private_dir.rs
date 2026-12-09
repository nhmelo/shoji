//! The private directories a daemon keeps its state and logs in.

use std::fs::{self, DirBuilder, Permissions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::Path;

/// Creates `dir` and any missing parents, and makes sure `dir` belongs to the current
/// user and only they can use it (mode `0700`), tightening its mode if it's looser.
///
/// # Errors
///
/// Fails if the directory can't be created or changed, or if another user owns it, which
/// would let them read or replace what the daemon puts there.
pub(crate) fn create_private_dir(dir: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let metadata = fs::metadata(dir)?;
    if metadata.uid() != rustix::process::geteuid().as_raw() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "the directory belongs to another user",
        ));
    }
    if metadata.mode() & 0o777 != 0o700 {
        fs::set_permissions(dir, Permissions::from_mode(0o700))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_dir_is_created_with_mode_0700() {
        let temp = tempfile::tempdir().expect("a temporary directory");
        let dir = temp.path().join("a/b");
        create_private_dir(&dir).expect("creates the directory");
        let mode = fs::metadata(&dir).expect("it exists").mode() & 0o777;
        assert_eq!(mode, 0o700);
    }

    #[test]
    fn private_dir_with_a_looser_mode_is_tightened() {
        let temp = tempfile::tempdir().expect("a temporary directory");
        let dir = temp.path().join("state");
        fs::create_dir(&dir).expect("creates the directory");
        fs::set_permissions(&dir, Permissions::from_mode(0o755)).expect("loosens it");
        create_private_dir(&dir).expect("accepts the directory");
        let mode = fs::metadata(&dir).expect("it exists").mode() & 0o777;
        assert_eq!(mode, 0o700);
    }
}
