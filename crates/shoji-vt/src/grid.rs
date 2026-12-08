//! Sizes and limits that describe a terminal's grid.

use std::fmt;
use std::num::NonZeroU16;

/// A screen's dimensions in rows and columns. Never zero in either direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GridSize {
    rows: NonZeroU16,
    cols: NonZeroU16,
}

impl GridSize {
    /// Returns the size `rows` × `cols`.
    ///
    /// # Errors
    ///
    /// Returns [`ZeroGridSize`] if either dimension is zero.
    pub fn new(rows: u16, cols: u16) -> Result<Self, ZeroGridSize> {
        match (NonZeroU16::new(rows), NonZeroU16::new(cols)) {
            (Some(rows), Some(cols)) => Ok(Self { rows, cols }),
            _ => Err(ZeroGridSize { rows, cols }),
        }
    }

    /// The number of rows.
    #[must_use]
    pub const fn rows(self) -> u16 {
        self.rows.get()
    }

    /// The number of columns.
    #[must_use]
    pub const fn cols(self) -> u16 {
        self.cols.get()
    }
}

impl fmt::Display for GridSize {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}×{}", self.rows, self.cols)
    }
}

/// A grid size with a zero dimension, which no terminal can have.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("a grid needs at least one row and one column, not {rows}×{cols}")]
pub struct ZeroGridSize {
    /// The rows that were asked for.
    pub rows: u16,
    /// The columns that were asked for.
    pub cols: u16,
}

/// About how many lines of scrollback a terminal keeps above its screen.
///
/// The oldest lines are discarded once there are more, so a pane's memory stays bounded
/// however much its program prints. The limit is approximate: libghostty stores lines
/// in pages and discards a whole page at a time, so a terminal can keep up to a page
/// more or fewer. A page holds a few hundred lines at common widths, thousands on a very
/// narrow screen, and fewer when lines use many styles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ScrollbackLimit {
    lines: usize,
}

impl ScrollbackLimit {
    /// Keeps about `lines` lines of scrollback.
    #[must_use]
    pub const fn lines(lines: usize) -> Self {
        Self { lines }
    }

    /// The approximate maximum number of lines kept.
    #[must_use]
    pub const fn max_lines(self) -> usize {
        self.lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_size_rejects_a_zero_dimension() {
        assert_eq!(
            GridSize::new(0, 80),
            Err(ZeroGridSize { rows: 0, cols: 80 })
        );
        assert_eq!(
            GridSize::new(24, 0),
            Err(ZeroGridSize { rows: 24, cols: 0 })
        );
    }

    #[test]
    fn grid_size_keeps_its_dimensions() {
        let size = GridSize::new(24, 80).unwrap();
        assert_eq!((size.rows(), size.cols()), (24, 80));
        assert_eq!(size.to_string(), "24×80");
    }
}
