//! The boundary with the protocol: converting between the daemon's own types and the
//! messages in `shoji-protocol`, and checking what clients send.
//!
//! Everything from a client is untrusted. Conversions from the wire check every field
//! and fail with a [`RequestError`] the client can act on; conversions to the wire can't
//! fail.

use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use std::time::Duration;

use prost::Message as _;
use shoji_protocol::{self as wire, MAX_FRAME_BYTES};
use shoji_vt::{
    CellWidth, Color, Cursor, CursorShape, GridSize, Key, KeyAction, KeyEvent, Modifiers, Row,
    Rows, Style, Underline,
};

use crate::sessions::{CreateError, LookupError, PaneInfo, SessionInfo};
use crate::stats::ClientStats;
use crate::{ExitStatus, LatencySummary, Pane, PaneError, PaneId, PaneStatus, SpawnError};

/// The largest number of rows or columns a pane can have, which bounds what a client
/// can make the daemon allocate. A full screen of this size is a few megabytes at most.
pub(crate) const MAX_GRID_SIDE: u32 = 1024;

/// The size of a pane created without one.
const DEFAULT_SIZE: (u16, u16) = (24, 80);

/// The longest session name, in bytes.
const MAX_NAME_BYTES: usize = 256;

/// A request that failed, as the client will see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RequestError {
    code: wire::ErrorCode,
    message: String,
    details: BTreeMap<String, String>,
}

impl RequestError {
    pub(crate) fn new(code: wire::ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            details: BTreeMap::new(),
        }
    }

    pub(crate) fn invalid(message: impl Into<String>) -> Self {
        Self::new(wire::ErrorCode::InvalidRequest, message)
    }

    /// Adds a fact a program might use, such as the pane's id.
    #[must_use]
    pub(crate) fn with(mut self, key: &str, value: &impl ToString) -> Self {
        self.details.insert(key.to_owned(), value.to_string());
        self
    }

    pub(crate) fn pane_exited(id: PaneId) -> Self {
        Self::new(
            wire::ErrorCode::PaneExited,
            format!("pane {id}'s program has exited"),
        )
        .with("pane", &id)
    }

    pub(crate) fn into_wire(self) -> wire::Error {
        wire::Error {
            code: self.code.into(),
            message: self.message,
            details: self.details.into_iter().collect(),
        }
    }
}

impl std::fmt::Display for RequestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl From<CreateError> for RequestError {
    fn from(error: CreateError) -> Self {
        match error {
            CreateError::NameTaken(ref name) => {
                Self::new(wire::ErrorCode::NameTaken, error.to_string()).with("name", name)
            }
            CreateError::NameIsNumber => Self::invalid(error.to_string()),
            CreateError::Spawn(error) => Self::from_spawn(&error),
        }
    }
}

impl From<LookupError> for RequestError {
    fn from(error: LookupError) -> Self {
        match error {
            LookupError::NoSuchSession(id) => {
                Self::new(wire::ErrorCode::SessionNotFound, error.to_string()).with("session", &id)
            }
            LookupError::NoSuchPane(id) => {
                Self::new(wire::ErrorCode::PaneNotFound, error.to_string()).with("pane", &id)
            }
            LookupError::PaneKilled(id) => {
                Self::new(wire::ErrorCode::PaneExited, error.to_string()).with("pane", &id)
            }
        }
    }
}

impl RequestError {
    /// The error for a request to pane `id` that failed with `error`.
    pub(crate) fn from_pane(id: PaneId, error: &PaneError) -> Self {
        match error {
            PaneError::Closed => LookupError::PaneKilled(id).into(),
            PaneError::Failed => Self::new(
                wire::ErrorCode::Internal,
                format!("pane {id} failed; the daemon's log says why"),
            )
            .with("pane", &id),
            PaneError::HistoryChanged { now } => Self::new(
                wire::ErrorCode::HistoryChanged,
                format!("pane {id}'s rows were renumbered; its history generation is {now}"),
            )
            .with("pane", &id)
            .with("history_generation", now),
            _ => Self::new(
                wire::ErrorCode::Internal,
                format!("pane {id} couldn't carry out the request: {error}"),
            )
            .with("pane", &id),
        }
    }

