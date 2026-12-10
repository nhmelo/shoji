//! The owning wrapper around one libghostty terminal.

#![allow(
    unsafe_code,
    reason = "owns the libghostty terminal handle; each call has a safety argument"
)]

use std::any::Any;
use std::ffi::c_void;
use std::fmt;
use std::ops::Range;
use std::panic::{self, AssertUnwindSafe};
use std::ptr::{self, NonNull};
use std::slice;

use shoji_vt_sys as sys;

use crate::ffi::{Owned, check};
use crate::history::{HistoryReader, RowNumbers};
use crate::key::KeyEncoder;
use crate::render::ScreenReader;
use crate::{GridSize, History, KeyEvent, Rows, Screen, ScrollbackLimit, VtError};

/// The state of one pane's terminal: its screen, scrollback, modes and title.
///
/// Bytes a pane's program writes go in through [`Terminal::feed`]. Some of them ask the
/// terminal to answer, such as a device-attributes query; collect those answers with
/// [`Terminal::take_replies`] and write them back to the program. Read what's on the
/// screen, and which rows changed, with [`Terminal::update_screen`]; read any row it keeps,
/// by its row number, with [`Terminal::read_rows`]; or copy out the pane's text with
/// [`Terminal::capture_text`]. Turn the user's keystrokes into the bytes the program
/// expects with [`Terminal::encode_key`].
///
/// A terminal can move between threads but never be shared by two: it is `Send` and not
/// `Sync`. Freeing it frees everything it holds.
pub struct Terminal {
    /// Created by `ghostty_terminal_new` in [`Terminal::new`]; freed only in `Drop`.
    raw: NonNull<sys::GhosttyTerminalImpl>,
    /// What callbacks recorded during the last call into libghostty. Allocated in
    /// [`Terminal::new`], handed to libghostty as the callbacks' userdata, freed in `Drop`.
    effects: NonNull<Effects>,
    size: GridSize,
    reader: ScreenReader,
    screen: Screen,
    row_numbers: RowNumbers,
    history_reader: HistoryReader,
    keys: KeyEncoder,
}

// SAFETY: libghostty-vt creates no threads and keeps no thread-local state (its 1.0.2
// sources use `threadlocal` only in the GUI renderer and crash reporter, which aren't
// part of libghostty-vt). render.h documents updating from a terminal that another
// thread writes to under a lock, so a handle may be used from any thread as long as two
// threads never use it at once. `Terminal` is not `Sync`, so only its one owner can
// call into it. Two terminals on two threads share only libghostty's globals: the Kitty
// image generation counter (`kitty/graphics_storage.zig`), documented as thread-safe
// for separate terminals on separate threads, and the `ghostty_sys_set` settings
// (`terminal/c/sys.zig`), which only that function writes and shoji never calls.
// `Effects` holds only `Send` data.
unsafe impl Send for Terminal {}

impl Terminal {
    /// Returns an empty terminal of `size` that keeps at most `scrollback`.
    ///
    /// The terminal answers queries the way libghostty does by default, keeps no images
    /// (the Kitty graphics protocol is off), and ignores clipboard requests.
    ///
    /// # Errors
    ///
    /// Returns [`VtError::OutOfMemory`] if libghostty can't allocate the terminal.
    ///
    /// # Panics
    ///
    /// Only if libghostty breaks its documented contract.
    pub fn new(size: GridSize, scrollback: ScrollbackLimit) -> Result<Self, VtError> {
        // Made first: once the terminal exists, only a whole `Self` frees it.
        let reader = ScreenReader::new()?;
        let history_reader = HistoryReader::new()?;
        let keys = KeyEncoder::new()?;
        let mut raw: sys::GhosttyTerminal = ptr::null_mut();
        // SAFETY: `raw` is a valid place for the new handle. A null allocator selects
        // libghostty's default allocator. Both dimensions are nonzero.
        let result = unsafe {
            sys::ghostty_terminal_new(ptr::null(), &raw mut raw, size.cols(), size.rows())
        };
        check(result, "creating a terminal")?;
        let raw = NonNull::new(raw).expect("ghostty_terminal_new succeeded, so it stored a handle");
        let effects = NonNull::from(Box::leak(Box::default()));
        // From here on, `Drop` frees everything if a later step fails.
        let mut terminal = Self {
            raw,
            effects,
            size,
            reader,
            screen: Screen::default(),
            row_numbers: RowNumbers::new(),
            history_reader,
            keys,
        };
        terminal.configure(scrollback)?;
        terminal.measure_rows();
        Ok(terminal)
    }

