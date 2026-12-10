//! Row numbers: a terminal's rows counted from the first row it ever had, so a row keeps
//! its number while output scrolls it into the scrollback and older rows are dropped.

#![allow(
    unsafe_code,
    reason = "measures dropped rows with a libghostty tracked reference; each call has a safety argument"
)]

use std::ops::Range;

use shoji_vt_sys as sys;

use crate::ffi::{Owned, check};
use crate::render::ScreenReader;
use crate::{Row, Screen, VtError};

/// Where a terminal's screen sits in its history, in row numbers.
///
/// Row numbers count from the first row the terminal ever had, so a row keeps its number
/// as output scrolls it into the scrollback, and the oldest rows' numbers stop existing
/// as the scrollback limit drops them. When the terminal can't keep its rows' numbers
/// (a resize that rewraps lines, clearing the scrollback, a reset, or more output at
/// once than the scrollback holds) it numbers them afresh from 0, in a new
/// [`History::generation`].
///
/// The alternate screen, which full-screen programs use, has no scrollback: while it's
/// shown, the oldest row is the top row, and the main screen's scrollback waits, with
/// its numbers, until the program leaves it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct History {
    /// Which numbering the row numbers belong to. Never 0.
    pub generation: u64,
    /// The number of the oldest row the terminal keeps.
    pub oldest_row: u64,
    /// The number of the screen's top row. Rows from `oldest_row` up to it are the
    /// scrollback.
    pub top_row: u64,
}

/// Keeps a terminal's row numbers up to date as it changes.
///
/// libghostty drops scrollback a page of rows at a time and doesn't count them, so this
/// measures them: libghostty tracks one row of the main screen, the anchor, through every
/// change, and how far the anchor moved up is how many rows were dropped above it. The
/// anchor is the newest row of the scrollback (rows there are never moved, only dropped),
/// or with no scrollback the top row. If the anchor is gone or moved down, or the screen
/// rewrapped, the number of dropped rows is unknown, and a new generation starts.
pub(crate) struct RowNumbers {
    generation: u64,
    /// How many rows the main screen has dropped in this generation: the number of its
    /// oldest row.
    dropped: u64,
    /// The main screen's top row, as of the last measurement.
    main_top_row: u64,
    /// Whether the main screen was shown at the last measurement.
    main_shown: bool,
    /// `None` until the first measurement and after a rewrap shown on the alternate
    /// screen, where the main screen can't be anchored.
    anchor: Option<Anchor>,
}

/// A row of the main screen that libghostty tracks.
struct Anchor {
    tracked: Owned<sys::GhosttyTrackedGridRefImpl>,
    /// Its row number.
    row: u64,
    /// Its distance from the main screen's oldest row when it was placed.
    y: u64,
}

impl RowNumbers {
    /// Numbers for a terminal that hasn't been measured yet: call [`RowNumbers::measure`]
    /// before reading them.
    pub(crate) fn new() -> Self {
        Self {
            generation: 0,
            dropped: 0,
            main_top_row: 0,
            main_shown: true,
            anchor: None,
        }
    }

    /// The history as of the last measurement.
    pub(crate) fn history(&self) -> History {
        History {
            generation: self.generation,
            oldest_row: if self.main_shown {
                self.dropped
            } else {
                self.main_top_row
            },
            top_row: self.main_top_row,
        }
    }

    /// Brings the numbers up to date after `terminal` changed in a way that keeps rows
    /// whole, such as fed output or a change in height. Call it after every change.
    ///
    /// If libghostty can't allocate the anchor, the next measurement starts a new
    /// generation.
    ///
    /// # Safety
    ///
    /// `terminal` must be a live handle that nothing else uses during the call, and every
    /// call must pass the same terminal.
    pub(crate) unsafe fn measure(&mut self, terminal: sys::GhosttyTerminal) {
        let mut screen = sys::GhosttyTerminalScreen::GHOSTTY_TERMINAL_SCREEN_PRIMARY;
        // SAFETY: ACTIVE_SCREEN writes a `GhosttyTerminalScreen`; the caller guarantees
        // `terminal`.
        unsafe {
            get(
                terminal,
                sys::GhosttyTerminalData::GHOSTTY_TERMINAL_DATA_ACTIVE_SCREEN,
                &mut screen,
            );
        };
        self.main_shown = screen == sys::GhosttyTerminalScreen::GHOSTTY_TERMINAL_SCREEN_PRIMARY;
        if !self.main_shown {
            // Output goes to the alternate screen, so the main screen hasn't changed, or
            // it changed in height, which the anchor follows.
            return;
        }
        let mut scrollback: usize = 0;
        // SAFETY: SCROLLBACK_ROWS writes a `size_t`; the caller guarantees `terminal`.
        unsafe {
            get(
                terminal,
                sys::GhosttyTerminalData::GHOSTTY_TERMINAL_DATA_SCROLLBACK_ROWS,
                &mut scrollback,
            );
        };
        let scrollback = u64::try_from(scrollback).expect("a row count fits in a u64");

        let dropped = self.anchor.as_ref().and_then(|anchor| {
            // SAFETY: the anchor belongs to `terminal`, which nothing else uses (the
            // caller's guarantees).
            unsafe { anchor.dropped() }
        });
        if let Some(dropped) = dropped {
            self.dropped = dropped;
        } else {
            self.generation += 1;
            self.dropped = 0;
        }
        self.main_top_row = self.dropped + scrollback;
        // The newest row of the scrollback, or the top row if there is none.
        let y = scrollback.saturating_sub(1);
        // SAFETY: the caller guarantees `terminal`, and the main screen is shown.
        if unsafe { self.place_anchor(terminal, y) }.is_err() {
            self.anchor = None;
        }
    }

