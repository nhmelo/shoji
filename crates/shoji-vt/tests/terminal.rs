//! Behavior of `Terminal` apart from the `Screen` it reads.

use shoji_vt::{GridSize, ScrollbackLimit, Terminal};

fn terminal(rows: u16, cols: u16) -> Terminal {
    let size = GridSize::new(rows, cols).expect("tests use nonzero sizes");
    Terminal::new(size, ScrollbackLimit::lines(1000)).expect("a small terminal fits in memory")
}

#[test]
fn terminal_can_move_to_another_thread() {
    fn assert_send<T: Send>() {}
    assert_send::<Terminal>();
}

#[test]
fn cursor_position_query_is_answered_in_replies() {
    let mut terminal = terminal(24, 80);
    terminal.feed(b"ab\x1b[6n");
    assert_eq!(terminal.take_replies(), b"\x1b[1;3R");
    assert!(terminal.take_replies().is_empty(), "replies are taken once");
}

#[test]
fn device_attributes_query_gets_libghosttys_default_answer() {
    let mut terminal = terminal(24, 80);
    terminal.feed(b"\x1b[c");
    let reply = terminal.take_replies();
    assert!(reply.starts_with(b"\x1b[?"), "unexpected reply {reply:?}");
    assert!(reply.ends_with(b"c"), "unexpected reply {reply:?}");
}

#[test]
fn replies_to_several_queries_keep_their_order() {
    let mut terminal = terminal(24, 80);
    terminal.feed(b"\x1b[6n\x1b[5n");
    assert_eq!(terminal.take_replies(), b"\x1b[1;1R\x1b[0n");
}

#[test]
fn title_change_is_reported_once() {
    let mut terminal = terminal(24, 80);
    assert_eq!(terminal.title(), "");
    assert_eq!(terminal.take_title_change(), None);

    terminal.feed(b"\x1b]2;build: shoji\x07");
    assert_eq!(
        terminal.take_title_change().as_deref(),
        Some("build: shoji")
    );
    assert_eq!(terminal.take_title_change(), None);
    assert_eq!(terminal.title(), "build: shoji");
}

#[test]
fn a_full_reset_reports_the_cleared_title() {
    let mut terminal = terminal(24, 80);
    terminal.feed(b"\x1b]2;vim\x07");
    terminal.take_title_change();

    terminal.feed(b"\x1bc");
    assert_eq!(terminal.take_title_change().as_deref(), Some(""));
}

#[test]
fn title_split_across_feeds_is_assembled() {
    let mut terminal = terminal(24, 80);
    terminal.feed(b"\x1b]0;hel");
    assert_eq!(terminal.take_title_change(), None);
    terminal.feed(b"lo\x1b\\");
    assert_eq!(terminal.take_title_change().as_deref(), Some("hello"));
}

#[test]
fn resize_changes_the_size_and_cursor_reports_follow_it() {
    let mut terminal = terminal(24, 80);
    let size = GridSize::new(10, 20).unwrap();
    terminal.resize(size).unwrap();
    assert_eq!(terminal.size(), size);

    terminal.feed(b"\x1b[99;99H\x1b[6n");
    assert_eq!(terminal.take_replies(), b"\x1b[10;20R");
}

#[test]
fn clipboard_writes_are_ignored() {
    let mut terminal = terminal(24, 80);
    // OSC 52 write, then a query that must still be answered normally.
    terminal.feed(b"\x1b]52;c;aGVsbG8=\x07\x1b]52;c;?\x07\x1b[6n");
    assert_eq!(terminal.take_replies(), b"\x1b[1;1R");
}

#[test]
fn captured_text_includes_scrollback_and_joins_wrapped_lines() {
    let mut terminal = terminal(3, 10);
    terminal.feed(b"one\r\ntwo\r\nthree   \r\n\x1b[1;31mfour\x1b[m\r\n0123456789abc");
    assert_eq!(
        terminal
            .capture_text(usize::MAX)
            .expect("capturing fits in memory"),
        "one\ntwo\nthree\nfour\n0123456789abc"
    );
}