    /// Processes bytes the pane's program wrote, updating the terminal's state.
    ///
    /// Any byte sequence is accepted: malformed or unsupported sequences are skipped.
    pub fn feed(&mut self, bytes: &[u8]) {
        // While grapheme clustering is off, libghostty 1.0.2 joins a zero-width codepoint
        // (a combining mark, say) to the cell before it without marking that cell's row
        // dirty: `Terminal.print`'s zero-width branch skips the `cursorMarkDirty` its
        // clustering branch makes. So when clustering may be off at any point in a feed
        // that could carry such a codepoint (never ASCII), the next update reads every
        // row. If clustering is on before and after a feed but off somewhere in it, the
        // feed turned it back on, and every sequence that can (setting the mode, a soft
        // or full reset) starts with ESC or the C1 CSI byte. Looking for the mode's number
        // instead isn't enough: the parser skips some bytes inside parameters, so
        // "2027" can be spelled with others in between.
        let non_ascii = !bytes.is_ascii();
        let mut clustering_may_be_off = non_ascii
            && (!self.grapheme_clustering()
                || bytes.iter().any(|&byte| matches!(byte, 0x1b | 0x9b)));
        // SAFETY: `raw` is a live handle (see the field). `bytes` is valid for reads for
        // the whole call, and libghostty doesn't keep the pointer. The callbacks it may
        // invoke only touch `effects`, which no Rust reference points to during the call.
        unsafe { sys::ghostty_terminal_vt_write(self.raw.as_ptr(), bytes.as_ptr(), bytes.len()) };
        self.effects_mut().resume_panic();
        clustering_may_be_off |= non_ascii && !self.grapheme_clustering();
        if clustering_may_be_off {
            self.reader.read_every_row_next_update();
        }
        self.measure_rows();
    }

    /// Brings the row numbers up to date after a change that keeps rows whole.
    fn measure_rows(&mut self) {
        // SAFETY: `raw` is a live handle, `&mut self` means nothing else uses it, and the
        // row numbers belong to this terminal alone.
        unsafe { self.row_numbers.measure(self.raw.as_ptr()) };
    }

    /// Whether grapheme clustering (mode 2027) is on.
    fn grapheme_clustering(&self) -> bool {
        self.mode(
            GRAPHEME_CLUSTER_MODE,
            "reading the grapheme clustering mode",
        )
    }

    /// Whether `mode` is set.
    fn mode(&self, mode: sys::GhosttyMode, action: &'static str) -> bool {
        let mut config = sys::GhosttyTerminalModeConfig { mode, value: false };
        // SAFETY: MODE reads and writes a `GhosttyTerminalModeConfig`.
        unsafe {
            self.get(
                sys::GhosttyTerminalData::GHOSTTY_TERMINAL_DATA_MODE,
                &mut config,
                action,
            );
        }
        config.value
    }

    /// Changes the terminal's size, reflowing the main screen's lines to the new width.
    ///
    /// # Errors
    ///
    /// Returns [`VtError::OutOfMemory`] if libghostty can't allocate the larger grid; the
    /// terminal keeps its old size.
    pub fn resize(&mut self, size: GridSize) -> Result<(), VtError> {
        // SAFETY: `raw` is a live handle. Both dimensions are nonzero. Pixel sizes are
        // unknown to the daemon, and libghostty accepts zero for them.
        let result = unsafe {
            sys::ghostty_terminal_resize(self.raw.as_ptr(), size.cols(), size.rows(), 0, 0)
        };
        self.effects_mut().resume_panic();
        check(result, "resizing a terminal")?;
        if size.cols() == self.size.cols() {
            self.measure_rows();
        } else {
            // SAFETY: as in `measure_rows`.
            unsafe { self.row_numbers.rewrapped(self.raw.as_ptr()) };
        }
        self.size = size;
        Ok(())
    }

