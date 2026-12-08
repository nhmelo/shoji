//! The shoji daemon, `shojid`: it owns every pane's program, PTY and terminal state, so
//! they outlive any client.
//!
//! A [`Pane`] runs one program on a PTY and keeps its terminal state, taking input and
//! answering "what changed on the screen since my last look" for any number of clients.
//!
//! A [`Daemon`] serves clients on the daemon's socket: it keeps the sessions and their
//! panes, and speaks the protocol in `shoji-protocol` with each client.
//!
//! The rest is the daemon's lifecycle. [`DaemonPaths`] says where a daemon of a given
//! [`Channel`] keeps its state and logs; [`DaemonLock`] makes sure only one daemon runs
//! per user and channel; [`init_logging`] sends logs to a size-rotated file;
//! [`mark_inherited_fds_cloexec`] keeps descriptors the daemon inherited out of its
//! panes; and [`verify_peer`] checks that a client on the socket is the same user.

mod account;
mod client;
mod daemon;
mod lock;
mod log;
mod pane;
mod paths;
mod pty;
mod sessions;
mod socket;
mod wire;

pub use daemon::{BindError, Daemon};
pub use lock::{DaemonLock, LockError};
pub use log::{LogError, LogGuard, init_logging};
pub use pane::{
    Pane, PaneError, PaneId, PaneSpec, PaneStatus, PaneSummary, ScreenUpdate, ScreenVersion,
    SpawnError,
};
pub use paths::{Channel, DaemonPaths, PathsError, UnknownChannel};
pub use pty::{ExitStatus, mark_inherited_fds_cloexec};
pub use socket::{PeerError, verify_peer};