    /// Starts a new generation after `terminal` rewrapped its lines, which renumbers
    /// them.
    ///
    /// # Safety
    ///
    /// As [`RowNumbers::measure`].
    pub(crate) unsafe fn rewrapped(&mut self, terminal: sys::GhosttyTerminal) {
        self.anchor = None;
        // SAFETY: the caller's guarantees.
        unsafe { self.measure(terminal) }
    }

    /// Makes the anchor track the main screen's row `y` (from its oldest row).
    ///
    /// # Safety
    ///
    /// `terminal` must be a live handle, used by nothing else during the call, whose main
    /// screen is shown, and the one any existing anchor belongs to.
    unsafe fn place_anchor(
        &mut self,
        terminal: sys::GhosttyTerminal,
        y: u64,
    ) -> Result<(), VtError> {
        let point = sys::GhosttyPoint {
            tag: sys::GhosttyPointTag::GHOSTTY_POINT_TAG_SCREEN,
            value: sys::GhosttyPointValue {
                coordinate: sys::GhosttyPointCoordinate {
                    x: 0,
                    y: u32::try_from(y).expect("scrollback rows fit libghostty's coordinates"),
                },
            },
        };
        let row = self.dropped + y;
        if let Some(anchor) = &mut self.anchor {
            // SAFETY: the reference is live and belongs to `terminal`, which shows its
            // main screen, so the reference stays on it; `point` is on that screen.
            let result = unsafe {
                sys::ghostty_tracked_grid_ref_set(anchor.tracked.as_ptr(), terminal, point)
            };
            check(result, "tracking a row")?;
            anchor.row = row;
            anchor.y = y;
        } else {
            // SAFETY: the caller guarantees `terminal`, and `point` is on its screen.
            let track = |out| unsafe { sys::ghostty_terminal_grid_ref_track(terminal, point, out) };
            // SAFETY: `track` stores a tracked reference on success, which
            // `ghostty_tracked_grid_ref_free` frees, whether or not the terminal is
            // still alive.
            let tracked = unsafe {
                Owned::create_with(track, sys::ghostty_tracked_grid_ref_free, "tracking a row")
            }?;
            self.anchor = Some(Anchor { tracked, row, y });
        }
        Ok(())
    }
}

impl Anchor {
    /// How many rows the main screen has dropped, measured from where the anchor is now,
    /// or `None` if that can't be known: the anchor's row was dropped, or the anchor moved
    /// down, which only rows moved within the screen do.
    ///
    /// # Safety
    ///
    /// The terminal the anchor belongs to must be used by nothing else during the call.
    unsafe fn dropped(&self) -> Option<u64> {
        let mut point = sys::GhosttyPointCoordinate { x: 0, y: 0 };
        // SAFETY: the reference is live, and SCREEN coordinates are written to `point`.
        let result = unsafe {
            sys::ghostty_tracked_grid_ref_point(
                self.tracked.as_ptr(),
                sys::GhosttyPointTag::GHOSTTY_POINT_TAG_SCREEN,
                &raw mut point,
            )
        };
        if result == sys::GhosttyResult::GHOSTTY_NO_VALUE {
            return None;
        }
        check(result, "finding a tracked row").expect("finding a tracked row doesn't allocate");
        let y = u64::from(point.y);
        (y <= self.y).then(|| self.row - y)
    }
}

/// Reads `data` from `terminal` into `out`.
///
/// # Safety
///
/// `terminal` must be a live handle that nothing else uses during the call, and `T` the
/// output type libghostty documents for `data`.
unsafe fn get<T>(terminal: sys::GhosttyTerminal, data: sys::GhosttyTerminalData, out: &mut T) {
    // SAFETY: the caller's guarantees.
    let result =
        unsafe { sys::ghostty_terminal_get(terminal, data, std::ptr::from_mut(out).cast()) };
    check(result, "reading the terminal's history")
        .expect("reading terminal data doesn't allocate");
}

/// Rows of a terminal's history, from [`Terminal::read_rows`](crate::Terminal::read_rows).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Rows {
    /// The number of `rows[0]`.
    pub first_row: u64,
    /// The rows, oldest first.
    pub rows: Vec<Row>,
}

/// Reads rows anywhere in a terminal's history, by scrolling its viewport there and
/// reading it with a render state of its own.
///
/// Reading clears the marks libghostty keeps on rows that changed, so the screen's
/// reader must read every row after it.
pub(crate) struct HistoryReader {
    reader: ScreenReader,
    /// The viewport as last read; kept to reuse its allocations.
    viewport: Screen,
}