    /// The error for a pane that couldn't be started.
    fn from_spawn(error: &SpawnError) -> Self {
        let mut message = error.to_string();
        if let Some(source) = std::error::Error::source(error) {
            message = format!("{message}: {source}");
        }
        Self::new(wire::ErrorCode::SpawnFailed, message)
    }
}

/// A session name from a client: empty (the daemon chooses), or up to 256 bytes with no
/// control characters.
pub(crate) fn session_name(name: String) -> Result<String, RequestError> {
    if name.len() > MAX_NAME_BYTES {
        return Err(RequestError::invalid(format!(
            "a session name is at most {MAX_NAME_BYTES} bytes"
        )));
    }
    if name.chars().any(char::is_control) {
        return Err(RequestError::invalid(
            "a session name can't hold control characters",
        ));
    }
    Ok(name)
}

/// A size from a client, which must be set.
pub(crate) fn grid_size(size: Option<wire::GridSize>) -> Result<GridSize, RequestError> {
    let size = size.ok_or_else(|| RequestError::invalid("the size is missing"))?;
    let bounded = |value: u32, what: &str| {
        u16::try_from(value)
            .ok()
            .filter(|&side| side >= 1 && u32::from(side) <= MAX_GRID_SIDE)
            .ok_or_else(|| {
                RequestError::invalid(format!(
                    "{value} {what} is out of range; a pane has 1 to {MAX_GRID_SIDE}"
                ))
            })
    };
    let rows = bounded(size.rows, "rows")?;
    let cols = bounded(size.columns, "columns")?;
    Ok(GridSize::new(rows, cols).expect("both sides were checked to be nonzero"))
}

/// A size from a client, or the default size if the client left it out.
pub(crate) fn grid_size_or_default(size: Option<wire::GridSize>) -> Result<GridSize, RequestError> {
    match size {
        Some(size) => grid_size(Some(size)),
        None => Ok(GridSize::new(DEFAULT_SIZE.0, DEFAULT_SIZE.1).expect("nonzero")),
    }
}

/// A keystroke from a client.
pub(crate) fn key_event(event: wire::KeyEvent) -> Result<KeyEvent, RequestError> {
    let key: Key = event
        .code
        .parse()
        .map_err(|error: shoji_vt::UnknownKey| RequestError::invalid(error.to_string()))?;
    let action = match wire::KeyAction::try_from(event.action) {
        Ok(wire::KeyAction::Press) => KeyAction::Press,
        Ok(wire::KeyAction::Repeat) => KeyAction::Repeat,
        Ok(wire::KeyAction::Release) => KeyAction::Release,
        Err(_) => {
            return Err(RequestError::invalid(format!(
                "unknown key action {}",
                event.action
            )));
        }
    };
    if event.unshifted.chars().count() > 1 {
        return Err(RequestError::invalid(
            "a key's unshifted character must be one character",
        ));
    }
    Ok(KeyEvent {
        key,
        action,
        modifiers: modifiers(event.modifiers.unwrap_or_default()),
        consumed_modifiers: modifiers(event.consumed_modifiers.unwrap_or_default()),
        text: event.text,
        unshifted: event.unshifted.chars().next(),
        composing: event.composing,
    })
}

fn modifiers(held: wire::Modifiers) -> Modifiers {
    [
        (held.shift, Modifiers::SHIFT),
        (held.control, Modifiers::CONTROL),
        (held.option, Modifiers::OPTION),
        (held.command, Modifiers::COMMAND),
        (held.caps_lock, Modifiers::CAPS_LOCK),
        (held.num_lock, Modifiers::NUM_LOCK),
    ]
    .into_iter()
    .filter(|&(on, _)| on)
    .fold(Modifiers::NONE, |all, (_, modifier)| all.with(modifier))
}

pub(crate) fn wire_size(size: GridSize) -> wire::GridSize {
    wire::GridSize {
        rows: size.rows().into(),
        columns: size.cols().into(),
    }
}

pub(crate) fn wire_exit_status(status: ExitStatus) -> wire::ExitStatus {
    wire::ExitStatus {
        status: Some(match status {
            ExitStatus::Code(code) => wire::exit_status::Status::Code(code),
            ExitStatus::Signal(signal) => wire::exit_status::Status::Signal(signal),
        }),
    }
}

