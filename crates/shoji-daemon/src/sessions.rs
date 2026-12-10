//! Sessions: named sets of panes that live in the daemon, whoever is connected.
//!
//! [`Sessions`] is the daemon's registry of sessions and panes. It hands out ids, which
//! are never reused while the daemon runs, so it can tell an id that never existed from
//! one that ended. A session ends when it's killed or its last pane is; a pane whose
//! program exited stays, with its last screen, until it's killed.
//!
//! No two sessions have the same name at once. A session created without a name is
//! named by its id, so names of only digits are kept for those. A name is at most
//! [`MAX_NAME_BYTES`] long and holds no control characters, since it's shown and logged.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard};

use shoji_vt::{GridSize, ScrollbackLimit};
use tokio::task::JoinSet;
use tracing::info;

use crate::{Pane, PaneError, PaneId, PaneSpec, PaneStatus, PaneSummary, SpawnError};

/// How much scrollback each pane keeps, in rows.
const SCROLLBACK_ROWS: usize = 10_000;

/// Identifies a session within the daemon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct SessionId(pub(crate) u64);

impl fmt::Display for SessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// A session as it is now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SessionInfo {
    /// The session's id.
    pub(crate) id: SessionId,
    /// The session's name.
    pub(crate) name: String,
    /// Its panes, oldest first.
    pub(crate) panes: Vec<PaneInfo>,
}

/// A pane as it is now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PaneInfo {
    /// The pane's id.
    pub(crate) id: PaneId,
    /// Its size and title; `None` if the pane has failed.
    pub(crate) summary: Option<PaneSummary>,
    /// Where its program is in its life.
    pub(crate) status: PaneStatus,
}

/// Why a session or pane couldn't be found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub(crate) enum LookupError {
    /// No session ever had this id.
    #[error("session {0} not found")]
    NoSuchSession(SessionId),
    /// No pane ever had this id.
    #[error("pane {0} not found")]
    NoSuchPane(PaneId),
    /// The pane was killed, directly or with its session.
    #[error("pane {0} was killed")]
    PaneKilled(PaneId),
}

/// The longest session name, in bytes of UTF-8.
pub(crate) const MAX_NAME_BYTES: usize = 256;

/// Why a session couldn't be created.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub(crate) enum CreateError {
    /// Another session has this name.
    #[error("a session named {0:?} already exists")]
    NameTaken(String),
    /// The name is only digits, like the names of sessions created without one.
    #[error("a session name can't be only digits: those name the sessions created without one")]
    NameIsNumber,
    /// The name is longer than [`MAX_NAME_BYTES`].
    #[error("a session name is at most {MAX_NAME_BYTES} bytes")]
    NameTooLong,
    /// The name holds a control character, such as a newline.
    #[error("a session name can't hold control characters")]
    NameHasControl,
    /// The pane couldn't be started.
    #[error(transparent)]
    Spawn(#[from] SpawnError),
}

/// Every session and pane in the daemon.
///
/// Methods take `&self`, so clients share one registry. None holds its lock across an
/// `await`.
#[derive(Debug, Default)]
pub(crate) struct Sessions {
    registry: Mutex<Registry>,
}

#[derive(Debug, Default)]
struct Registry {
    sessions: BTreeMap<SessionId, Session>,
    panes: HashMap<PaneId, (SessionId, Arc<Pane>)>,
    /// The names of every session, including those still being created.
    names: HashSet<String>,
    /// The highest ids handed out so far; 0 before the first.
    last_session: u64,
    last_pane: u64,
}

#[derive(Debug)]
struct Session {
    name: String,
    panes: Vec<PaneId>,
}

impl Sessions {
    /// An empty registry.
    #[must_use]
    pub(crate) fn new() -> Self {
        Self::default()
    }