impl HistoryReader {
    /// Returns a reader that hasn't read anything yet.
    ///
    /// # Errors
    ///
    /// Returns [`VtError::OutOfMemory`] if libghostty can't allocate its render state.
    pub(crate) fn new() -> Result<Self, VtError> {
        Ok(Self {
            reader: ScreenReader::new()?,
            viewport: Screen::default(),
        })
    }

    /// Copies the rows `rows` of `terminal`, numbered as `history` says, leaving out
    /// rows it doesn't have. `height` is the terminal's height, and `history` must be its
    /// history, or the wrong rows are read. Scrolls the viewport to read and always leaves
    /// it at the bottom of the screen, where the rest of the crate expects it.
    ///
    /// # Errors
    ///
    /// Returns [`VtError::OutOfMemory`] if libghostty can't allocate while reading.
    ///
    /// # Safety
    ///
    /// `terminal` must be a live handle that nothing else uses during the call.
    pub(crate) unsafe fn read(
        &mut self,
        terminal: sys::GhosttyTerminal,
        history: History,
        height: u16,
        rows: Range<u64>,
    ) -> Result<Rows, VtError> {
        let first_row = rows.start.max(history.oldest_row);
        let end = rows.end.min(history.top_row + u64::from(height));
        let mut read = Rows {
            first_row,
            rows: Vec::new(),
        };
        let scrollback = history.top_row - history.oldest_row;
        let mut row = first_row;
        while row < end {
            // The viewport stops at the bottom of the screen.
            let y = row - history.oldest_row;
            let top = y.min(scrollback);
            // SAFETY: the caller guarantees `terminal`.
            unsafe {
                scroll_viewport(
                    terminal,
                    sys::GhosttyTerminalScrollViewportTag::GHOSTTY_TERMINAL_SCROLL_VIEWPORT_ROW,
                    top,
                );
            };
            // A fresh render state, so every row is read whatever the last read was.
            self.reader.read_every_row_next_update();
            // SAFETY: the caller guarantees `terminal`, and this reader reads no other.
            let result = unsafe { self.reader.update(terminal, &mut self.viewport) };
            // SAFETY: as above.
            unsafe { return_to_bottom(terminal) };
            result?;
            let skip = usize::try_from(y - top).expect("within the viewport");
            let take = usize::try_from(end - row).unwrap_or(usize::MAX);
            let before = read.rows.len();
            read.rows
                .extend(self.viewport.rows().iter().skip(skip).take(take).cloned());
            let added = read.rows.len() - before;
            assert_ne!(added, 0, "a viewport scrolled to row {top} shows row {row}");
            row += u64::try_from(added).expect("a row count fits in a u64");
        }
        Ok(read)
    }
}

/// Scrolls `terminal`'s viewport back to the bottom of the screen, leaving nothing of
/// the read behind.
///
/// libghostty keeps the viewport's place in its scrollback as a tracked pin, and
/// scrolling to the bottom doesn't move it. A pin in a blank row stops a resize that
/// takes rows away from trimming that row, so a pin left there by a read would make the
/// resize push rows into the scrollback instead. The pin starts on the oldest row;
/// scrolling to row 0 doesn't move it, so it's moved to row 1 instead. A resize only
/// ever trims rows of the screen, and row 1 is above the screen whenever a read moved
/// the pin, which takes two rows of scrollback (with less, every scroll is to the top or
/// the bottom, which leave the pin alone).
///
/// # Safety
///
/// `terminal` must be a live handle that nothing else uses during the call.
unsafe fn return_to_bottom(terminal: sys::GhosttyTerminal) {
    for (tag, row) in [
        (
            sys::GhosttyTerminalScrollViewportTag::GHOSTTY_TERMINAL_SCROLL_VIEWPORT_ROW,
            1,
        ),
        (
            sys::GhosttyTerminalScrollViewportTag::GHOSTTY_TERMINAL_SCROLL_VIEWPORT_BOTTOM,
            0,
        ),
    ] {
        // SAFETY: the caller guarantees `terminal`.
        unsafe { scroll_viewport(terminal, tag, row) };
    }
}

/// Scrolls `terminal`'s viewport as `tag` says, to `row` for
/// `GHOSTTY_TERMINAL_SCROLL_VIEWPORT_ROW`.
///
/// # Safety
///
/// `terminal` must be a live handle that nothing else uses during the call.
unsafe fn scroll_viewport(
    terminal: sys::GhosttyTerminal,
    tag: sys::GhosttyTerminalScrollViewportTag,
    row: u64,
) {
    let behavior = sys::GhosttyTerminalScrollViewport {
        tag,
        value: sys::GhosttyTerminalScrollViewportValue {
            row: usize::try_from(row).expect("a screen row fits in a usize"),
        },
    };
    // SAFETY: the caller guarantees `terminal`; the tag is one libghostty knows.
    let result = unsafe { sys::ghostty_terminal_scroll_viewport(terminal, behavior) };
    check(result, "scrolling the viewport").expect("scrolling the viewport doesn't allocate");
}