    /// The terminal's current size.
    #[must_use]
    pub fn size(&self) -> GridSize {
        self.size
    }

    /// Brings the terminal's [`Screen`] up to date and returns it.
    ///
    /// [`Screen::changed_rows`] lists the rows that changed since the previous call; the
    /// first call, and the first after the number of columns changes, lists every row.
    ///
    /// # Errors
    ///
    /// Returns [`VtError::OutOfMemory`] if libghostty can't allocate while reading; the
    /// screen is then left as the last successful update made it.
    pub fn update_screen(&mut self) -> Result<&Screen, VtError> {
        // SAFETY: `raw` is a live handle, `&mut self` means nothing else uses it, and
        // `reader` belongs to this terminal alone.
        unsafe { self.reader.update(self.raw.as_ptr(), &mut self.screen) }?;
        Ok(&self.screen)
    }

    /// The screen as of the last [`Terminal::update_screen`]; empty before the first.
    #[must_use]
    pub fn screen(&self) -> &Screen {
        &self.screen
    }

    /// Where the screen sits in the terminal's history, in row numbers.
    #[must_use]
    pub fn history(&self) -> History {
        self.row_numbers.history()
    }

    /// Copies the rows numbered `rows` in the current [`History::generation`], leaving out
    /// those the terminal doesn't have: before [`History::oldest_row`], or below the
    /// screen.
    ///
    /// # Errors
    ///
    /// Returns [`VtError::OutOfMemory`] if libghostty can't allocate while reading.
    pub fn read_rows(&mut self, rows: Range<u64>) -> Result<Rows, VtError> {
        let history = self.history();
        // SAFETY: `raw` is a live handle, and `&mut self` means nothing else uses it.
        let read = unsafe {
            self.history_reader
                .read(self.raw.as_ptr(), history, self.size.rows(), rows)
        };
        // Reading clears the marks libghostty keeps on rows that changed, which the
        // screen's reader relies on.
        self.reader.read_every_row_next_update();
        read
    }

    /// Appends to `out` the bytes that `event` sends to the pane's program.
    ///
    /// The encoding follows the keyboard modes the program asked for, such as application
    /// cursor keys or the kitty keyboard protocol. Events the program shouldn't receive,
    /// such as most key releases or keys an input method is composing, append nothing.
    ///
    /// # Errors
    ///
    /// Returns [`VtError::OutOfMemory`] if libghostty can't allocate while encoding.
    pub fn encode_key(&mut self, event: &KeyEvent, out: &mut Vec<u8>) -> Result<(), VtError> {
        // SAFETY: `raw` is a live handle, and `&mut self` means nothing else uses it.
        unsafe { self.keys.encode(self.raw.as_ptr(), event, out) }
    }

