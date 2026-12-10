//! Terminal state for shoji panes, built on libghostty-vt.
//!
//! This is the one place in Rust that knows libghostty: the rest of shoji sees only the
//! safe types here. The main entry point is [`Terminal`], which turns the bytes a pane's
//! program writes into terminal state.
//!
//! Every type here is sound: no sequence of calls through this API, with any input, can
//! cause undefined behavior. The `unsafe` code that makes that true lives in private
//! modules (the terminal, its screen reader, its history reader and row numbers, its key
//! encoder, and libghostty object ownership), with a safety argument on every block.

mod ffi;
mod grid;
mod history;
mod key;
mod render;
mod screen;
mod style;
mod terminal;

pub use grid::{GridSize, ScrollbackLimit, ZeroGridSize};
pub use history::{History, Rows};
pub use key::{Key, KeyAction, KeyEvent, Modifiers, UnknownKey};
pub use screen::{Cell, CellWidth, Cursor, CursorPosition, CursorShape, Row, Screen};
pub use style::{Attributes, Color, Rgb, Style, Underline};
pub use terminal::Terminal;

/// A failure inside libghostty that callers can't prevent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum VtError {
    /// libghostty couldn't allocate memory.
    #[error("libghostty ran out of memory while {action}")]
    OutOfMemory {
        /// What shoji-vt was doing, such as "resizing a terminal".
        action: &'static str,
    },
}
