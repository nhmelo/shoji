//! Row numbers and reading rows from a terminal's history.

use std::fmt::Write as _;

use shoji_vt::{Color, GridSize, History, Rgb, ScrollbackLimit, Terminal};

fn terminal(rows: u16, cols: u16, scrollback: usize) -> Terminal {
    let size = GridSize::new(rows, cols).expect("tests use nonzero sizes");
    Terminal::new(size, ScrollbackLimit::lines(scrollback))
        .expect("a small terminal fits in memory")
}

/// Feeds `line N` for each N in `lines`, one line per feed, as a pane's reads would.
fn feed_lines(terminal: &mut Terminal, lines: std::ops::Range<u64>) {
    for n in lines {
        terminal.feed(format!("line {n}\r\n").as_bytes());
    }
}

/// The text of the rows numbered `rows`, and the number of the first.
fn texts(terminal: &mut Terminal, rows: std::ops::Range<u64>) -> (u64, Vec<String>) {
    let read = terminal.read_rows(rows).expect("reading fits in memory");
    let texts = read
        .rows
        .iter()
        .map(|row| row.text().trim_end().to_owned())
        .collect();
    (read.first_row, texts)
}

#[test]
fn a_new_terminal_has_no_scrollback() {
    let history = terminal(3, 20, 100).history();
    assert_eq!(history.oldest_row, 0);
    assert_eq!(history.top_row, 0);
    assert_ne!(history.generation, 0, "0 never names a generation");
}

#[test]
fn rows_keep_their_numbers_as_output_scrolls_them_into_the_scrollback() {
    let mut terminal = terminal(3, 20, 100);
    feed_lines(&mut terminal, 0..10);
    let history = terminal.history();
    // Ten lines and the empty line the cursor is on; the screen shows the last three.
    assert_eq!((history.oldest_row, history.top_row), (0, 8));
    assert_eq!(
        texts(&mut terminal, 2..4),
        (2, vec!["line 2".into(), "line 3".into()])
    );

    feed_lines(&mut terminal, 10..20);
    assert_eq!(terminal.history().top_row, 18);
    assert_eq!(texts(&mut terminal, 2..3).1, ["line 2"]);
    assert_eq!(terminal.history().generation, history.generation);
}

#[test]
fn rows_the_scrollback_drops_take_their_numbers_with_them() {
    // libghostty drops a page of rows at a time; a limit of several pages keeps the
    // newest scrollback row out of the page it drops.
    let mut terminal = terminal(24, 80, 10_000);
    let generation = terminal.history().generation;
    feed_lines(&mut terminal, 0..40_000);

    let history = terminal.history();
    assert_eq!(history.generation, generation);
    assert!(history.oldest_row > 0, "{history:?}");
    assert_eq!(history.top_row, 40_000 - 23);
    for row in [
        history.oldest_row,
        history.oldest_row + 1,
        u64::midpoint(history.oldest_row, history.top_row),
        history.top_row - 1,
    ] {
        assert_eq!(
            texts(&mut terminal, row..row + 1).1,
            [format!("line {row}")]
        );
    }
}

#[test]
fn reading_leaves_out_rows_the_terminal_does_not_have() {
    let mut terminal = terminal(3, 20, 100);
    feed_lines(&mut terminal, 0..5);
    // Rows 0 to 4 are lines, 5 is where the cursor is, and nothing is below the screen.
    let (first_row, texts) = texts(&mut terminal, 4..100);
    assert_eq!(first_row, 4);
    assert_eq!(texts, ["line 4", ""]);
    assert_eq!(terminal.read_rows(6..10).expect("fits").rows, []);
    assert_eq!(terminal.read_rows(2..2).expect("fits").rows, []);
}

#[test]
fn reading_spans_the_scrollback_and_the_screen() {
    let mut terminal = terminal(3, 20, 100);
    feed_lines(&mut terminal, 0..12);
    let (first_row, texts) = texts(&mut terminal, 0..13);
    assert_eq!(first_row, 0);
    let expected: Vec<String> = (0..12)
        .map(|n| format!("line {n}"))
        .chain([String::new()])
        .collect();
    assert_eq!(texts, expected);
}

#[test]
fn rows_read_from_the_scrollback_keep_their_style() {
    let mut terminal = terminal(2, 20, 100);
    terminal.feed(b"\x1b[38;2;1;2;3mred\x1b[m\r\n\r\n\r\n");
    let read = terminal.read_rows(0..1).expect("fits");
    let cell = read.rows[0].cells().next().expect("a cell");
    assert_eq!(cell.text, "r");
    assert_eq!(cell.style.foreground, Color::Rgb(Rgb { r: 1, g: 2, b: 3 }));
}

#[test]
fn reading_the_scrollback_does_not_change_what_the_screen_reports() {
    let mut terminal = terminal(3, 20, 100);
    feed_lines(&mut terminal, 0..10);
    terminal.update_screen().expect("fits");
    terminal.feed(b"abc");
    terminal.read_rows(0..10).expect("fits");
    let screen = terminal.update_screen().expect("fits");
    assert_eq!(screen.changed_rows(), [2]);
    assert_eq!(screen.rows()[2].text().trim_end(), "abc");
    assert_eq!(terminal.update_screen().expect("fits").changed_rows(), []);
}

