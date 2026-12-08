//! What `Terminal::encode_key` sends to the program for a keystroke.

use shoji_vt::{GridSize, Key, KeyAction, KeyEvent, Modifiers, ScrollbackLimit, Terminal};

fn terminal() -> Terminal {
    let size = GridSize::new(24, 80).expect("tests use nonzero sizes");
    Terminal::new(size, ScrollbackLimit::lines(100)).expect("a small terminal fits in memory")
}

/// A key press producing `text`, with no modifiers.
fn press(code: &str, text: &str) -> KeyEvent {
    KeyEvent {
        key: code.parse().expect("tests use known key codes"),
        action: KeyAction::Press,
        modifiers: Modifiers::NONE,
        consumed_modifiers: Modifiers::NONE,
        text: text.to_owned(),
        unshifted: text.chars().next().map(|c| c.to_ascii_lowercase()),
        composing: false,
    }
}

fn encode(terminal: &mut Terminal, event: &KeyEvent) -> Vec<u8> {
    let mut out = Vec::new();
    terminal
        .encode_key(event, &mut out)
        .expect("encoding a key fits in memory");
    out
}

#[test]
fn printable_key_sends_its_text() {
    let mut terminal = terminal();
    assert_eq!(encode(&mut terminal, &press("KeyA", "a")), b"a");
}

#[test]
fn shifted_key_sends_the_shifted_text() {
    let mut terminal = terminal();
    let event = KeyEvent {
        modifiers: Modifiers::SHIFT,
        consumed_modifiers: Modifiers::SHIFT,
        ..press("KeyA", "A")
    };
    assert_eq!(encode(&mut terminal, &event), b"A");
}

#[test]
fn control_letter_sends_a_control_character() {
    let mut terminal = terminal();
    let event = KeyEvent {
        modifiers: Modifiers::CONTROL,
        ..press("KeyC", "c")
    };
    assert_eq!(encode(&mut terminal, &event), b"\x03");
}

#[test]
fn enter_backspace_and_escape_send_their_control_characters() {
    let mut terminal = terminal();
    assert_eq!(encode(&mut terminal, &press("Enter", "")), b"\r");
    assert_eq!(encode(&mut terminal, &press("Backspace", "")), b"\x7f");
    assert_eq!(encode(&mut terminal, &press("Escape", "")), b"\x1b");
}

#[test]
fn arrow_keys_follow_the_programs_cursor_key_mode() {
    let mut terminal = terminal();
    let up = press("ArrowUp", "");
    assert_eq!(encode(&mut terminal, &up), b"\x1b[A");

    terminal.feed(b"\x1b[?1h");
    assert_eq!(encode(&mut terminal, &up), b"\x1bOA");

    terminal.feed(b"\x1b[?1l");
    assert_eq!(encode(&mut terminal, &up), b"\x1b[A");
}

#[test]
fn kitty_keyboard_protocol_is_used_once_the_program_asks_for_it() {
    let mut terminal = terminal();
    let escape = press("Escape", "");
    terminal.feed(b"\x1b[>1u");
    assert_eq!(encode(&mut terminal, &escape), b"\x1b[27u");

    terminal.feed(b"\x1b[<u");
    assert_eq!(encode(&mut terminal, &escape), b"\x1b");
}

#[test]
fn releases_and_composing_keys_send_nothing() {
    let mut terminal = terminal();
    let release = KeyEvent {
        action: KeyAction::Release,
        ..press("KeyA", "a")
    };
    assert_eq!(encode(&mut terminal, &release), b"");

    let composing = KeyEvent {
        composing: true,
        ..press("KeyA", "a")
    };
    assert_eq!(encode(&mut terminal, &composing), b"");
}

#[test]
fn control_characters_in_the_text_are_ignored() {
    let mut terminal = terminal();
    // A client sending the control character itself still gets Control-C's encoding.
    let event = KeyEvent {
        modifiers: Modifiers::CONTROL,
        ..press("KeyC", "\x03")
    };
    assert_eq!(encode(&mut terminal, &event), b"\x03");
}

#[test]
fn encoding_appends_to_what_is_already_there() {
    let mut terminal = terminal();
    let mut out = b"ab".to_vec();
    terminal.encode_key(&press("KeyC", "c"), &mut out).unwrap();
    assert_eq!(out, b"abc");
}

#[test]
fn key_codes_round_trip_through_their_names() {
    let key: Key = "ArrowUp".parse().unwrap();
    assert_eq!(key.code(), "ArrowUp");
    assert_eq!(key.to_string(), "ArrowUp");
    assert!("arrowup".parse::<Key>().is_err());
}
