//! Reads a terminal's visible screen through libghostty's render state.

#![allow(
    unsafe_code,
    reason = "reads libghostty's render state; each call has a safety argument"
)]

use shoji_vt_sys as sys;

use crate::VtError;
use crate::ffi::{Owned, check};
use crate::screen::{CellWidth, Cursor, CursorPosition, CursorShape, Row, Screen};
use crate::style::{Attributes, Color, Rgb, Style, Underline};

/// Grapheme clusters longer than this many codepoints are rare; the scratch buffer
/// grows when one appears.
const TYPICAL_GRAPHEME_LEN: usize = 8;

/// What it takes to copy a terminal's changed rows into a [`Screen`].
///
/// The render state remembers which rows changed since it last read the terminal; the
/// iterator and cell handles are reused for every read, so a steady stream of updates
/// doesn't allocate (except after [`ScreenReader::read_every_row_next_update`]).
pub(crate) struct ScreenReader {
    state: Owned<sys::GhosttyRenderStateImpl>,
    rows: Owned<sys::GhosttyRenderStateRowIteratorImpl>,
    cells: Owned<sys::GhosttyRenderStateRowCellsImpl>,
    /// The palette, read when a cell's underline color needs it. `None` until then in
    /// each update.
    palette: Option<[sys::GhosttyColorRgb; 256]>,
    /// Scratch space for one cell's grapheme cluster.
    graphemes: Vec<u32>,
    /// Whether the next update starts from a fresh render state, so it reads every row.
    read_every_row: bool,
}

impl ScreenReader {
    /// Returns a reader that hasn't read any terminal yet.
    ///
    /// # Errors
    ///
    /// Returns [`VtError::OutOfMemory`] if libghostty can't allocate its render state.
    pub(crate) fn new() -> Result<Self, VtError> {
        let state = new_render_state()?;
        // SAFETY: each pair is a libghostty constructor and its matching free function.
        let rows = unsafe {
            Owned::create(
                sys::ghostty_render_state_row_iterator_new,
                sys::ghostty_render_state_row_iterator_free,
                "reading the screen",
            )
        }?;
        // SAFETY: as above.
        let cells = unsafe {
            Owned::create(
                sys::ghostty_render_state_row_cells_new,
                sys::ghostty_render_state_row_cells_free,
                "reading the screen",
            )
        }?;
        Ok(Self {
            state,
            rows,
            cells,
            palette: None,
            graphemes: vec![0; TYPICAL_GRAPHEME_LEN],
            read_every_row: false,
        })
    }

    /// Makes the next update read every row, for when the terminal may have changed a
    /// row without marking it dirty. Rows whose contents didn't change still aren't
    /// reported as changed.
    ///
    /// That update allocates a new render state, as the first one does.
    pub(crate) fn read_every_row_next_update(&mut self) {
        self.read_every_row = true;
    }