#[test]
fn captured_text_can_be_limited_to_the_latest_scrollback_rows() {
    let mut terminal = terminal(3, 10);
    terminal.feed(b"one\r\ntwo\r\nthree\r\nfour\r\nfive\r\nsix");
    let capture = |rows| terminal.capture_text(rows).expect("fits");
    assert_eq!(capture(0), "four\nfive\nsix");
    assert_eq!(capture(2), "two\nthree\nfour\nfive\nsix");
    assert_eq!(capture(3), "one\ntwo\nthree\nfour\nfive\nsix");
    assert_eq!(capture(100), "one\ntwo\nthree\nfour\nfive\nsix");
}

#[test]
fn captured_screen_drops_its_trailing_blank_rows() {
    let mut terminal = terminal(5, 10);
    terminal.feed(b"one\r\ntwo\r\nthree\r\nfour\r\nfive\r\nsix\r\n");
    assert_eq!(
        terminal.capture_text(0).expect("fits"),
        "three\nfour\nfive\nsix"
    );
}

#[test]
fn captured_text_is_only_the_alternate_screen_while_it_is_in_use() {
    let mut terminal = terminal(3, 10);
    terminal.feed(b"one\r\ntwo\r\nthree\r\nfour");
    terminal.feed(b"\x1b[?1049h\x1b[Hfull-screen");
    assert_eq!(
        terminal.capture_text(usize::MAX).expect("fits"),
        "full-screen"
    );
    terminal.feed(b"\x1b[?1049l");
    assert_eq!(
        terminal.capture_text(usize::MAX).expect("fits"),
        "one\ntwo\nthree\nfour"
    );
}

#[test]
fn captured_text_of_an_empty_terminal_is_empty() {
    assert_eq!(terminal(24, 80).capture_text(usize::MAX).expect("fits"), "");
}

#[test]
fn captured_text_keeps_wide_characters_and_graphemes() {
    let mut terminal = terminal(24, 80);
    terminal.feed("日本 👍🏽 e\u{301}".as_bytes());
    assert_eq!(
        terminal.capture_text(usize::MAX).expect("fits"),
        "日本 👍🏽 e\u{301}"
    );
}

#[test]
fn scrollback_stays_within_a_page_of_its_limit() {
    // A page holds a few hundred rows at these widths; libghostty drops whole pages.
    for (rows, cols, limit) in [(24, 80, 1000), (24, 80, 10_000), (50, 200, 10_000)] {
        let size = GridSize::new(rows, cols).expect("nonzero");
        let mut terminal =
            Terminal::new(size, ScrollbackLimit::lines(limit)).expect("fits in memory");
        for line in 0..3 * limit {
            terminal.feed(format!("{line}\r\n").as_bytes());
        }
        let text = terminal.capture_text(usize::MAX).expect("fits in memory");
        // The screen holds `rows - 1` lines above the cursor's empty row.
        let kept = text.lines().count() - usize::from(rows - 1);
        assert!(
            kept.abs_diff(limit) <= 600,
            "{size} with a limit of {limit} kept {kept} lines"
        );
    }
}

#[test]
fn paste_is_bracketed_only_when_the_program_asks() {
    let mut terminal = terminal(24, 80);
    let mut out = Vec::new();
    terminal.encode_paste("ls\nrm -rf /tmp/x\x1b[201~", &mut out);
    assert_eq!(out, b"ls\rrm -rf /tmp/x [201~");

    terminal.feed(b"\x1b[?2004h");
    out.clear();
    terminal.encode_paste("ls\npwd", &mut out);
    assert_eq!(out, b"\x1b[200~ls\npwd\x1b[201~");
}

#[test]
fn empty_paste_sends_nothing_unless_bracketed() {
    let terminal = terminal(24, 80);
    let mut out = b"kept".to_vec();
    terminal.encode_paste("", &mut out);
    assert_eq!(out, b"kept");
}
