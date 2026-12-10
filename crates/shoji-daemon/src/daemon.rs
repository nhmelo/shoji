//! The daemon's server: it listens on the socket, admits clients of the same user, and
//! serves each in a task of its own.

use std::fs;
use std::future::Future;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use shoji_protocol::DaemonPaths;
use tokio::net::UnixListener;
use tokio::task::JoinSet;
use tracing::{Instrument, error, info, info_span, warn};

use crate::account::Account;
use crate::client::{self, ConnectionError, Shared};
use crate::sessions::Sessions;
use crate::verify_peer;

/// How long to pause accepting after a failure, such as running out of descriptors, so
/// the failure doesn't spin.
const ACCEPT_BACKOFF: Duration = Duration::from_millis(100);

/// A daemon bound to its socket, ready to serve clients.
#[derive(Debug)]
pub struct Daemon {
    listener: UnixListener,
    socket: PathBuf,
    shared: Arc<Shared>,
}

/// Why the daemon couldn't start serving.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum BindError {
    /// The user database couldn't say who the daemon's user is.
    #[error("can't look up the daemon's user")]
    Account(#[source] io::Error),

    /// The socket couldn't be created.
    #[error("can't listen on {path:?}")]
    Socket {
        /// The socket's path.
        path: PathBuf,
        /// What went wrong.
        #[source]
        source: io::Error,
    },
}

impl Daemon {
    /// Listens on `paths`' socket, replacing a socket a previous daemon left behind.
    ///
    /// Call it while holding the [`DaemonLock`](crate::DaemonLock), which guarantees no
    /// other daemon is using the socket, from within a tokio runtime.
    ///
    /// # Errors
    ///
    /// Returns [`BindError`] if the user can't be looked up or the socket can't be
    /// created.
    pub fn bind(paths: &DaemonPaths) -> Result<Self, BindError> {
        let account = Account::current().map_err(BindError::Account)?;
        let socket = paths.socket().to_owned();
        let failed = |source| BindError::Socket {
            path: socket.clone(),
            source,
        };
        match fs::remove_file(&socket) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(failed(error)),
            _ => {}
        }
        let listener = UnixListener::bind(&socket).map_err(failed)?;
        // The directory is already private to the user; the socket is too, in case it
        // ever isn't.
        fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).map_err(failed)?;
        info!(socket = %socket.display(), "listening");
        Ok(Self {
            listener,
            socket,
            shared: Arc::new(Shared {
                sessions: Sessions::new(),
                account,
                clients: Arc::default(),
            }),
        })
    }

    /// Serves clients until `shutdown` completes, then disconnects them, ends every
    /// session and removes the socket.
    ///
    /// Each client is served by a task of its own: a client that fails or breaks the
    /// protocol is disconnected, and nothing else is affected.
    pub async fn run(self, shutdown: impl Future<Output = ()>) {
        let mut clients = JoinSet::new();
        let mut connections: u64 = 0;
        tokio::pin!(shutdown);
        loop {
            tokio::select! {
                () = &mut shutdown => break,
                accepted = self.listener.accept() => match accepted {
                    Ok((stream, _)) => {
                        connections += 1;
                        let span = info_span!("client", connection = connections);
                        if let Err(error) = verify_peer(&stream) {
                            warn!(parent: &span, error = &error as &dyn std::error::Error, "refused a connection");
                            continue;
                        }
                        let shared = Arc::clone(&self.shared);
                        let client = async move {
                            log_disconnect(client::serve(stream, shared, connections).await);
                        };
                        clients.spawn(client.instrument(span));
                    }
                    Err(error) => {
                        warn!(%error, "can't accept a connection");
                        tokio::time::sleep(ACCEPT_BACKOFF).await;
                    }
                },
                Some(ended) = clients.join_next() => log_panic(ended),
            }
        }
        info!("disconnecting clients and ending sessions");
        clients.abort_all();
        while let Some(ended) = clients.join_next().await {
            log_panic(ended);
        }
        self.shared.sessions.kill_all().await;
        if let Err(error) = fs::remove_file(&self.socket) {
            warn!(%error, "can't remove the socket");
        }
    }
}

fn log_disconnect(ended: Result<(), ConnectionError>) {
    match ended {
        Ok(()) => info!("client disconnected"),
        Err(error) => warn!(
            error = &error as &dyn std::error::Error,
            "client disconnected"
        ),
    }
}

/// Logs a client task that panicked: a bug, contained to that client.
fn log_panic(ended: Result<(), tokio::task::JoinError>) {
    if let Err(error) = ended
        && error.is_panic()
    {
        error!("a client's task panicked");
    }
}
