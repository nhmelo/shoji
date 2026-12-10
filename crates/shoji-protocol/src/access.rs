//! What each request lets a client do, so access can be limited per client later.

use crate::request::Body;

/// The kind of access a request needs.
///
/// Every client can do everything today. The categories exist so that per-client
/// scopes, such as a read-only agent, can be enforced without a protocol change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Access {
    /// Reads sessions, pane contents or the daemon's counters, changing nothing.
    Read,
    /// Sends input to a pane's program.
    Input,
    /// Creates, ends or reshapes sessions and panes.
    Control,
}

impl Body {
    /// The access this request needs.
    #[must_use]
    pub fn access(&self) -> Access {
        match self {
            Self::ListSessions(_)
            | Self::Attach(_)
            | Self::Detach(_)
            | Self::CapturePane(_)
            | Self::FetchRows(_)
            | Self::GetStats(_)
            | Self::ScreenShown(_) => Access::Read,
            Self::SendInput(_) => Access::Input,
            Self::CreateSession(_)
            | Self::KillSession(_)
            | Self::KillPane(_)
            | Self::ResizePane(_) => Access::Control,
        }
    }
}