pub(crate) fn wire_session(session: SessionInfo) -> wire::Session {
    wire::Session {
        id: session.id.0,
        name: session.name,
        panes: session.panes.into_iter().map(wire_pane).collect(),
    }
}

fn wire_pane(pane: PaneInfo) -> wire::Pane {
    let (size, title, foreground_job) = match pane.summary {
        Some(summary) => (
            Some(wire_size(summary.size)),
            summary.title,
            summary.foreground_job.unwrap_or_default(),
        ),
        None => (None, String::new(), String::new()),
    };
    wire::Pane {
        id: pane.id.0,
        size,
        title,
        foreground_job,
        exit_status: match pane.status {
            PaneStatus::Exited(status) => Some(wire_exit_status(status)),
            PaneStatus::Running | PaneStatus::Failed => None,
        },
    }
}

pub(crate) fn wire_pane_stats(pane: &Pane) -> wire::PaneStats {
    let stats = pane.stats();
    wire::PaneStats {
        pane_id: pane.id().0,
        output_bytes: stats.output_bytes,
        input_bytes: stats.input_bytes,
        input_latency: Some(wire_latency(stats.input_latency)),
    }
}

pub(crate) fn wire_client_stats(client: &ClientStats) -> wire::ClientStats {
    wire::ClientStats {
        connection: client.connection,
        client_name: client.name.get().cloned().unwrap_or_default(),
        screen_updates: client.screen_updates.load(Ordering::Relaxed),
        output_latency: Some(wire_latency(client.output_latency.summary())),
    }
}

fn wire_latency(latency: LatencySummary) -> wire::Latency {
    let nanos = |duration: Duration| u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX);
    wire::Latency {
        count: latency.count,
        p50_nanos: nanos(latency.p50),
        p99_nanos: nanos(latency.p99),
        max_nanos: nanos(latency.max),
    }
}

pub(crate) fn wire_cursor(cursor: Cursor) -> wire::Cursor {
    wire::Cursor {
        position: cursor.position.map(|position| wire::CursorPosition {
            row: position.row.into(),
            column: position.col.into(),
        }),
        visible: cursor.visible,
        blinking: cursor.blinking,
        shape: match cursor.shape {
            CursorShape::Block => wire::CursorShape::Block,
            CursorShape::HollowBlock => wire::CursorShape::HollowBlock,
            CursorShape::Bar => wire::CursorShape::Bar,
            CursorShape::Underline => wire::CursorShape::Underline,
        }
        .into(),
    }
}

/// `read`, rows of history generation `generation`, as sent: without its last rows if
/// they wouldn't all fit in a frame.
pub(crate) fn wire_rows(generation: u64, read: &Rows) -> wire::Rows {
    // The reply around the rows adds a few bytes; leave room for it.
    const LIMIT: usize = MAX_FRAME_BYTES - 64;
    let mut rows = wire::Rows {
        history_generation: generation,
        first_row: read.first_row,
        rows: read.rows.iter().map(wire_row).collect(),
    };
    while rows.rows.len() > 1 && rows.encoded_len() > LIMIT {
        rows.rows.truncate(rows.rows.len() / 2);
    }
    rows
}

/// A row in the protocol's compact form: its text, each cell's share of it, where wide
/// characters start, and runs of cells sharing a style.
pub(crate) fn wire_row(row: &Row) -> wire::Row {
    let mut cell_text_lengths = Vec::new();
    let mut wide_cells = Vec::new();
    let mut styles: Vec<wire::StyleRun> = Vec::new();
    let mut run: Option<(Style, u32)> = None;
    for (column, cell) in (0_u32..).zip(row.cells()) {
        cell_text_lengths
            .push(u32::try_from(cell.text.len()).expect("a cell's text is far below 4 GiB"));
        if cell.width == CellWidth::Wide {
            wide_cells.push(column);
        }
        match &mut run {
            Some((style, cells)) if *style == cell.style => *cells += 1,
            _ => {
                if let Some((style, cells)) = run.replace((cell.style, 1)) {
                    styles.push(style_run(style, cells));
                }
            }
        }
    }
    if let Some((style, cells)) = run {
        styles.push(style_run(style, cells));
    }
    wire::Row {
        text: row.text().to_owned(),
        cell_text_lengths,
        wide_cells,
        styles,
    }
}