    /// Copies the rows of `terminal` that changed since the last call into `screen`, and
    /// its cursor.
    ///
    /// The first call, any call after the number of rows changed, and the first call
    /// after [`ScreenReader::read_every_row_next_update`] read every row.
    ///
    /// # Errors
    ///
    /// Returns [`VtError::OutOfMemory`] if libghostty can't allocate while reading.
    ///
    /// # Safety
    ///
    /// `terminal` must be a live terminal handle that nothing else uses during the call,
    /// and every call must pass the same terminal.
    pub(crate) unsafe fn update(
        &mut self,
        terminal: sys::GhosttyTerminal,
        screen: &mut Screen,
    ) -> Result<(), VtError> {
        use sys::GhosttyRenderStateDirty as Dirty;

        // A render state copies again only the rows the terminal marked dirty, and has no
        // call to forget the rest, so start over with one that has copied nothing.
        if self.read_every_row {
            self.state = new_render_state()?;
            self.read_every_row = false;
        }
        // SAFETY: the render state is live; the caller guarantees `terminal`.
        let result = unsafe { sys::ghostty_render_state_update(self.state.as_ptr(), terminal) };
        check(result, "reading the screen")?;
        self.palette = None;

        let mut rows: u16 = 0;
        // SAFETY: the number of rows is a `uint16_t`.
        expect_success(unsafe {
            self.get(
                sys::GhosttyRenderStateData::GHOSTTY_RENDER_STATE_DATA_ROWS,
                &mut rows,
            )
        });
        let resized = screen.begin_update(rows);

        let mut dirty = Dirty::GHOSTTY_RENDER_STATE_DIRTY_FALSE;
        // SAFETY: the dirty state is a `GhosttyRenderStateDirty`.
        expect_success(unsafe {
            self.get(
                sys::GhosttyRenderStateData::GHOSTTY_RENDER_STATE_DATA_DIRTY,
                &mut dirty,
            )
        });
        if resized && dirty != Dirty::GHOSTTY_RENDER_STATE_DIRTY_FULL {
            let full = Dirty::GHOSTTY_RENDER_STATE_DIRTY_FULL;
            // SAFETY: the dirty option takes a `GhosttyRenderStateDirty*`, read during the call.
            let result = unsafe {
                sys::ghostty_render_state_set(
                    self.state.as_ptr(),
                    sys::GhosttyRenderStateOption::GHOSTTY_RENDER_STATE_OPT_DIRTY,
                    (&raw const full).cast(),
                )
            };
            expect_success(result);
            dirty = full;
        }
        if dirty != Dirty::GHOSTTY_RENDER_STATE_DIRTY_FALSE {
            self.read_dirty_rows(screen);
            // SAFETY: the caller guarantees `terminal`.
            unsafe { clear_unmarked_spacer_heads(terminal, screen) };
            // SAFETY: the render state is live.
            expect_success(unsafe { sys::ghostty_render_state_clean(self.state.as_ptr()) });
        }
        screen.set_cursor(self.cursor());
        Ok(())
    }

    /// Copies every row the render state marks dirty into `screen`.
    fn read_dirty_rows(&mut self, screen: &mut Screen) {
        let mut rows = self.rows.as_ptr();
        // SAFETY: the row iterator option fills in the `GhosttyRenderStateRowIterator`
        // that `rows` holds, which is live.
        expect_success(unsafe {
            self.get(
                sys::GhosttyRenderStateData::GHOSTTY_RENDER_STATE_DATA_ROW_ITERATOR,
                &mut rows,
            )
        });
        let mut y: u16 = 0;
        // SAFETY: the iterator is live and was just filled from the updated render state,
        // which isn't updated again until this loop ends.
        while unsafe {
            sys::ghostty_render_state_row_iterator_next_dirty(self.rows.as_ptr(), &raw mut y)
        } {
            let mut cells = self.cells.as_ptr();
            // SAFETY: the iterator is on a row; the cells option fills in the live
            // `GhosttyRenderStateRowCells` that `cells` holds.
            let result = unsafe {
                sys::ghostty_render_state_row_get(
                    self.rows.as_ptr(),
                    sys::GhosttyRenderStateRowData::GHOSTTY_RENDER_STATE_ROW_DATA_CELLS,
                    (&raw mut cells).cast(),
                )
            };
            expect_success(result);
            screen.fill_row(y, |row| {
                // SAFETY: the cells handle was just filled for this row.
                while unsafe { sys::ghostty_render_state_row_cells_next(self.cells.as_ptr()) } {
                    self.read_cell(row);
                }
            });
        }
    }

