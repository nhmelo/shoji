//! Drives a terminal with arbitrary program output, interleaved with everything else a
//! pane does to its terminal, and checks that nothing panics or breaks the screen's shape.
//!
//! The input is a script: two bytes pick the initial size, then each step starts with
//! a byte choosing what to do and continues with that step's arguments.

#![no_main]

use libfuzzer_sys::fuzz_target;
use shoji_vt::{GridSize, Key, KeyAction, KeyEvent, Modifiers, ScrollbackLimit, Terminal};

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
        match step % 8 {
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
