//! Properties that hold for any input a pane's program could write.

use proptest::prelude::*;
use shoji_vt::{GridSize, Screen, ScrollbackLimit, Terminal};

/// One thing that can happen to a terminal.
#[derive(Debug, Clone)]
enum Step {
    Feed(Vec<u8>),
    Resize(GridSize),
    /// Read the screen, as the daemon does before sending a frame.
    Update,
}

/// Escape sequences and text that move the cursor, scroll, erase, switch screens and
/// change modes, so random runs reach far more states than random bytes alone.
const FRAGMENTS: &[&str] = &[
    "abc",
    "0123456789",
    "日本",
    "👍🏽",
    "e\u{301}",
    // A combining mark alone joins whatever cell came before it.
    "\u{301}",
    "\r\n",
    "\n",
    "\r",
    "\t",
    "\x08",
    "\x1b[2J",
    "\x1b[H",
    "\x1b[5;3H",
    "\x1b[K",
    "\x1b[1K",
    "\x1b[J",
    "\x1b[1;31m",
    "\x1b[m",
    "\x1b[38;5;200m",
    "\x1b[48;2;1;2;3m",
    "\x1b[4:3m",
    "\x1b[?1049h",
    "\x1b[?1049l",
    "\x1b[L",
    "\x1b[M",
    "\x1b[3S",
    "\x1b[2T",
    "\x1b[2;5r",
    "\x1b[r",
    "\x1bM",
    "\x1bD",
    "\x1b[?7l",
    "\x1b[?7h",
    "\x1b[@",
    "\x1b[P",
    "\x1b[X",
    "\x1b#8",
    "\x1bc",
    "\x1b[?25l",
    "\x1b[?25h",
    "\x1b[4 q",
    "\x1b[6n",
    "\x1b]0;title\x07",
    // Left and right margins, which move parts of rows.
    "\x1b[?69h",
    "\x1b[2;4s",
    "\x1b[?69l",
    "\x1b[?2027l",
    "\x1b[?2027h",
];

fn bytes() -> impl Strategy<Value = Vec<u8>> {
    prop_oneof![
        prop::collection::vec(any::<u8>(), 0..64),
        prop::collection::vec(prop::sample::select(FRAGMENTS), 0..16)
            .prop_map(|fragments| fragments.concat().into_bytes()),
    ]
}

fn size() -> impl Strategy<Value = GridSize> {
    (1_u16..40, 1_u16..100)
        .prop_map(|(rows, cols)| GridSize::new(rows, cols).expect("the ranges exclude zero"))
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        6 => bytes().prop_map(Step::Feed),
        1 => size().prop_map(Step::Resize),
        3 => Just(Step::Update),
    ]
}

fn new_terminal(size: GridSize) -> Terminal {
    Terminal::new(size, ScrollbackLimit::lines(100)).expect("a small terminal fits in memory")
}

/// Checks what every updated screen promises about its shape.
fn assert_fits(screen: &Screen, size: GridSize) {
    assert_eq!(screen.rows().len(), usize::from(size.rows()));
    for row in screen.rows() {
        assert_eq!(row.cells().len(), usize::from(size.cols()));
    }
    if let Some(position) = screen.cursor().position {
        assert!(
            position.row < size.rows(),
            "cursor {position:?} below {size}"
        );
        assert!(
            position.col < size.cols(),
            "cursor {position:?} right of {size}"
        );
    }
    let changed = screen.changed_rows();
    assert!(changed.windows(2).all(|pair| pair[0] < pair[1]));
    assert!(changed.iter().all(|&row| row < size.rows()));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(1024))]

    /// A screen kept current by updating after any steps reads the same as one read
    /// once at the end, so no update ever misses a changed row.
    #[test]
    fn updating_as_you_go_matches_reading_once(
        initial in size(),
        steps in prop::collection::vec(step(), 0..40),
    ) {
        let mut incremental = new_terminal(initial);
        let mut once = new_terminal(initial);
        let mut replies = Vec::new();
        for step in &steps {
            match step {
                Step::Feed(bytes) => {
                    incremental.feed(bytes);
                    once.feed(bytes);
                }
                Step::Resize(size) => {
                    incremental.resize(*size).expect("a small terminal fits in memory");
                    once.resize(*size).expect("a small terminal fits in memory");
                }
                Step::Update => {
                    let size = incremental.size();
                    assert_fits(incremental.update_screen().expect("fits in memory"), size);
                }
            }
            replies.extend(incremental.take_replies());
        }
        let size = incremental.size();
        assert_fits(incremental.update_screen().expect("fits in memory"), size);
        let expected = once.update_screen().expect("fits in memory");
        prop_assert_eq!(incremental.screen(), expected);
        prop_assert_eq!(replies, once.take_replies());
        prop_assert_eq!(incremental.title(), once.title());
        incremental.capture_text(usize::MAX).expect("fits in memory");
    }
}