    /// Appends the cell the cells handle is on to `row`.
    fn read_cell(&mut self, row: &mut Row) {
        use sys::GhosttyCellContentTag as Content;
        use sys::GhosttyRenderStateRowCellsData as Data;

        let mut raw: sys::GhosttyCell = 0;
        // SAFETY: the raw cell is a `GhosttyCell`.
        expect_success(unsafe {
            self.cell_get(Data::GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_RAW, &mut raw)
        });
        let cell = RawCell::decode(raw);

        let bg_only = cell.content == Content::GHOSTTY_CELL_CONTENT_BG_COLOR_PALETTE
            || cell.content == Content::GHOSTTY_CELL_CONTENT_BG_COLOR_RGB;
        let style = if cell.has_styling {
            self.styled_cell_style()
        } else if bg_only {
            Style {
                background: self.resolved_color(Data::GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_BG_COLOR),
                ..Style::default()
            }
        } else {
            Style::default()
        };

        let width = cell.width();
        if cell.content == Content::GHOSTTY_CELL_CONTENT_CODEPOINT_GRAPHEME {
            let graphemes = self.graphemes();
            row.push_cell(
                graphemes.iter().map(|&codepoint| to_char(codepoint)),
                width,
                style,
            );
        } else {
            let text = (cell.codepoint != 0 && !bg_only).then(|| to_char(cell.codepoint));
            row.push_cell(text.into_iter(), width, style);
        }
    }

    /// The style of the current cell, which has styling of its own.
    fn styled_cell_style(&mut self) -> Style {
        use sys::GhosttyRenderStateRowCellsData as Data;

        let mut style = sys::GhosttyStyle {
            fg_color: NO_STYLE_COLOR,
            bg_color: NO_STYLE_COLOR,
            underline_color: NO_STYLE_COLOR,
            flags: 0,
            reserved: 0,
        };
        // SAFETY: the style is a `GhosttyStyle`.
        expect_success(unsafe {
            self.cell_get(Data::GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_STYLE, &mut style)
        });
        Style {
            foreground: self.resolved_color(Data::GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_FG_COLOR),
            background: self.resolved_color(Data::GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_BG_COLOR),
            underline_color: self.style_color(style.underline_color),
            attributes: attributes(style.flags),
            underline: underline(style.flags),
        }
    }

    /// Reads one of the cell's resolved colors, which libghostty looks up in the palette.
    fn resolved_color(&self, data: sys::GhosttyRenderStateRowCellsData) -> Color {
        let mut rgb = sys::GhosttyColorRgb { r: 0, g: 0, b: 0 };
        // SAFETY: the cell's foreground and background colors are `GhosttyColorRgb`.
        match unsafe { self.cell_get(data, &mut rgb) } {
            sys::GhosttyResult::GHOSTTY_NO_VALUE => Color::Default,
            result => {
                expect_success(result);
                Color::Rgb(to_rgb(rgb))
            }
        }
    }

    /// Resolves a color from a cell's style, looking palette colors up in the palette.
    fn style_color(&mut self, color: sys::GhosttyStyleColor) -> Color {
        use sys::GhosttyStyleColorTag as Tag;

        let tag = sys::GhosttyStyleColorTag(color.tag.into());
        if tag == Tag::GHOSTTY_STYLE_COLOR_RGB {
            // SAFETY: the tag says the value holds an RGB color.
            Color::Rgb(to_rgb(unsafe { color.value.rgb }))
        } else if tag == Tag::GHOSTTY_STYLE_COLOR_PALETTE {
            // SAFETY: the tag says the value holds a palette index.
            let index = unsafe { color.value.palette };
            Color::Rgb(to_rgb(self.palette()[usize::from(index)]))
        } else {
            Color::Default
        }
    }

    /// The terminal's current palette, read once per update.
    fn palette(&mut self) -> &[sys::GhosttyColorRgb; 256] {
        if self.palette.is_none() {
            let mut palette = [sys::GhosttyColorRgb { r: 0, g: 0, b: 0 }; 256];
            // SAFETY: the palette is a `GhosttyColorRgb[256]`.
            expect_success(unsafe {
                self.get(
                    sys::GhosttyRenderStateData::GHOSTTY_RENDER_STATE_DATA_COLOR_PALETTE,
                    &mut palette,
                )
            });
            self.palette = Some(palette);
        }
        self.palette.as_ref().expect("filled in just above")
    }

