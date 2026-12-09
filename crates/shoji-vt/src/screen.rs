//! A copy of a terminal's visible screen.

use crate::Style;

/// A copy of a terminal's visible screen: its rows of cells and its cursor.
///
/// [`Terminal::update_screen`](crate::Terminal::update_screen) keeps it current and
/// records which rows each update changed, so a client that has seen the previous
/// state needs only those rows.
///
/// Two screens are equal when they show the same rows and cursor, whichever rows their
/// last updates changed.
#[derive(Debug, Clone, Default)]
pub struct Screen {
    rows: Vec<Row>,
    cursor: Cursor,
    changed_rows: Vec<u16>,
    /// Where the next row is read before it's compared with the current one. Its
    /// contents mean nothing between updates; it's kept to reuse its allocations.
    scratch: Row,
}

impl Screen {
    /// The rows, top to bottom. There is one per terminal row.
    #[must_use]
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// The indexes of the rows whose contents the most recent update changed, in
    /// ascending order.
    ///
    /// A row that was rewritten with what it already showed isn't listed. After the
    /// number of columns changes, every row is listed; when only the number of rows
    /// changes, compare [`Screen::rows`]' length too.
    #[must_use]
    pub fn changed_rows(&self) -> &[u16] {
        &self.changed_rows
    }

    /// The cursor.
    #[must_use]
    pub fn cursor(&self) -> Cursor {
        self.cursor
    }

    /// Starts an update of a screen with `rows` rows: changes the number of rows if it
    /// differs, and forgets which rows the previous update changed.
    ///
    /// Returns whether the number of rows changed, in which case every row must be read.
    pub(crate) fn begin_update(&mut self, rows: u16) -> bool {
        self.changed_rows.clear();
        let rows = usize::from(rows);
        let resized = self.rows.len() != rows;
        self.rows.resize_with(rows, Row::default);
        resized
    }

    /// Sets row `index` to what `fill` writes into an empty row, and records it as
    /// changed if that differs from what it was.
    ///
    /// Rows must be visited in ascending order.
    pub(crate) fn fill_row(&mut self, index: u16, fill: impl FnOnce(&mut Row)) {
        debug_assert!(self.changed_rows.last().is_none_or(|&last| last < index));
        self.scratch.clear();
        fill(&mut self.scratch);
        let row = self
            .rows
            .get_mut(usize::from(index))
            .expect("libghostty reports rows within the size it reported");
        if *row != self.scratch {
            std::mem::swap(row, &mut self.scratch);
            self.changed_rows.push(index);
        }
    }

    /// Makes the spacer head that ends row `index` an empty narrow cell, keeping its
    /// style, and records the row as changed.
    pub(crate) fn clear_spacer_head(&mut self, index: u16) {
        let last = self
            .rows
            .get_mut(usize::from(index))
            .and_then(|row| row.cells.last_mut())
            .expect("only a row that ends in a spacer head has one to clear");
        assert_eq!(last.width, CellWidth::SpacerHead);
        last.width = CellWidth::Narrow;
        if let Err(position) = self.changed_rows.binary_search(&index) {
            self.changed_rows.insert(position, index);
        }
    }

    pub(crate) fn set_cursor(&mut self, cursor: Cursor) {
        self.cursor = cursor;
    }
}

impl PartialEq for Screen {
    fn eq(&self, other: &Self) -> bool {
        self.rows == other.rows && self.cursor == other.cursor
    }
}

impl Eq for Screen {}

/// One row of a [`Screen`]: a cell per column.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Row {
    /// The text of every cell, concatenated.
    text: String,
    cells: Vec<CellData>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CellData {
    /// Where this cell's text ends in `Row::text`. It starts where the previous cell's
    /// ends, so cells need no allocation of their own.
    text_end: u32,
    width: CellWidth,
    style: Style,
}

impl Row {
    /// The cells, left to right.
    pub fn cells(&self) -> impl ExactSizeIterator<Item = Cell<'_>> {
        let mut start = 0;
        self.cells.iter().map(move |data| {
            let cell = self.cell_at(start, data);
            start = data.text_end as usize;
            cell
        })
    }

    /// The text of the whole row, with nothing for empty cells.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Whether the row's last cell is a [`CellWidth::SpacerHead`].
    pub(crate) fn ends_in_spacer_head(&self) -> bool {
        self.cells
            .last()
            .is_some_and(|cell| cell.width == CellWidth::SpacerHead)
    }

    /// Empties the row, keeping its allocations.
    fn clear(&mut self) {
        self.text.clear();
        self.cells.clear();
    }

    /// Appends a cell showing `text` (empty for an empty cell).
    pub(crate) fn push_cell(
        &mut self,
        text: impl Iterator<Item = char>,
        width: CellWidth,
        style: Style,
    ) {
        self.text.extend(text);
        let text_end = u32::try_from(self.text.len())
            .expect("a row's text is at most a few bytes per column, far below 4 GiB");
        self.cells.push(CellData {
            text_end,
            width,
            style,
        });
    }

    fn cell_at(&self, start: usize, data: &CellData) -> Cell<'_> {
        Cell {
            text: &self.text[start..data.text_end as usize],
            width: data.width,
            style: data.style,
        }
    }
}

/// One grid position of a [`Row`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell<'a> {
    /// The grapheme cluster shown in the cell, or empty if the cell shows nothing.
    pub text: &'a str,
    /// How many columns the cell's text occupies.
    pub width: CellWidth,
    /// How the cell is drawn.
    pub style: Style,
}

/// How a cell relates to the columns its text occupies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CellWidth {
    /// The text occupies this one column.
    #[default]
    Narrow,
    /// The text occupies this column and the next, which is a [`CellWidth::SpacerTail`].
    Wide,
    /// The second column of a wide character. Draw nothing here.
    SpacerTail,
    /// The last column of a line that wrapped because the next character was wide and
    /// didn't fit. Draw nothing here.
    SpacerHead,
}

/// Where the cursor is and how it's drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Cursor {
    /// The cursor's cell, or `None` if it isn't on the visible screen.
    pub position: Option<CursorPosition>,
    /// Whether the program wants the cursor shown (DECTCEM).
    pub visible: bool,
    /// Whether the program wants the cursor to blink.
    pub blinking: bool,
    /// The cursor's shape.
    pub shape: CursorShape,
}

/// A cursor's cell, counted from the top-left corner of the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CursorPosition {
    /// The row, from 0.
    pub row: u16,
    /// The column, from 0.
    pub col: u16,
}

/// The shape a cursor is drawn in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CursorShape {
    /// A filled block over the cell.
    #[default]
    Block,
    /// The outline of a block.
    HollowBlock,
    /// A vertical bar at the cell's left edge.
    Bar,
    /// A line under the cell.
    Underline,
}
