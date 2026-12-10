//! What `Terminal::update_screen` reports after the program writes escape sequences.

use std::fmt::Write as _;

use shoji_vt::{CellWidth, Color, CursorShape, GridSize, Screen, ScrollbackLimit, Style, Terminal};

fn terminal(rows: u16, cols: u16) -> Terminal {
    let size = GridSize::new(rows, cols).expect("tests use nonzero sizes");
    Terminal::new(size, ScrollbackLimit::lines(100)).expect("a small terminal fits in memory")
}

/// Feeds `bytes` to a fresh terminal and returns its screen, drawn as text.
fn screen_after(rows: u16, cols: u16, bytes: &[u8]) -> String {
    let mut terminal = terminal(rows, cols);
    terminal.feed(bytes);
    draw(
        terminal
            .update_screen()
            .expect("reading a small screen fits in memory"),
    )
}

/// Draws a screen for a snapshot: each row's cells between bars (`·` for an empty cell,
/// nothing for the second column of a wide character), then every styled cell, then the
/// cursor.
fn draw(screen: &Screen) -> String {
    let mut out = String::new();
    for row in screen.rows() {
        out.push('│');
        for cell in row.cells() {
            match (cell.width, cell.text) {
                (CellWidth::SpacerTail, _) => {}
                (CellWidth::SpacerHead, _) => out.push('↩'),
                (_, "") => out.push('·'),
                (_, text) => out.push_str(text),
            }
        }
        out.push_str("│\n");
    }
    for (y, row) in screen.rows().iter().enumerate() {
        for (x, cell) in row.cells().enumerate() {
            if cell.style != Style::default() || cell.width == CellWidth::Wide {
                writeln!(
                    out,
                    "{y},{x} {:?} {:?} {}",
                    cell.text,
                    cell.width,
                    describe(cell.style)
                )
                .expect("writing to a String can't fail");
            }
        }
    }
    writeln!(out, "cursor {:?}", screen.cursor()).expect("writing to a String can't fail");
    out
}

fn describe(style: Style) -> String {
    let color = |color: Color| match color {
        Color::Default => "default".to_owned(),
        Color::Rgb(rgb) => rgb.to_string(),
    };
    format!(
        "fg={} bg={} ul={} {:?} {:?}",
        color(style.foreground),
        color(style.background),
        color(style.underline_color),
        style.attributes,
        style.underline,
    )
}

#[test]
fn plain_text_and_cursor() {
    insta::assert_snapshot!(screen_after(3, 8, b"hello\r\nworld"));
}

#[test]
fn colors_and_attributes() {
    insta::assert_snapshot!(screen_after(
        2,
        12,
        b"\x1b[1;31mred\x1b[0m \x1b[3;38;2;1;2;3;48;5;21mrgb\x1b[0m\r\n\
          \x1b[4:3;58;5;196mcurly\x1b[0m \x1b[7;9mx\x1b[0m"
    ));
}

#[test]
fn wide_characters_and_grapheme_clusters() {
    insta::assert_snapshot!(screen_after(2, 6, "日本\r\ne\u{301}👍🏽".as_bytes()));
}

#[test]
fn wide_character_that_does_not_fit_wraps_with_a_spacer() {
    insta::assert_snapshot!(screen_after(2, 3, "ab日".as_bytes()));
}

#[test]
fn erased_cells_keep_their_background() {
    insta::assert_snapshot!(screen_after(2, 4, b"ab\x1b[44m\x1b[K\x1b[0m"));
}

#[test]
fn cursor_shape_and_visibility_follow_the_program() {
    let mut terminal = terminal(2, 4);
    terminal.feed(b"\x1b[6 q\x1b[?25l");
    let cursor = terminal.update_screen().unwrap().cursor();
    assert_eq!(cursor.shape, CursorShape::Bar);
    assert!(!cursor.visible);

    terminal.feed(b"\x1b[2 q\x1b[?25h");
    let cursor = terminal.update_screen().unwrap().cursor();
    assert_eq!(cursor.shape, CursorShape::Block);
    assert!(cursor.visible);
}

#[test]
fn first_update_reports_every_row_then_only_rows_that_changed() {
    let mut terminal = terminal(4, 10);
    assert_eq!(
        terminal.update_screen().unwrap().changed_rows(),
        [0, 1, 2, 3]
    );

    // The cursor leaves row 0, which libghostty marks dirty, but its contents don't change.
    terminal.feed(b"\x1b[3;1Hthird");
    assert_eq!(terminal.update_screen().unwrap().changed_rows(), [2]);

    assert_eq!(terminal.update_screen().unwrap().changed_rows(), [0_u16; 0]);
    assert_eq!(terminal.screen().rows()[2].text(), "third");
}

