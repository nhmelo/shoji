//! Drives a terminal with arbitrary program output, interleaved with everything else a
//! pane does to its terminal, and checks that nothing panics or breaks the screen's shape.
//!
//! The input is a script: two bytes pick the initial size, then each step starts with
//! a byte choosing what to do and continues with that step's arguments.

#![no_main]

use libfuzzer_sys::fuzz_target;
use shoji_vt::{GridSize, Key, KeyAction, KeyEvent, Modifiers, ScrollbackLimit, Terminal};
use std::ops::Range;

/// Keys whose encoding depends on terminal modes, plus a plain letter.
const KEYS: [&str; 8] = [
    "KeyA",
    "Enter",
    "Escape",
    "Backspace",
    "Tab",
    "ArrowUp",
    "F5",
    "Home",
];

fuzz_target!(|script: &[u8]| {
    let mut script = Script(script);
    let Some(mut terminal) = script
        .size()
        .and_then(|size| Terminal::new(size, ScrollbackLimit::lines(200)).ok())
    else {
        return;
    };
    let mut keys = Vec::new();
    while let Some(step) = script.byte() {
        match step % 9 {
            0..=3 => {
                let len = script.byte().map_or(0, usize::from);
                terminal.feed(script.take(len));
            }
            4 => {
                if let Some(size) = script.size() {
                    // Running out of memory isn't a bug, so it isn't a finding.
                    let _ = terminal.resize(size);
                }
            }
            5 => check_screen(&mut terminal),
            6 => {
                // 255 stands for the whole scrollback; anything else is a row count.
                let rows = script.byte().map_or(usize::MAX, |rows| match rows {
                    255 => usize::MAX,
                    rows => usize::from(rows),
                });
                let _ = terminal.capture_text(rows);
                let _ = terminal.take_replies();
                let _ = terminal.take_title_change();
                let mut pasted = Vec::new();
                terminal.encode_paste(&String::from_utf8_lossy(script.take(4)), &mut pasted);
            }
            7 => {
                let (Some(start), Some(len)) = (script.byte(), script.byte()) else {
                    break;
                };
                check_read_rows(&mut terminal, start, len);
            }
            _ => {
                let (Some(key), Some(modifiers)) = (script.byte(), script.byte()) else {
                    break;
                };
                let event = KeyEvent {
                    key: KEYS[usize::from(key) % KEYS.len()]
                        .parse::<Key>()
                        .expect("KEYS holds valid codes"),
                    action: if key & 0x80 == 0 {
                        KeyAction::Press
                    } else {
                        KeyAction::Release
                    },
                    modifiers: modifiers_from(modifiers),
                    consumed_modifiers: Modifiers::NONE,
                    text: String::from_utf8_lossy(script.take(2)).into_owned(),
                    unshifted: None,
                    composing: false,
                };
                keys.clear();
                let _ = terminal.encode_key(&event, &mut keys);
            }
        }
    }
    check_screen(&mut terminal);
});

/// Reads the screen and checks it matches the terminal's size.
fn check_screen(terminal: &mut Terminal) {
    let size = terminal.size();
    let Ok(screen) = terminal.update_screen() else {
        return;
    };
    assert_eq!(screen.rows().len(), usize::from(size.rows()));
    for row in screen.rows() {
        assert_eq!(row.cells().len(), usize::from(size.cols()));
    }
    if let Some(position) = screen.cursor().position {
        assert!(position.row < size.rows() && position.col < size.cols());
    }
    assert!(
        screen
            .changed_rows()
            .windows(2)
            .all(|pair| pair[0] < pair[1])
    );
}

/// Reads a range of rows, as a client's `FetchRows` asks, and checks the rows that come
/// back are within the history and the range, and as wide as the terminal. `start` is an
/// offset from just before the oldest row, and `len` a length; their high bits make the
/// range extend past the screen or come out inverted.
fn check_read_rows(terminal: &mut Terminal, start: u8, len: u8) {
    let history = terminal.history();
    assert_ne!(history.generation, 0);
    assert!(history.oldest_row <= history.top_row);
    let first = (history.oldest_row + u64::from(start & 0x7f)).saturating_sub(2);
    let rows: Range<u64> = match (start & 0x80 != 0, len & 0x80 != 0) {
        (false, false) => first..first + u64::from(len),
        (true, _) => first..u64::MAX,
        (false, true) => first..first.saturating_sub(u64::from(len & 0x7f)),
    };
    let screen_end = history.top_row + u64::from(terminal.size().rows());
    let Ok(read) = terminal.read_rows(rows.clone()) else {
        return;
    };
    if read.rows.is_empty() {
        return;
    }
    assert!(read.first_row >= rows.start.max(history.oldest_row));
    let end = read.first_row + u64::try_from(read.rows.len()).expect("a row count fits in a u64");
    assert!(end <= rows.end.min(screen_end));
    for row in &read.rows {
        assert_eq!(row.cells().len(), usize::from(terminal.size().cols()));
    }
    assert_eq!(
        terminal.history(),
        history,
        "reading doesn't change the history"
    );
}

fn modifiers_from(bits: u8) -> Modifiers {
    [
        Modifiers::SHIFT,
        Modifiers::CONTROL,
        Modifiers::OPTION,
        Modifiers::COMMAND,
    ]
    .into_iter()
    .enumerate()
    .filter(|&(bit, _)| bits & (1 << bit) != 0)
    .fold(Modifiers::NONE, |all, (_, modifier)| all.with(modifier))
}

/// The unread rest of the fuzzer's input.
struct Script<'a>(&'a [u8]);

impl<'a> Script<'a> {
    fn byte(&mut self) -> Option<u8> {
        let (&first, rest) = self.0.split_first()?;
        self.0 = rest;
        Some(first)
    }

    /// Up to `len` bytes, fewer if the script ends first.
    fn take(&mut self, len: usize) -> &'a [u8] {
        let (taken, rest) = self.0.split_at(len.min(self.0.len()));
        self.0 = rest;
        taken
    }

    /// A grid size from two bytes, kept small so each run stays fast.
    fn size(&mut self) -> Option<GridSize> {
        let rows = 1 + u16::from(self.byte()? % 64);
        let cols = 1 + u16::from(self.byte()? % 160);
        GridSize::new(rows, cols).ok()
    }
}