    /// The current cell's grapheme cluster, as codepoints.
    fn graphemes(&mut self) -> &[u32] {
        loop {
            let mut buffer = sys::GhosttyCodepointBuffer {
                ptr: self.graphemes.as_mut_ptr(),
                cap: self.graphemes.len(),
                len: 0,
            };
            // SAFETY: the buffer points to `cap` writable codepoints in `self.graphemes`,
            // which outlives the call.
            let result = unsafe {
                self.cell_get(
                    sys::GhosttyRenderStateRowCellsData::GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_BUF,
                    &mut buffer,
                )
            };
            if result == sys::GhosttyResult::GHOSTTY_OUT_OF_SPACE {
                self.graphemes.resize(buffer.len, 0);
                continue;
            }
            expect_success(result);
            return &self.graphemes[..buffer.len];
        }
    }

    /// The cursor, as of the last update.
    fn cursor(&self) -> Cursor {
        use sys::GhosttyCursorStyle as Shape;

        let mut cursor = sys::GhosttyRenderStateCursor {
            size: size_of::<sys::GhosttyRenderStateCursor>(),
            viewport_has_value: false,
            viewport_x: 0,
            viewport_y: 0,
            wide_tail: false,
            visible: false,
            blinking: false,
            password_input: false,
            visual_style: Shape::GHOSTTY_CURSOR_STYLE_BLOCK,
        };
        // SAFETY: the cursor is a sized `GhosttyRenderStateCursor` whose size is set.
        expect_success(unsafe {
            self.get(
                sys::GhosttyRenderStateData::GHOSTTY_RENDER_STATE_DATA_CURSOR,
                &mut cursor,
            )
        });
        let shape = match cursor.visual_style {
            Shape::GHOSTTY_CURSOR_STYLE_BAR => CursorShape::Bar,
            Shape::GHOSTTY_CURSOR_STYLE_UNDERLINE => CursorShape::Underline,
            Shape::GHOSTTY_CURSOR_STYLE_BLOCK_HOLLOW => CursorShape::HollowBlock,
            // Block, and any shape a newer libghostty adds.
            _ => CursorShape::Block,
        };
        Cursor {
            position: cursor.viewport_has_value.then_some(CursorPosition {
                row: cursor.viewport_y,
                col: cursor.viewport_x,
            }),
            visible: cursor.visible,
            blinking: cursor.blinking,
            shape,
        }
    }

    /// Reads `data` from the render state into `out`.
    ///
    /// # Safety
    ///
    /// `T` must be the output type that `data` documents in render.h.
    unsafe fn get<T>(&self, data: sys::GhosttyRenderStateData, out: &mut T) -> sys::GhosttyResult {
        // SAFETY: the render state is live; the caller guarantees `out`'s type.
        unsafe {
            sys::ghostty_render_state_get(self.state.as_ptr(), data, std::ptr::from_mut(out).cast())
        }
    }

    /// Reads `data` about the cell the cells handle is on into `out`.
    ///
    /// # Safety
    ///
    /// `T` must be the output type that `data` documents in render.h, and the cells handle
    /// must be on a cell of a row from the current update.
    unsafe fn cell_get<T>(
        &self,
        data: sys::GhosttyRenderStateRowCellsData,
        out: &mut T,
    ) -> sys::GhosttyResult {
        // SAFETY: the cells handle is live; the caller guarantees its position and `out`'s
        // type.
        unsafe {
            sys::ghostty_render_state_row_cells_get(
                self.cells.as_ptr(),
                data,
                std::ptr::from_mut(out).cast(),
            )
        }
    }
}

/// Clears the spacer heads in `screen` that `terminal` cleared without marking their rows
/// dirty.
///
/// When a wide character that wrapped to the next row is overwritten, libghostty 1.0.2
/// turns the spacer head it left at the end of the row above into an empty narrow cell,
/// but marks only the row it wrote dirty (`Terminal.writeCell`). A write marks its own
/// row, so this needs checking only in an update that found some row dirty, and only
/// for rows that still end in a spacer head: one cell lookup each.
///
/// # Safety
///
/// `terminal` must be a live terminal handle that nothing else uses during the call.
unsafe fn clear_unmarked_spacer_heads(terminal: sys::GhosttyTerminal, screen: &mut Screen) {
    for y in 0..screen.rows().len() {
        let row = &screen.rows()[y];
        if !row.ends_in_spacer_head() {
            continue;
        }
        let x = row.cells().len() - 1;
        let x = u16::try_from(x).expect("a row has one cell per column, a u16");
        let y = u16::try_from(y).expect("the screen has one row per terminal row, a u16");
        // SAFETY: the caller guarantees `terminal`; the screen is the terminal's size.
        if !unsafe { is_spacer_head(terminal, x, y) } {
            screen.clear_spacer_head(y);
        }
    }
}

