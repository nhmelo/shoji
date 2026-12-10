//! Who may talk to the daemon over its socket.

use std::io;

use tokio::net::UnixStream;

/// Checks that the process at the other end of `stream` runs as the same user as the
/// daemon, using the kernel's record of the peer (`getpeereid`), which the peer can't
/// forge.
///
/// The socket's directory is already private to the user; this check is the second
/// line of defense, and every accepted connection must pass it before anything is read.
///
/// # Errors
///
/// Returns [`PeerError::OtherUser`] if the peer runs as another user, or
/// [`PeerError::Credentials`] if the kernel can't say who the peer is.
pub(crate) fn verify_peer(stream: &UnixStream) -> Result<(), PeerError> {
    let peer = stream.peer_cred().map_err(PeerError::Credentials)?;
    check_user(peer.uid(), rustix::process::geteuid().as_raw())
}

fn check_user(peer_uid: u32, daemon_uid: u32) -> Result<(), PeerError> {
    if peer_uid == daemon_uid {
        Ok(())
    } else {
        Err(PeerError::OtherUser {
            peer_uid,
            daemon_uid,
        })
    }
}

/// Why a peer on the daemon's socket was refused.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub(crate) enum PeerError {
    /// The kernel couldn't report the peer's credentials.
    #[error("can't read the peer's credentials")]
    Credentials(#[source] io::Error),

    /// The peer runs as a different user from the daemon.
    #[error("the peer runs as user {peer_uid}, not the daemon's user {daemon_uid}")]
    OtherUser {
        /// The peer's effective user id.
        peer_uid: u32,
        /// The daemon's effective user id.
        daemon_uid: u32,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn peer_of_the_same_user_is_accepted() {
        let (daemon_end, _client_end) = UnixStream::pair().expect("a socket pair");
        verify_peer(&daemon_end).expect("the test process is its own peer");
    }

    #[test]
    fn peer_of_another_user_is_refused() {
        let error = check_user(501, 0).expect_err("different users");
        assert!(matches!(
            error,
            PeerError::OtherUser {
                peer_uid: 501,
                daemon_uid: 0
            }
        ));
    }
}