    /// Takes the bytes the terminal wants written back to the pane's program, in order.
    ///
    /// They answer queries in the fed bytes, such as device attributes or cursor
    /// position reports. Returns an empty vector, without allocating, if there are none.
    pub fn take_replies(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.effects_mut().replies)
    }

    /// The title the pane's program set (OSC 0 or 2), or an empty string if it set none.
    ///
    /// Invalid UTF-8 in the title is replaced with U+FFFD.
    ///
    /// # Panics
    ///
    /// Only if libghostty breaks its documented contract.
    #[must_use]
    pub fn title(&self) -> String {
        let mut title = sys::GhosttyString {
            ptr: ptr::null(),
            len: 0,
        };
        // SAFETY: `raw` is a live handle and `title` is the documented output type.
        let result = unsafe {
            sys::ghostty_terminal_get(
                self.raw.as_ptr(),
                sys::GhosttyTerminalData::GHOSTTY_TERMINAL_DATA_TITLE,
                (&raw mut title).cast(),
            )
        };
        check(result, "reading the title").expect("reading the title doesn't allocate");
        if title.len == 0 {
            return String::new();
        }
        // SAFETY: libghostty returned `len` readable bytes at `ptr`, borrowed from the
        // terminal until its next mutating call. `&self` rules one out while we copy.
        let bytes = unsafe { slice::from_raw_parts(title.ptr, title.len) };
        String::from_utf8_lossy(bytes).into_owned()
    }

    /// Returns the new title if the program changed it since the last call, else `None`.
    pub fn take_title_change(&mut self) -> Option<String> {
        let changed = std::mem::take(&mut self.effects_mut().title_changed);
        changed.then(|| self.title())
    }

    /// The pane's text as a user copying it would get it: up to `scrollback_rows` rows of
    /// the scrollback (the most recent ones), then the screen. Pass `usize::MAX` for the
    /// whole scrollback, 0 for the screen alone. While the program uses the alternate
    /// screen (as full-screen programs do), only that screen, which has no scrollback.
    ///
    /// Lines the terminal wrapped are joined back into one, trailing spaces are removed
    /// and trailing blank lines dropped. Styles are left out. A wrapped line that starts
    /// above the rows asked for is captured from its first row asked for.
    ///
    /// # Errors
    ///
    /// Returns [`VtError::OutOfMemory`] if libghostty can't allocate while formatting.
    ///
    /// # Panics
    ///
    /// Only if libghostty breaks its documented contract.
    pub fn capture_text(&self, scrollback_rows: usize) -> Result<String, VtError> {
        let terminal = self.raw.as_ptr();
        // SAFETY: `terminal` is a live handle and `out` a place for the formatter. A null
        // allocator selects the default one.
        let new = |out| unsafe { sys::ghostty_formatter_terminal_new(ptr::null(), out, terminal) };
        // SAFETY: `new` stores a formatter on success, and `ghostty_formatter_free` frees
        // it. The formatter borrows the terminal, which outlives it: it is dropped at the
        // end of this call.
        let formatter =
            unsafe { Owned::create_with(new, sys::ghostty_formatter_free, "capturing text") }?;
        let unwrap = true;
        // SAFETY: the formatter is live, and UNWRAP takes a `bool*`, which libghostty
        // copies before returning.
        let result = unsafe {
            sys::ghostty_formatter_set(
                formatter.as_ptr(),
                sys::GhosttyFormatterOption::GHOSTTY_FORMATTER_OPT_UNWRAP,
                (&raw const unwrap).cast(),
            )
        };
        check(result, "capturing text")?;
        if let Some(selection) = self.recent_rows(scrollback_rows) {
            // SAFETY: the formatter is live, and SELECTION takes a `GhosttySelection*`,
            // which libghostty copies. Its grid references stay valid until the terminal
            // changes, which `&self` rules out until we return.
            let result = unsafe {
                sys::ghostty_formatter_set(
                    formatter.as_ptr(),
                    sys::GhosttyFormatterOption::GHOSTTY_FORMATTER_OPT_SELECTION,
                    (&raw const selection).cast(),
                )
            };
            check(result, "capturing text")?;
        }

        let mut len = 0;
        // SAFETY: the formatter is live; a null buffer asks only for the size, written
        // to `len`. `&self` rules out a change to the terminal until we return.
        let result = unsafe {
            sys::ghostty_formatter_format_buf(formatter.as_ptr(), ptr::null_mut(), 0, &raw mut len)
        };
        if result != sys::GhosttyResult::GHOSTTY_OUT_OF_SPACE {
            check(result, "capturing text")?;
            return Ok(String::new());
        }
        let mut text = vec![0; len];
        // SAFETY: the formatter is live and `text` has room for `len` bytes, the size
        // libghostty just asked for; the terminal hasn't changed since.
        let result = unsafe {
            sys::ghostty_formatter_format_buf(
                formatter.as_ptr(),
                text.as_mut_ptr(),
                len,
                &raw mut len,
            )
        };
        check(result, "capturing text")?;
        text.truncate(len);
        Ok(String::from_utf8(text)
            .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned()))
    }

    /// A selection of the screen and its last `scrollback_rows` rows of scrollback, or
    /// `None` if that is all the terminal has.
    fn recent_rows(&self, scrollback_rows: usize) -> Option<sys::GhosttySelection> {
        let mut kept: usize = 0;
        // SAFETY: SCROLLBACK_ROWS writes a `size_t`.
        unsafe {
            self.get(
                sys::GhosttyTerminalData::GHOSTTY_TERMINAL_DATA_SCROLLBACK_ROWS,
                &mut kept,
                "counting scrollback rows",
            );
        }
        let skipped = kept
            .checked_sub(scrollback_rows)
            .filter(|&skipped| skipped > 0)?;
        let size = self.size();
        let start = self.grid_ref(
            sys::GhosttyPointTag::GHOSTTY_POINT_TAG_SCREEN,
            0,
            u32::try_from(skipped).expect("scrollback rows fit libghostty's coordinates"),
        );
        let end = self.grid_ref(
            sys::GhosttyPointTag::GHOSTTY_POINT_TAG_ACTIVE,
            size.cols() - 1,
            u32::from(size.rows() - 1),
        );
        Some(sys::GhosttySelection {
            start,
            end,
            rectangle: false,
        })
    }

    /// The cell at (`x`, `y`) in the coordinates `tag` names, which must be on the grid.
    /// The reference is valid until the terminal next changes.
    fn grid_ref(&self, tag: sys::GhosttyPointTag, x: u16, y: u32) -> sys::GhosttyGridRef {
        let point = sys::GhosttyPoint {
            tag,
            value: sys::GhosttyPointValue {
                coordinate: sys::GhosttyPointCoordinate { x, y },
            },
        };
        let mut cell = sys::GhosttyGridRef {
            node: ptr::null_mut(),
            x: 0,
            y: 0,
        };
        // SAFETY: `raw` is a live handle and `cell` a place for the reference.
        let result =
            unsafe { sys::ghostty_terminal_grid_ref(self.raw.as_ptr(), point, &raw mut cell) };
        check(result, "finding a cell").expect("finding a cell doesn't allocate");
        cell
    }

    /// Appends to `out` the bytes that pasting `text` sends to the pane's program.
    ///
    /// If the program turned on bracketed paste, the text is marked as a paste, so a
    /// shell inserts it rather than running each line. If not, line breaks are sent as
    /// the Enter key sends them. Either way, control characters that could end the paste
    /// early or drive the terminal are replaced with spaces.
    ///
    /// # Panics
    ///
    /// Only if libghostty breaks its documented contract.
    pub fn encode_paste(&self, text: &str, out: &mut Vec<u8>) {
        let bracketed = self.mode(BRACKETED_PASTE_MODE, "reading the paste mode");
        // libghostty edits the text in place as it encodes it.
        let mut data = text.as_bytes().to_vec();
        let encode = |data: &mut Vec<u8>, buf: &mut [u8], written: &mut usize| {
            // SAFETY: `data` and `buf` are valid for their lengths; libghostty writes at
            // most `buf.len()` bytes to `buf` and its size into `written`.
            unsafe {
                sys::ghostty_paste_encode(
                    data.as_mut_ptr().cast(),
                    data.len(),
                    bracketed,
                    buf.as_mut_ptr(),
                    buf.len(),
                    written,
                )
            }
        };
        let mut needed = 0;
        let result = encode(&mut data, &mut [], &mut needed);
        if result == sys::GhosttyResult::GHOSTTY_SUCCESS {
            return;
        }
        assert_eq!(
            result,
            sys::GhosttyResult::GHOSTTY_OUT_OF_SPACE,
            "libghostty rejected sizing a paste"
        );
        let start = out.len();
        out.resize(start + needed, 0);
        let mut written = 0;
        let result = encode(&mut data, &mut out[start..], &mut written);
        check(result, "encoding a paste").expect("encoding a paste doesn't allocate");
        out.truncate(start + written);
    }

    /// Reads `data` from the terminal into `out`.
    ///
    /// # Safety
    ///
    /// `T` must be the output type libghostty documents for `data`.
    unsafe fn get<T>(&self, data: sys::GhosttyTerminalData, out: &mut T, action: &'static str) {
        // SAFETY: `raw` is a live handle, and the caller guarantees `out` is the type
        // libghostty writes for `data`.
        let result = unsafe {
            sys::ghostty_terminal_get(self.raw.as_ptr(), data, ptr::from_mut(out).cast())
        };
        check(result, action).expect("reading terminal data doesn't allocate");
    }

    /// Applies the settings every shoji terminal uses.
    fn configure(&mut self, scrollback: ScrollbackLimit) -> Result<(), VtError> {
        use sys::GhosttyTerminalOption as Opt;

        let max_lines = scrollback.max_lines();
        // The line limit is the one that matters. Lift libghostty's tiny default byte
        // limit (10,000 bytes), or it would win first.
        let max_bytes = usize::MAX;
        let no_images: u64 = 0;
        // Treat a grapheme cluster, such as an emoji with a skin tone, as one character
        // of the width Unicode gives it, as Ghostty does, and keep that after a reset.
        let grapheme_clusters = sys::GhosttyTerminalModeConfig {
            mode: GRAPHEME_CLUSTER_MODE,
            value: true,
        };
        // Typed first, so the compiler checks each callback's signature.
        let write_pty: sys::GhosttyTerminalWritePtyFn = Some(on_write_pty);
        let title_changed: sys::GhosttyTerminalTitleChangedFn = Some(on_title_changed);
        let reset: sys::GhosttyTerminalResetFn = Some(on_reset);

        // Each value has the input type its option documents: pointer-typed options
        // (userdata, callbacks) take the pointer itself, all others a pointer to the
        // value, which libghostty copies before returning.
        let settings: [(Opt, *const c_void); 7] = [
            (
                Opt::GHOSTTY_TERMINAL_OPT_USERDATA,
                self.effects.as_ptr().cast(),
            ),
            (
                Opt::GHOSTTY_TERMINAL_OPT_WRITE_PTY,
                write_pty.map_or(ptr::null(), |callback| callback as *const c_void),
            ),
            (
                Opt::GHOSTTY_TERMINAL_OPT_TITLE_CHANGED,
                title_changed.map_or(ptr::null(), |callback| callback as *const c_void),
            ),
            (
                Opt::GHOSTTY_TERMINAL_OPT_RESET,
                reset.map_or(ptr::null(), |callback| callback as *const c_void),
            ),
            (
                Opt::GHOSTTY_TERMINAL_OPT_SCROLLBACK_MAX_LINES,
                (&raw const max_lines).cast(),
            ),
            (
                Opt::GHOSTTY_TERMINAL_OPT_SCROLLBACK_MAX_BYTES,
                (&raw const max_bytes).cast(),
            ),
            (
                Opt::GHOSTTY_TERMINAL_OPT_MODE_DEFAULT,
                (&raw const grapheme_clusters).cast(),
            ),
        ];
        for (option, value) in settings {
            // SAFETY: `value` matches `option` (see above). The locals it points to
            // outlive the call; `effects` and the callbacks live until `Drop`, after the
            // terminal is freed.
            unsafe { self.set(option, value) }?;
        }
        // SAFETY: the Kitty storage limit takes a `uint64_t*`, and `no_images` is one.
        unsafe {
            self.set_if_supported(
                Opt::GHOSTTY_TERMINAL_OPT_KITTY_IMAGE_STORAGE_LIMIT,
                (&raw const no_images).cast(),
            )
        }
    }

    /// Sets one terminal option.
    ///
    /// # Safety
    ///
    /// `value` must be valid for the input type that `option` documents in terminal.h,
    /// and must stay valid as long as libghostty may use it (for userdata and callbacks,
    /// until the terminal is freed).
    unsafe fn set(
        &mut self,
        option: sys::GhosttyTerminalOption,
        value: *const c_void,
    ) -> Result<(), VtError> {
        // SAFETY: `raw` is a live handle; the caller guarantees `value`.
        let result = unsafe { sys::ghostty_terminal_set(self.raw.as_ptr(), option, value) };
        check(result, "configuring a terminal")
    }

    /// Like [`Terminal::set`], but succeeds if this libghostty build lacks the feature.
    ///
    /// # Safety
    ///
    /// The same as [`Terminal::set`].
    unsafe fn set_if_supported(
        &mut self,
        option: sys::GhosttyTerminalOption,
        value: *const c_void,
    ) -> Result<(), VtError> {
        // SAFETY: `raw` is a live handle; the caller guarantees `value`.
        let result = unsafe { sys::ghostty_terminal_set(self.raw.as_ptr(), option, value) };
        if result == sys::GhosttyResult::GHOSTTY_UNSUPPORTED {
            return Ok(());
        }
        check(result, "configuring a terminal")
    }

    fn effects_mut(&mut self) -> &mut Effects {
        // SAFETY: `effects` is a live allocation owned by `self`. libghostty only reaches
        // it from callbacks, which run during calls into libghostty and finish before
        // they return, so `&mut self` makes this the only reference.
        unsafe { self.effects.as_mut() }
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        // SAFETY: `raw` came from `ghostty_terminal_new` and is freed only here.
        unsafe { sys::ghostty_terminal_free(self.raw.as_ptr()) };
        // SAFETY: `effects` came from `Box::leak` in `new`, and the terminal that could
        // call back into it is gone.
        drop(unsafe { Box::from_raw(self.effects.as_ptr()) });
    }
}