/// Whether the cell at (`x`, `y`) of `terminal`'s viewport is a spacer head.
///
/// # Safety
///
/// `terminal` must be a live terminal handle that nothing else uses during the call,
/// and the cell must be on its screen.
unsafe fn is_spacer_head(terminal: sys::GhosttyTerminal, x: u16, y: u16) -> bool {
    let point = sys::GhosttyPoint {
        tag: sys::GhosttyPointTag::GHOSTTY_POINT_TAG_VIEWPORT,
        value: sys::GhosttyPointValue {
            coordinate: sys::GhosttyPointCoordinate { x, y: u32::from(y) },
        },
    };
    let mut grid_ref = sys::GhosttyGridRef {
        node: std::ptr::null_mut(),
        x: 0,
        y: 0,
    };
    // SAFETY: the caller guarantees `terminal` and that the point is on its screen;
    // `grid_ref` is a place for the reference, used before the terminal next changes.
    expect_success(unsafe { sys::ghostty_terminal_grid_ref(terminal, point, &raw mut grid_ref) });
    let mut raw: sys::GhosttyCell = 0;
    // SAFETY: `grid_ref` was just filled in, and `raw` is a place for a `GhosttyCell`.
    expect_success(unsafe { sys::ghostty_grid_ref_cell(&raw const grid_ref, &raw mut raw) });
    let mut wide = sys::GhosttyCellWide::GHOSTTY_CELL_WIDE_NARROW;
    // SAFETY: the wide property is a `GhosttyCellWide`.
    expect_success(unsafe {
        cell_get(raw, sys::GhosttyCellData::GHOSTTY_CELL_DATA_WIDE, &mut wide)
    });
    wide == sys::GhosttyCellWide::GHOSTTY_CELL_WIDE_SPACER_HEAD
}

/// Returns a render state that hasn't read any terminal yet, so its first update reads
/// every row.
fn new_render_state() -> Result<Owned<sys::GhosttyRenderStateImpl>, VtError> {
    // SAFETY: a libghostty constructor and its matching free function.
    unsafe {
        Owned::create(
            sys::ghostty_render_state_new,
            sys::ghostty_render_state_free,
            "reading the screen",
        )
    }
}

/// What a raw cell value says about itself.
struct RawCell {
    content: sys::GhosttyCellContentTag,
    codepoint: u32,
    wide: sys::GhosttyCellWide,
    has_styling: bool,
}

impl RawCell {
    fn decode(raw: sys::GhosttyCell) -> Self {
        use sys::GhosttyCellData as Data;

        let mut cell = Self {
            content: sys::GhosttyCellContentTag::GHOSTTY_CELL_CONTENT_CODEPOINT,
            codepoint: 0,
            wide: sys::GhosttyCellWide::GHOSTTY_CELL_WIDE_NARROW,
            has_styling: false,
        };
        // SAFETY: the content tag is a `GhosttyCellContentTag`.
        expect_success(unsafe {
            cell_get(raw, Data::GHOSTTY_CELL_DATA_CONTENT_TAG, &mut cell.content)
        });
        // SAFETY: the codepoint is a `uint32_t`.
        expect_success(unsafe {
            cell_get(raw, Data::GHOSTTY_CELL_DATA_CODEPOINT, &mut cell.codepoint)
        });
        // SAFETY: the wide property is a `GhosttyCellWide`.
        expect_success(unsafe { cell_get(raw, Data::GHOSTTY_CELL_DATA_WIDE, &mut cell.wide) });
        // SAFETY: whether the cell has styling is a `bool`.
        expect_success(unsafe {
            cell_get(
                raw,
                Data::GHOSTTY_CELL_DATA_HAS_STYLING,
                &mut cell.has_styling,
            )
        });
        cell
    }