fn style_run(style: Style, cells: u32) -> wire::StyleRun {
    use shoji_vt::Attributes as A;

    let color = |color: Color| match color {
        Color::Default => None,
        Color::Rgb(rgb) => Some(u32::from_be_bytes([0, rgb.r, rgb.g, rgb.b])),
    };
    let on = |attribute| style.attributes.contains(attribute);
    wire::StyleRun {
        cells,
        style: Some(wire::Style {
            foreground: color(style.foreground),
            background: color(style.background),
            underline_color: color(style.underline_color),
            bold: on(A::BOLD),
            italic: on(A::ITALIC),
            faint: on(A::FAINT),
            blink: on(A::BLINK),
            inverse: on(A::INVERSE),
            invisible: on(A::INVISIBLE),
            strikethrough: on(A::STRIKETHROUGH),
            overline: on(A::OVERLINE),
            underline: match style.underline {
                Underline::None => wire::Underline::None,
                Underline::Single => wire::Underline::Single,
                Underline::Double => wire::Underline::Double,
                Underline::Curly => wire::Underline::Curly,
                Underline::Dotted => wire::Underline::Dotted,
                Underline::Dashed => wire::Underline::Dashed,
            }
            .into(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use shoji_vt::{ScrollbackLimit, Terminal};

    use super::*;

    fn row_of(bytes: &[u8]) -> wire::Row {
        let mut terminal = Terminal::new(
            GridSize::new(1, 6).expect("nonzero"),
            ScrollbackLimit::lines(0),
        )
        .expect("fits in memory");
        terminal.feed(bytes);
        let screen = terminal.update_screen().expect("fits in memory");
        wire_row(&screen.rows()[0])
    }

    #[test]
    fn row_lists_cells_wide_characters_and_style_runs() {
        let row = row_of("a\x1b[1;31m日\x1b[m".as_bytes());
        assert_eq!(row.text, "a日");
        assert_eq!(row.cell_text_lengths, [1, 3, 0, 0, 0, 0]);
        assert_eq!(row.wide_cells, [1]);
        let runs: Vec<u32> = row.styles.iter().map(|run| run.cells).collect();
        assert_eq!(runs, [1, 2, 3]);
        let bold_red = row.styles[1].style.expect("set");
        assert!(bold_red.bold);
        assert!(bold_red.foreground.is_some());
        assert_eq!(row.styles[2].style, row.styles[0].style);
    }

    #[test]
    fn size_must_be_set_and_within_bounds() {
        let size = |rows, columns| grid_size(Some(wire::GridSize { rows, columns }));
        assert!(size(24, 80).is_ok());
        assert!(size(MAX_GRID_SIDE, MAX_GRID_SIDE).is_ok());
        assert!(size(0, 80).is_err());
        assert!(size(24, MAX_GRID_SIDE + 1).is_err());
        assert!(size(u32::MAX, 80).is_err());
        assert!(grid_size(None).is_err());
        assert_eq!(
            grid_size_or_default(None).expect("default"),
            GridSize::new(24, 80).expect("nonzero")
        );
    }

    #[test]
    fn key_event_needs_a_known_key_and_action() {
        let event = |code: &str, action: i32| wire::KeyEvent {
            code: code.into(),
            action,
            ..wire::KeyEvent::default()
        };
        assert!(key_event(event("KeyA", 0)).is_ok());
        assert!(key_event(event("NoSuchKey", 0)).is_err());
        assert!(key_event(event("KeyA", 99)).is_err());
        let held = key_event(wire::KeyEvent {
            modifiers: Some(wire::Modifiers {
                shift: true,
                command: true,
                ..wire::Modifiers::default()
            }),
            unshifted: "a".into(),
            ..event("KeyA", 0)
        })
        .expect("valid");
        assert_eq!(held.modifiers, Modifiers::SHIFT.with(Modifiers::COMMAND));
        assert_eq!(held.unshifted, Some('a'));
    }
}