impl fmt::Debug for Terminal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Terminal")
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

/// DEC private mode 2027, grapheme clustering. modes.h builds modes with the
/// `static inline` function `ghostty_mode_new`, which bindgen can't see:
/// `ghostty_mode_new(2027, false)` is the mode number with the ANSI bit (bit 15) clear.
const GRAPHEME_CLUSTER_MODE: sys::GhosttyMode = 2027;

/// DEC private mode 2004: the program wants pastes marked as such.
const BRACKETED_PASTE_MODE: sys::GhosttyMode = 2004;

/// What libghostty's callbacks report during one call into it.
#[derive(Default)]
struct Effects {
    /// Bytes to write back to the pane's program.
    replies: Vec<u8>,
    /// Whether the title changed since [`Terminal::take_title_change`] last looked.
    title_changed: bool,
    /// A panic caught in a callback, re-raised once libghostty returns, so it never
    /// unwinds through C.
    panic: Option<Box<dyn Any + Send>>,
}

impl Effects {
    /// Runs `record` unless an earlier callback already panicked, catching any panic.
    fn record(&mut self, record: impl FnOnce(&mut Self)) {
        if self.panic.is_some() {
            return;
        }
        if let Err(payload) = panic::catch_unwind(AssertUnwindSafe(|| record(self))) {
            self.panic = Some(payload);
        }
    }