#[test]
fn the_alternate_screen_hides_the_scrollback_until_the_program_leaves_it() {
    let mut terminal = terminal(3, 20, 100);
    feed_lines(&mut terminal, 0..10);
    let main = terminal.history();

    terminal.feed(b"\x1b[?1049h\x1b[Hfull screen");
    let alternate = terminal.history();
    assert_eq!(alternate.generation, main.generation);
    assert_eq!(
        (alternate.oldest_row, alternate.top_row),
        (main.top_row, main.top_row)
    );
    assert_eq!(
        texts(&mut terminal, 0..main.top_row + 1),
        (main.top_row, vec!["full screen".into()])
    );

    terminal.feed(b"\x1b[?1049l");
    assert_eq!(terminal.history(), main);
    assert_eq!(texts(&mut terminal, 3..4).1, ["line 3"]);
}

#[test]
fn changing_only_the_height_keeps_the_numbers() {
    let mut terminal = terminal(5, 20, 100);
    feed_lines(&mut terminal, 0..20);
    let before = terminal.history();
    terminal
        .resize(GridSize::new(3, 20).expect("nonzero"))
        .expect("fits");
    let after = terminal.history();
    assert_eq!(after.generation, before.generation);
    assert_eq!(after.top_row, before.top_row + 2);
    assert_eq!(texts(&mut terminal, 17..18).1, ["line 17"]);
}

#[test]
fn rewrapping_starts_a_new_generation() {
    let mut terminal = terminal(3, 20, 100);
    feed_lines(&mut terminal, 0..10);
    let before = terminal.history();
    terminal
        .resize(GridSize::new(3, 4).expect("nonzero"))
        .expect("fits");
    let after = terminal.history();
    assert_ne!(after.generation, before.generation);
    assert_eq!(after.oldest_row, 0);
    // Each "line N" now takes two rows of four columns.
    assert_eq!(texts(&mut terminal, 0..2).1, ["line", " 0"]);
}

#[test]
fn rewrapping_on_the_alternate_screen_renumbers_the_scrollback_when_the_program_leaves() {
    let mut terminal = terminal(3, 20, 100);
    feed_lines(&mut terminal, 0..10);
    let before = terminal.history();
    terminal.feed(b"\x1b[?1049h");
    terminal
        .resize(GridSize::new(3, 4).expect("nonzero"))
        .expect("fits");
    terminal.feed(b"\x1b[?1049l");
    let after = terminal.history();
    assert_ne!(after.generation, before.generation);
    assert_eq!(texts(&mut terminal, 0..2).1, ["line", " 0"]);
}

#[test]
fn clearing_the_scrollback_starts_a_new_generation() {
    let mut terminal = terminal(3, 20, 100);
    feed_lines(&mut terminal, 0..10);
    let before = terminal.history();
    terminal.feed(b"\x1b[3J");
    let after = terminal.history();
    assert_ne!(after.generation, before.generation);
    assert_eq!((after.oldest_row, after.top_row), (0, 0));
}

#[test]
fn a_reset_starts_a_new_generation() {
    let mut terminal = terminal(3, 20, 100);
    feed_lines(&mut terminal, 0..10);
    let before = terminal.history();
    terminal.feed(b"\x1bc");
    assert_ne!(terminal.history().generation, before.generation);
    assert_eq!(terminal.history().top_row, 0);
}

#[test]
fn more_output_at_once_than_the_scrollback_holds_starts_a_new_generation() {
    let mut terminal = terminal(3, 20, 100);
    let before = terminal.history();
    let mut flood = String::new();
    for n in 0..20_000 {
        writeln!(flood, "line {n}\r").expect("writing to a string can't fail");
    }
    terminal.feed(flood.as_bytes());
    let after = terminal.history();
    assert_ne!(after.generation, before.generation);
    assert_eq!(after.oldest_row, 0);
    let History { top_row, .. } = after;
    assert_eq!(texts(&mut terminal, top_row - 1..top_row).1, ["line 19997"]);
}

#[test]
fn reading_the_scrollback_leaves_no_trace_on_later_resizes() {
    let size = |rows, cols| GridSize::new(rows, cols).expect("nonzero");
    let run = |read: bool| {
        let mut terminal =
            Terminal::new(size(1, 1), ScrollbackLimit::lines(100)).expect("fits in memory");
        terminal.feed(b"\n\n\n  ");
        if read {
            terminal.read_rows(0..u64::MAX).expect("fits in memory");
        }
        // Left and right margins, which the cursor is outside of, so indexing moves it
        // down without scrolling.
        terminal.feed(b"\x1b[?69h");
        terminal.resize(size(6, 3)).expect("fits in memory");
        terminal.feed(b"\x1b[2;4s\x1bD\x1b[J");
        // Shrinking drops the blank rows below the cursor rather than scrolling.
        terminal.resize(size(2, 1)).expect("fits in memory");
        let cursor = terminal
            .update_screen()
            .expect("fits in memory")
            .cursor()
            .position;
        (cursor, terminal.history().top_row)
    };
    assert_eq!(run(true), run(false));
}