#[test]
fn resize_reports_every_row_at_the_new_size() {
    let mut terminal = terminal(4, 10);
    terminal.update_screen().unwrap();
    terminal.resize(GridSize::new(6, 5).unwrap()).unwrap();

    let screen = terminal.update_screen().unwrap();
    assert_eq!(screen.changed_rows(), [0, 1, 2, 3, 4, 5]);
    assert_eq!(screen.rows().len(), 6);
    assert!(screen.rows().iter().all(|row| row.cells().len() == 5));
}

#[test]
fn rows_scrolled_off_the_top_leave_the_screen() {
    let mut terminal = terminal(2, 10);
    terminal.feed(b"one\r\ntwo\r\nthree");
    let screen = terminal.update_screen().unwrap();
    let texts: Vec<&str> = screen.rows().iter().map(shoji_vt::Row::text).collect();
    assert_eq!(texts, ["two", "three"]);
}

#[test]
fn combining_mark_joining_an_earlier_cell_reports_its_row() {
    // With grapheme clustering off, a combining mark after `ESC e` (which libghostty
    // ignores) joins the space already in the only cell. Found by the
    // `updating_as_you_go_matches_reading_once` property.
    let mut terminal = terminal(1, 1);
    terminal.feed(b"\x1b[?2027l \x1b");
    terminal.update_screen().unwrap();

    terminal.feed("e\u{301}".as_bytes());
    let screen = terminal.update_screen().unwrap();
    assert_eq!(screen.changed_rows(), [0]);
    assert_eq!(screen.rows()[0].text(), " \u{301}");
}

#[test]
fn combining_mark_joining_while_clustering_is_briefly_off_reports_its_row() {
    // Clustering is on before and after this feed, but off when the mark arrives.
    let mut terminal = terminal(1, 5);
    terminal.feed(b"a");
    terminal.update_screen().unwrap();

    terminal.feed("\x1b[?2027l\u{301}\x1b[?2027h".as_bytes());
    let screen = terminal.update_screen().unwrap();
    assert_eq!(screen.changed_rows(), [0]);
    assert_eq!(screen.rows()[0].text(), "a\u{301}");
}

#[test]
fn combining_mark_joining_while_clustering_is_off_under_any_spelling_reports_its_row() {
    // The parser skips DEL inside a sequence's parameters, so this turns clustering off
    // and on again without the feed ever spelling "2027".
    let mut terminal = terminal(1, 5);
    terminal.feed(b"a");
    terminal.update_screen().unwrap();

    terminal.feed("\x1b[?202\x7f7l\u{301}\x1b[?202\x7f7h".as_bytes());
    let screen = terminal.update_screen().unwrap();
    assert_eq!(screen.changed_rows(), [0]);
    assert_eq!(screen.rows()[0].text(), "a\u{301}");
}

#[test]
fn writing_over_a_wrapped_wide_character_reports_the_row_it_wrapped_from() {
    // `本` doesn't fit in row 0's last column, so it wraps and leaves a spacer head there.
    let mut terminal = terminal(2, 5);
    terminal.feed("abc日本日本".as_bytes());
    let screen = terminal.update_screen().unwrap();
    assert_eq!(
        screen.rows()[0].cells().last().unwrap().width,
        CellWidth::SpacerHead
    );

    // Overwriting the wide character's first column clears the spacer head too.
    terminal.feed(b"\r ");
    let screen = terminal.update_screen().unwrap();
    assert_eq!(screen.changed_rows(), [0, 1]);
    assert_eq!(
        screen.rows()[0].cells().last().unwrap().width,
        CellWidth::Narrow
    );
}

#[test]
fn writing_over_the_tail_of_a_wrapped_wide_character_reports_the_row_it_wrapped_from() {
    let mut terminal = terminal(2, 5);
    terminal.feed("abc日本日本".as_bytes());
    terminal.update_screen().unwrap();

    // Overwriting the second column of the wide character clears it and its spacer head.
    terminal.feed(b"\x1b[2;2H ");
    let screen = terminal.update_screen().unwrap();
    assert_eq!(screen.changed_rows(), [0, 1]);
    assert_eq!(
        screen.rows()[0].cells().last().unwrap().width,
        CellWidth::Narrow
    );
}