    /// Re-raises a panic a callback caught, now that no C frames are on the stack.
    fn resume_panic(&mut self) {
        if let Some(payload) = self.panic.take() {
            panic::resume_unwind(payload);
        }
    }
}

/// Recovers the `Effects` libghostty passes back as a callback's userdata.
///
/// # Safety
///
/// `userdata` must be the pointer [`Terminal::configure`] registered, and the call must
/// come from libghostty during a call that a `&mut Terminal` method made.
unsafe fn effects_from<'a>(userdata: *mut c_void) -> &'a mut Effects {
    // SAFETY: the caller guarantees `userdata` is the live `Effects` of a terminal that is
    // inside a `&mut self` call, during which no other reference to it exists.
    unsafe { &mut *userdata.cast::<Effects>() }
}

unsafe extern "C" fn on_write_pty(
    _terminal: sys::GhosttyTerminal,
    userdata: *mut c_void,
    data: *const u8,
    len: usize,
) {
    if data.is_null() || len == 0 {
        return;
    }
    // SAFETY: libghostty passes the userdata `configure` registered, during `feed` or
    // `resize`, which hold `&mut Terminal`.
    let effects = unsafe { effects_from(userdata) };
    // SAFETY: libghostty passes `len` readable bytes at `data`, valid for this call.
    let reply = unsafe { slice::from_raw_parts(data, len) };
    effects.record(|effects| effects.replies.extend_from_slice(reply));
}

unsafe extern "C" fn on_title_changed(_terminal: sys::GhosttyTerminal, userdata: *mut c_void) {
    // SAFETY: as in `on_write_pty`.
    let effects = unsafe { effects_from(userdata) };
    effects.record(|effects| effects.title_changed = true);
}

/// A full reset (RIS) clears the title without calling `on_title_changed`.
unsafe extern "C" fn on_reset(_terminal: sys::GhosttyTerminal, userdata: *mut c_void) {
    // SAFETY: as in `on_write_pty`.
    let effects = unsafe { effects_from(userdata) };
    effects.record(|effects| effects.title_changed = true);
}