    fn registry(&self) -> MutexGuard<'_, Registry> {
        // Every update to the registry is a few map operations that can't panic midway,
        // so a lock poisoned by an unrelated panic still guards consistent data.
        self.registry
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Starts a session named `name` (or, if empty, its id) with one pane running
    /// `spec`.
    ///
    /// Must be called from within a multi-threaded tokio runtime.
    ///
    /// # Errors
    ///
    /// Returns [`CreateError::NameTaken`] if another session has the name, or another
    /// `Name…` error if the name breaks a rule (see the module docs). Returns
    /// [`CreateError::Spawn`] if the pane can't be started; its ids are used up anyway.
    pub(crate) fn create(
        &self,
        name: String,
        spec: &PaneSpec,
        size: GridSize,
    ) -> Result<SessionInfo, CreateError> {
        if name.len() > MAX_NAME_BYTES {
            return Err(CreateError::NameTooLong);
        }
        if name.chars().any(char::is_control) {
            return Err(CreateError::NameHasControl);
        }
        if !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(CreateError::NameIsNumber);
        }
        // The name is taken from here on, so a second session can't claim it while the
        // pane starts.
        let (session_id, pane_id, name) = {
            let mut registry = self.registry();
            if registry.names.contains(&name) {
                return Err(CreateError::NameTaken(name));
            }
            registry.last_session += 1;
            registry.last_pane += 1;
            let session_id = SessionId(registry.last_session);
            let name = if name.is_empty() {
                session_id.to_string()
            } else {
                name
            };
            registry.names.insert(name.clone());
            (session_id, PaneId(registry.last_pane), name)
        };
        let pane = match Pane::spawn(pane_id, spec, size, ScrollbackLimit::lines(SCROLLBACK_ROWS)) {
            Ok(pane) => pane,
            Err(error) => {
                self.registry().names.remove(&name);
                return Err(error.into());
            }
        };
        let info = SessionInfo {
            id: session_id,
            name: name.clone(),
            panes: vec![PaneInfo {
                id: pane_id,
                summary: Some(PaneSummary {
                    size,
                    title: String::new(),
                    foreground_job: None,
                }),
                status: pane.status(),
            }],
        };
        let mut registry = self.registry();
        registry.sessions.insert(
            session_id,
            Session {
                name,
                panes: vec![pane_id],
            },
        );
        registry.panes.insert(pane_id, (session_id, Arc::new(pane)));
        info!(session = %session_id, pane = %pane_id, "session created");
        Ok(info)
    }

    /// Every session, oldest first.
    pub(crate) async fn list(&self) -> Vec<SessionInfo> {
        let sessions: Vec<(SessionId, String, Vec<Arc<Pane>>)> = {
            let registry = self.registry();
            registry
                .sessions
                .iter()
                .map(|(&id, session)| {
                    let panes = session
                        .panes
                        .iter()
                        .filter_map(|pane| registry.panes.get(pane))
                        .map(|(_, pane)| Arc::clone(pane))
                        .collect();
                    (id, session.name.clone(), panes)
                })
                .collect()
        };
        let mut list = Vec::with_capacity(sessions.len());
        for (id, name, panes) in sessions {
            let mut infos = Vec::with_capacity(panes.len());
            for pane in panes {
                // A pane killed since the snapshot was taken is left out.
                let summary = match pane.summary().await {
                    Ok(summary) => Some(summary),
                    Err(PaneError::Closed) => continue,
                    Err(_) => None,
                };
                infos.push(PaneInfo {
                    id: pane.id(),
                    summary,
                    status: pane.status(),
                });
            }
            list.push(SessionInfo {
                id,
                name,
                panes: infos,
            });
        }
        list
    }

    /// Every pane, by id.
    pub(crate) fn panes(&self) -> Vec<Arc<Pane>> {
        let mut panes: Vec<Arc<Pane>> = self
            .registry()
            .panes
            .values()
            .map(|(_, pane)| Arc::clone(pane))
            .collect();
        panes.sort_by_key(|pane| pane.id());
        panes
    }

    /// The pane with this id.
    ///
    /// # Errors
    ///
    /// Returns [`LookupError::NoSuchPane`] if no pane ever had this id, or
    /// [`LookupError::PaneKilled`] if it was killed.
    pub(crate) fn pane(&self, id: PaneId) -> Result<Arc<Pane>, LookupError> {
        let registry = self.registry();
        match registry.panes.get(&id) {
            Some((_, pane)) => Ok(Arc::clone(pane)),
            None => Err(registry.missing_pane(id)),
        }
    }

    /// Ends a session and its panes' programs, returning once they're gone. Killing a
    /// session that already ended succeeds.
    ///
    /// # Errors
    ///
    /// Returns [`LookupError::NoSuchSession`] if no session ever had this id.
    pub(crate) async fn kill_session(&self, id: SessionId) -> Result<(), LookupError> {
        let panes = {
            let mut registry = self.registry();
            if id.0 == 0 || id.0 > registry.last_session {
                return Err(LookupError::NoSuchSession(id));
            }
            let Some(session) = registry.sessions.remove(&id) else {
                return Ok(());
            };
            registry.names.remove(&session.name);
            session
                .panes
                .iter()
                .filter_map(|pane| registry.panes.remove(pane))
                .map(|(_, pane)| pane)
                .collect::<Vec<_>>()
        };
        close_all(panes).await;
        info!(session = %id, "session killed");
        Ok(())
    }

    /// Ends a pane's program, returning once it's gone. A session left with no panes
    /// ends too. Killing a pane that was already killed succeeds.
    ///
    /// # Errors
    ///
    /// Returns [`LookupError::NoSuchPane`] if no pane ever had this id.
    pub(crate) async fn kill_pane(&self, id: PaneId) -> Result<(), LookupError> {
        let pane = {
            let mut registry = self.registry();
            let Some((session_id, pane)) = registry.panes.remove(&id) else {
                return match registry.missing_pane(id) {
                    LookupError::PaneKilled(_) => Ok(()),
                    error => Err(error),
                };
            };
            if let Some(session) = registry.sessions.get_mut(&session_id) {
                session.panes.retain(|&pane| pane != id);
                if session.panes.is_empty()
                    && let Some(ended) = registry.sessions.remove(&session_id)
                {
                    registry.names.remove(&ended.name);
                    info!(session = %session_id, "session ended with its last pane");
                }
            }
            pane
        };
        pane.close().await;
        info!(pane = %id, "pane killed");
        Ok(())
    }

    /// Ends every session, for the daemon's shutdown.
    pub(crate) async fn kill_all(&self) {
        let panes = {
            let mut registry = self.registry();
            registry.sessions.clear();
            registry.names.clear();
            registry
                .panes
                .drain()
                .map(|(_, (_, pane))| pane)
                .collect::<Vec<_>>()
        };
        close_all(panes).await;
    }
}

impl Registry {
    /// Why a pane that isn't in the registry is missing.
    fn missing_pane(&self, id: PaneId) -> LookupError {
        if id.0 == 0 || id.0 > self.last_pane {
            LookupError::NoSuchPane(id)
        } else {
            LookupError::PaneKilled(id)
        }
    }
}

/// Closes `panes` at once rather than one after another, since each may take a grace
/// period to end.
async fn close_all(panes: Vec<Arc<Pane>>) {
    let mut closing = JoinSet::new();
    for pane in panes {
        closing.spawn(async move { pane.close().await });
    }
    closing.join_all().await;
}
