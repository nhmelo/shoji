//! What reading a terminal's screen costs, against the daemon's 1 ms hop budget
//! (docs/architecture/performance-budgets.md).
//!
//! Run with `cargo bench -p shoji-vt`. Each benchmark times one `update_screen` on a
//! terminal whose screen is full of colored text; feeding the change isn't timed.

use divan::Bencher;
use std::fmt::Write as _;

use shoji_vt::{GridSize, ScrollbackLimit, Terminal};

fn main() {
    divan::main();
}

/// A large split pane, and a full-screen window on a 5K display.
const SIZES: [(u16, u16); 2] = [(50, 200), (100, 400)];

/// A terminal of `size` whose every row holds colored text, read once so that nothing
/// is pending.
fn full_terminal((rows, cols): (u16, u16)) -> Terminal {
    let size = GridSize::new(rows, cols).expect("benchmark sizes are nonzero");
    let mut terminal = Terminal::new(size, ScrollbackLimit::lines(1000)).expect("fits in memory");
    terminal.feed(&screenful(rows, cols, 0));
    terminal.update_screen().expect("fits in memory");
    terminal
}

/// Bytes that rewrite every row with colored words; `seed` varies the text so that
/// every row changes.
fn screenful(rows: u16, cols: u16, seed: u16) -> Vec<u8> {
    let mut bytes = b"\x1b[H".to_vec();
    for row in 0..rows {
        let mut line = String::new();
        let mut word = 0;
        while line.chars().count() + 12 < usize::from(cols) {
            let color = 31 + (row + word + seed) % 7;
            let number = (row * 7 + word + seed) % 10_000;
            write!(line, "\x1b[{color}mword{number:04} \x1b[m").expect("writing to a String");
            word += 1;
        }
        bytes.extend_from_slice(line.as_bytes());
        if row + 1 < rows {
            bytes.extend_from_slice(b"\r\n");
        }
    }
    bytes
}

/// Every row changed, as after a full-screen program redraws.
#[divan::bench(args = SIZES)]
fn every_row_changed(bencher: Bencher<'_, '_>, size: (u16, u16)) {
    bencher
        .with_inputs(|| {
            let mut terminal = full_terminal(size);
            terminal.feed(&screenful(size.0, size.1, 1));
            terminal
        })
        .bench_local_refs(|terminal| {
            terminal
                .update_screen()
                .map(|screen| screen.changed_rows().len())
        });
}

/// One row changed, as when a shell echoes a keystroke.
#[divan::bench(args = SIZES)]
fn one_row_changed(bencher: Bencher<'_, '_>, size: (u16, u16)) {
    bencher
        .with_inputs(|| {
            let mut terminal = full_terminal(size);
            terminal.feed(b"\x1b[10;10Hx");
            terminal
        })
        .bench_local_refs(|terminal| {
            terminal
                .update_screen()
                .map(|screen| screen.changed_rows().len())
        });
}

/// Nothing changed: the cost of asking.
#[divan::bench(args = SIZES)]
fn nothing_changed(bencher: Bencher<'_, '_>, size: (u16, u16)) {
    bencher
        .with_inputs(|| full_terminal(size))
        .bench_local_refs(|terminal| {
            terminal
                .update_screen()
                .map(|screen| screen.changed_rows().len())
        });
}