    fn width(&self) -> CellWidth {
        use sys::GhosttyCellWide as Wide;

        match self.wide {
            Wide::GHOSTTY_CELL_WIDE_WIDE => CellWidth::Wide,
            Wide::GHOSTTY_CELL_WIDE_SPACER_TAIL => CellWidth::SpacerTail,
            Wide::GHOSTTY_CELL_WIDE_SPACER_HEAD => CellWidth::SpacerHead,
            // Narrow, and any width a newer libghostty adds.
            _ => CellWidth::Narrow,
        }
    }
}

/// Reads `data` from a raw cell value into `out`.
///
/// # Safety
///
/// `T` must be the output type that `data` documents in screen.h.
unsafe fn cell_get<T>(
    raw: sys::GhosttyCell,
    data: sys::GhosttyCellData,
    out: &mut T,
) -> sys::GhosttyResult {
    // SAFETY: a raw cell is a plain value; the caller guarantees `out`'s type.
    unsafe { sys::ghostty_cell_get(raw, data, std::ptr::from_mut(out).cast()) }
}

/// A style color that sets no color, used to initialize styles before reading them.
const NO_STYLE_COLOR: sys::GhosttyStyleColor = sys::GhosttyStyleColor {
    tag: 0,
    value: sys::GhosttyStyleColorValue { palette: 0 },
};

/// Checks the result of reading a value that the render state always has.
fn expect_success(result: sys::GhosttyResult) {
    check(result, "reading the screen").expect("reading an update's values doesn't allocate");
}

fn to_char(codepoint: u32) -> char {
    char::from_u32(codepoint).unwrap_or(char::REPLACEMENT_CHARACTER)
}

fn to_rgb(color: sys::GhosttyColorRgb) -> Rgb {
    Rgb {
        r: color.r,
        g: color.g,
        b: color.b,
    }
}

fn attributes(flags: sys::GhosttyStyleFlags) -> Attributes {
    const FLAGS: [(u32, Attributes); 8] = [
        (sys::GHOSTTY_STYLE_FLAG_BOLD, Attributes::BOLD),
        (sys::GHOSTTY_STYLE_FLAG_ITALIC, Attributes::ITALIC),
        (sys::GHOSTTY_STYLE_FLAG_FAINT, Attributes::FAINT),
        (sys::GHOSTTY_STYLE_FLAG_BLINK, Attributes::BLINK),
        (sys::GHOSTTY_STYLE_FLAG_INVERSE, Attributes::INVERSE),
        (sys::GHOSTTY_STYLE_FLAG_INVISIBLE, Attributes::INVISIBLE),
        (
            sys::GHOSTTY_STYLE_FLAG_STRIKETHROUGH,
            Attributes::STRIKETHROUGH,
        ),
        (sys::GHOSTTY_STYLE_FLAG_OVERLINE, Attributes::OVERLINE),
    ];
    let flags = u32::from(flags);
    FLAGS
        .iter()
        .filter(|(flag, _)| flags & flag != 0)
        .fold(Attributes::NONE, |all, &(_, attribute)| all.with(attribute))
}

fn underline(flags: sys::GhosttyStyleFlags) -> Underline {
    use sys::GhosttySgrUnderline as Sgr;

    let value = (u32::from(flags) & sys::GHOSTTY_STYLE_UNDERLINE_MASK)
        >> sys::GHOSTTY_STYLE_UNDERLINE_SHIFT;
    match Sgr(value) {
        Sgr::GHOSTTY_SGR_UNDERLINE_NONE => Underline::None,
        Sgr::GHOSTTY_SGR_UNDERLINE_DOUBLE => Underline::Double,
        Sgr::GHOSTTY_SGR_UNDERLINE_CURLY => Underline::Curly,
        Sgr::GHOSTTY_SGR_UNDERLINE_DOTTED => Underline::Dotted,
        Sgr::GHOSTTY_SGR_UNDERLINE_DASHED => Underline::Dashed,
        // Single, and any style a newer libghostty adds.
        _ => Underline::Single,
    }
}
