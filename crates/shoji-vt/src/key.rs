//! Keyboard input, and encoding it the way the pane's program asked for.

#![allow(
    unsafe_code,
    reason = "drives libghostty's key encoder; each call has a safety argument"
)]

use std::fmt;
use std::ptr;
use std::str::FromStr;

use shoji_vt_sys as sys;

use crate::VtError;
use crate::ffi::{Owned, check};

/// A physical key, independent of the keyboard layout.
///
/// Keys are named by their W3C UI Events `code` (<https://www.w3.org/TR/uievents-code>),
/// such as `KeyA`, `Digit1`, `ArrowUp` or `Enter`, plus libghostty's names for the
/// keypad's navigation keys (`NumpadUp`, `NumpadHome` and so on).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Key {
    /// The key's entry in `KEYS`.
    index: u8,
}

impl Key {
    /// The key's W3C `code`, such as `KeyA`.
    #[must_use]
    pub fn code(self) -> &'static str {
        KEYS[usize::from(self.index)].0
    }

    fn to_ghostty(self) -> sys::GhosttyKey {
        KEYS[usize::from(self.index)].1
    }
}

impl FromStr for Key {
    type Err = UnknownKey;

    /// Parses a W3C key `code`, such as `KeyA`. Case matters, as in the standard.
    fn from_str(code: &str) -> Result<Self, Self::Err> {
        let index = KEYS
            .iter()
            .position(|(name, _)| *name == code)
            .ok_or_else(|| UnknownKey(code.to_owned()))?;
        let index = u8::try_from(index).expect("KEYS has fewer than 256 entries");
        Ok(Self { index })
    }
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

/// A key code that names no key shoji knows.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown key code '{0}'")]
pub struct UnknownKey(pub String);

/// What happened to a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum KeyAction {
    /// The key went down.
    #[default]
    Press,
    /// The key is held and auto-repeated.
    Repeat,
    /// The key came up. Most programs never hear about releases.
    Release,
}

/// The modifier keys held, and lock keys on, during a key event.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Modifiers(u8);

impl Modifiers {
    /// No modifiers.
    pub const NONE: Self = Self(0);
    /// Shift.
    pub const SHIFT: Self = Self(1 << 0);
    /// Control.
    pub const CONTROL: Self = Self(1 << 1);
    /// Option (Alt).
    pub const OPTION: Self = Self(1 << 2);
    /// Command (Super).
    pub const COMMAND: Self = Self(1 << 3);
    /// Caps Lock is on.
    pub const CAPS_LOCK: Self = Self(1 << 4);
    /// Num Lock is on.
    pub const NUM_LOCK: Self = Self(1 << 5);

    const ALL: [(Self, u32, &'static str); 6] = [
        (Self::SHIFT, sys::GHOSTTY_MODS_SHIFT, "shift"),
        (Self::CONTROL, sys::GHOSTTY_MODS_CTRL, "control"),
        (Self::OPTION, sys::GHOSTTY_MODS_ALT, "option"),
        (Self::COMMAND, sys::GHOSTTY_MODS_SUPER, "command"),
        (Self::CAPS_LOCK, sys::GHOSTTY_MODS_CAPS_LOCK, "caps_lock"),
        (Self::NUM_LOCK, sys::GHOSTTY_MODS_NUM_LOCK, "num_lock"),
    ];

    /// Whether every modifier in `other` is held.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// These modifiers plus `other`'s.
    #[must_use]
    pub const fn with(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    fn to_ghostty(self) -> sys::GhosttyMods {
        let bits = Self::ALL
            .iter()
            .filter(|(modifier, _, _)| self.contains(*modifier))
            .fold(0, |bits, (_, ghostty, _)| bits | ghostty);
        sys::GhosttyMods::try_from(bits).expect("libghostty's modifier bits fit its 16-bit type")
    }
}

impl fmt::Debug for Modifiers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names = Self::ALL
            .iter()
            .filter(|(modifier, _, _)| self.contains(*modifier));
        f.debug_set()
            .entries(names.map(|(_, _, name)| name))
            .finish()
    }
}

/// One key event from the keyboard, as the app saw it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyEvent {
    /// The physical key.
    pub key: Key,
    /// Whether it went down, repeated or came up.
    pub action: KeyAction,
    /// The modifiers held.
    pub modifiers: Modifiers,
    /// The modifiers the keyboard layout used up to produce `text`, such as Shift for
    /// `A` or Option for `å`.
    pub consumed_modifiers: Modifiers,
    /// The text the keyboard layout produced, before Control or Command changed it: `a`
    /// for Control-A. Empty for keys that produce no text, such as arrows. Control
    /// characters are ignored, since the key and modifiers already describe them.
    pub text: String,
    /// The character the key produces with no modifiers, such as `a` for Shift-A.
    pub unshifted: Option<char>,
    /// Whether an input method is composing, in which case the key goes to the input
    /// method rather than the program, and encodes to nothing.
    pub composing: bool,
}

/// libghostty's key encoder, and a key event to fill in for it.
pub(crate) struct KeyEncoder {
    encoder: Owned<sys::GhosttyKeyEncoderImpl>,
    event: Owned<sys::GhosttyKeyEventImpl>,
}

impl KeyEncoder {
    pub(crate) fn new() -> Result<Self, VtError> {
        // SAFETY: each pair is a libghostty constructor and its matching free function.
        let encoder = unsafe {
            Owned::create(
                sys::ghostty_key_encoder_new,
                sys::ghostty_key_encoder_free,
                "encoding a key",
            )
        }?;
        // SAFETY: as above.
        let event = unsafe {
            Owned::create(
                sys::ghostty_key_event_new,
                sys::ghostty_key_event_free,
                "encoding a key",
            )
        }?;
        Ok(Self { encoder, event })
    }

    /// Appends to `out` the bytes `event` sends to the program, given the keyboard modes
    /// `terminal` is in. Appends nothing for keys the program shouldn't hear about.
    ///
    /// # Safety
    ///
    /// `terminal` must be a live terminal handle that nothing else uses during the call.
    pub(crate) unsafe fn encode(
        &mut self,
        terminal: sys::GhosttyTerminal,
        event: &KeyEvent,
        out: &mut Vec<u8>,
    ) -> Result<(), VtError> {
        // SAFETY: both handles are live; the caller guarantees `terminal`.
        let result =
            unsafe { sys::ghostty_key_encoder_set_from_terminal(self.encoder.as_ptr(), terminal) };
        check(result, "encoding a key")?;
        self.describe(event);

        let mut stack = [0_u8; 64];
        let mut written = 0;
        // SAFETY: both handles are live; `stack` has `stack.len()` writable bytes.
        let result = unsafe {
            sys::ghostty_key_encoder_encode(
                self.encoder.as_ptr(),
                self.event.as_ptr(),
                stack.as_mut_ptr(),
                stack.len(),
                &raw mut written,
            )
        };
        let outcome = if result == sys::GhosttyResult::GHOSTTY_OUT_OF_SPACE {
            let start = out.len();
            out.resize(start + written, 0);
            // SAFETY: as above, with the `written` bytes just reserved at the end of `out`.
            let result = unsafe {
                sys::ghostty_key_encoder_encode(
                    self.encoder.as_ptr(),
                    self.event.as_ptr(),
                    out[start..].as_mut_ptr(),
                    written,
                    &raw mut written,
                )
            };
            out.truncate(start + written);
            check(result, "encoding a key")
        } else {
            check(result, "encoding a key").map(|()| out.extend_from_slice(&stack[..written]))
        };
        self.forget_text();
        outcome
    }

    /// Fills in the key event from `event`.
    fn describe(&mut self, event: &KeyEvent) {
        let action = match event.action {
            KeyAction::Press => sys::GhosttyKeyAction::GHOSTTY_KEY_ACTION_PRESS,
            KeyAction::Repeat => sys::GhosttyKeyAction::GHOSTTY_KEY_ACTION_REPEAT,
            KeyAction::Release => sys::GhosttyKeyAction::GHOSTTY_KEY_ACTION_RELEASE,
        };
        // libghostty derives control sequences from the key and modifiers, and wants no
        // control characters in the text.
        let text = if event.text.chars().any(char::is_control) {
            ""
        } else {
            event.text.as_str()
        };
        let event_ptr = self.event.as_ptr();
        // SAFETY: the event handle is live and each value has its setter's type.
        expect_success(unsafe { sys::ghostty_key_event_set_action(event_ptr, action) });
        // SAFETY: as above.
        expect_success(unsafe {
            sys::ghostty_key_event_set_key(event_ptr, event.key.to_ghostty())
        });
        // SAFETY: as above.
        expect_success(unsafe {
            sys::ghostty_key_event_set_mods(event_ptr, event.modifiers.to_ghostty())
        });
        // SAFETY: as above.
        expect_success(unsafe {
            sys::ghostty_key_event_set_consumed_mods(
                event_ptr,
                event.consumed_modifiers.to_ghostty(),
            )
        });
        // SAFETY: as above.
        expect_success(unsafe { sys::ghostty_key_event_set_composing(event_ptr, event.composing) });
        let unshifted = event.unshifted.map_or(0, u32::from);
        // SAFETY: as above.
        expect_success(unsafe {
            sys::ghostty_key_event_set_unshifted_codepoint(event_ptr, unshifted)
        });
        let utf8 = sys::GhosttyString {
            ptr: text.as_ptr(),
            len: text.len(),
        };
        // SAFETY: the event borrows `text` without copying it; `encode` calls
        // `forget_text` before `event` can go away.
        expect_success(unsafe { sys::ghostty_key_event_set_utf8(event_ptr, utf8) });
    }

    /// Stops the key event pointing at the caller's text.
    fn forget_text(&mut self) {
        let empty = sys::GhosttyString {
            ptr: ptr::null(),
            len: 0,
        };
        // SAFETY: the event handle is live; a zero-length string is never read.
        expect_success(unsafe { sys::ghostty_key_event_set_utf8(self.event.as_ptr(), empty) });
    }
}

/// Checks the result of a setter that can't fail for a live event and a known value.
fn expect_success(result: sys::GhosttyResult) {
    check(result, "encoding a key").expect("setting a key event field doesn't allocate");
}

/// Every key libghostty knows, by W3C `code`.
const KEYS: [(&str, sys::GhosttyKey); 175] = {
    type Ghostty = sys::GhosttyKey;
    [
        ("Backquote", Ghostty::GHOSTTY_KEY_BACKQUOTE),
        ("Backslash", Ghostty::GHOSTTY_KEY_BACKSLASH),
        ("BracketLeft", Ghostty::GHOSTTY_KEY_BRACKET_LEFT),
        ("BracketRight", Ghostty::GHOSTTY_KEY_BRACKET_RIGHT),
        ("Comma", Ghostty::GHOSTTY_KEY_COMMA),
        ("Digit0", Ghostty::GHOSTTY_KEY_DIGIT_0),
        ("Digit1", Ghostty::GHOSTTY_KEY_DIGIT_1),
        ("Digit2", Ghostty::GHOSTTY_KEY_DIGIT_2),
        ("Digit3", Ghostty::GHOSTTY_KEY_DIGIT_3),
        ("Digit4", Ghostty::GHOSTTY_KEY_DIGIT_4),
        ("Digit5", Ghostty::GHOSTTY_KEY_DIGIT_5),
        ("Digit6", Ghostty::GHOSTTY_KEY_DIGIT_6),
        ("Digit7", Ghostty::GHOSTTY_KEY_DIGIT_7),
        ("Digit8", Ghostty::GHOSTTY_KEY_DIGIT_8),
        ("Digit9", Ghostty::GHOSTTY_KEY_DIGIT_9),
        ("Equal", Ghostty::GHOSTTY_KEY_EQUAL),
        ("IntlBackslash", Ghostty::GHOSTTY_KEY_INTL_BACKSLASH),
        ("IntlRo", Ghostty::GHOSTTY_KEY_INTL_RO),
        ("IntlYen", Ghostty::GHOSTTY_KEY_INTL_YEN),
        ("KeyA", Ghostty::GHOSTTY_KEY_A),
        ("KeyB", Ghostty::GHOSTTY_KEY_B),
        ("KeyC", Ghostty::GHOSTTY_KEY_C),
        ("KeyD", Ghostty::GHOSTTY_KEY_D),
        ("KeyE", Ghostty::GHOSTTY_KEY_E),
        ("KeyF", Ghostty::GHOSTTY_KEY_F),
        ("KeyG", Ghostty::GHOSTTY_KEY_G),
        ("KeyH", Ghostty::GHOSTTY_KEY_H),
        ("KeyI", Ghostty::GHOSTTY_KEY_I),
        ("KeyJ", Ghostty::GHOSTTY_KEY_J),
        ("KeyK", Ghostty::GHOSTTY_KEY_K),
        ("KeyL", Ghostty::GHOSTTY_KEY_L),
        ("KeyM", Ghostty::GHOSTTY_KEY_M),
        ("KeyN", Ghostty::GHOSTTY_KEY_N),
        ("KeyO", Ghostty::GHOSTTY_KEY_O),
        ("KeyP", Ghostty::GHOSTTY_KEY_P),
        ("KeyQ", Ghostty::GHOSTTY_KEY_Q),
        ("KeyR", Ghostty::GHOSTTY_KEY_R),
        ("KeyS", Ghostty::GHOSTTY_KEY_S),
        ("KeyT", Ghostty::GHOSTTY_KEY_T),
        ("KeyU", Ghostty::GHOSTTY_KEY_U),
        ("KeyV", Ghostty::GHOSTTY_KEY_V),
        ("KeyW", Ghostty::GHOSTTY_KEY_W),
        ("KeyX", Ghostty::GHOSTTY_KEY_X),
        ("KeyY", Ghostty::GHOSTTY_KEY_Y),
        ("KeyZ", Ghostty::GHOSTTY_KEY_Z),
        ("Minus", Ghostty::GHOSTTY_KEY_MINUS),
        ("Period", Ghostty::GHOSTTY_KEY_PERIOD),
        ("Quote", Ghostty::GHOSTTY_KEY_QUOTE),
        ("Semicolon", Ghostty::GHOSTTY_KEY_SEMICOLON),
        ("Slash", Ghostty::GHOSTTY_KEY_SLASH),
        ("AltLeft", Ghostty::GHOSTTY_KEY_ALT_LEFT),
        ("AltRight", Ghostty::GHOSTTY_KEY_ALT_RIGHT),
        ("Backspace", Ghostty::GHOSTTY_KEY_BACKSPACE),
        ("CapsLock", Ghostty::GHOSTTY_KEY_CAPS_LOCK),
        ("ContextMenu", Ghostty::GHOSTTY_KEY_CONTEXT_MENU),
        ("ControlLeft", Ghostty::GHOSTTY_KEY_CONTROL_LEFT),
        ("ControlRight", Ghostty::GHOSTTY_KEY_CONTROL_RIGHT),
        ("Enter", Ghostty::GHOSTTY_KEY_ENTER),
        ("MetaLeft", Ghostty::GHOSTTY_KEY_META_LEFT),
        ("MetaRight", Ghostty::GHOSTTY_KEY_META_RIGHT),
        ("ShiftLeft", Ghostty::GHOSTTY_KEY_SHIFT_LEFT),
        ("ShiftRight", Ghostty::GHOSTTY_KEY_SHIFT_RIGHT),
        ("Space", Ghostty::GHOSTTY_KEY_SPACE),
        ("Tab", Ghostty::GHOSTTY_KEY_TAB),
        ("Convert", Ghostty::GHOSTTY_KEY_CONVERT),
        ("KanaMode", Ghostty::GHOSTTY_KEY_KANA_MODE),
        ("NonConvert", Ghostty::GHOSTTY_KEY_NON_CONVERT),
        ("Delete", Ghostty::GHOSTTY_KEY_DELETE),
        ("End", Ghostty::GHOSTTY_KEY_END),
        ("Help", Ghostty::GHOSTTY_KEY_HELP),
        ("Home", Ghostty::GHOSTTY_KEY_HOME),
        ("Insert", Ghostty::GHOSTTY_KEY_INSERT),
        ("PageDown", Ghostty::GHOSTTY_KEY_PAGE_DOWN),
        ("PageUp", Ghostty::GHOSTTY_KEY_PAGE_UP),
        ("ArrowDown", Ghostty::GHOSTTY_KEY_ARROW_DOWN),
        ("ArrowLeft", Ghostty::GHOSTTY_KEY_ARROW_LEFT),
        ("ArrowRight", Ghostty::GHOSTTY_KEY_ARROW_RIGHT),
        ("ArrowUp", Ghostty::GHOSTTY_KEY_ARROW_UP),
        ("NumLock", Ghostty::GHOSTTY_KEY_NUM_LOCK),
        ("Numpad0", Ghostty::GHOSTTY_KEY_NUMPAD_0),
        ("Numpad1", Ghostty::GHOSTTY_KEY_NUMPAD_1),
        ("Numpad2", Ghostty::GHOSTTY_KEY_NUMPAD_2),
        ("Numpad3", Ghostty::GHOSTTY_KEY_NUMPAD_3),
        ("Numpad4", Ghostty::GHOSTTY_KEY_NUMPAD_4),
        ("Numpad5", Ghostty::GHOSTTY_KEY_NUMPAD_5),
        ("Numpad6", Ghostty::GHOSTTY_KEY_NUMPAD_6),
        ("Numpad7", Ghostty::GHOSTTY_KEY_NUMPAD_7),
        ("Numpad8", Ghostty::GHOSTTY_KEY_NUMPAD_8),
        ("Numpad9", Ghostty::GHOSTTY_KEY_NUMPAD_9),
        ("NumpadAdd", Ghostty::GHOSTTY_KEY_NUMPAD_ADD),
        ("NumpadBackspace", Ghostty::GHOSTTY_KEY_NUMPAD_BACKSPACE),
        ("NumpadClear", Ghostty::GHOSTTY_KEY_NUMPAD_CLEAR),
        ("NumpadClearEntry", Ghostty::GHOSTTY_KEY_NUMPAD_CLEAR_ENTRY),
        ("NumpadComma", Ghostty::GHOSTTY_KEY_NUMPAD_COMMA),
        ("NumpadDecimal", Ghostty::GHOSTTY_KEY_NUMPAD_DECIMAL),
        ("NumpadDivide", Ghostty::GHOSTTY_KEY_NUMPAD_DIVIDE),
        ("NumpadEnter", Ghostty::GHOSTTY_KEY_NUMPAD_ENTER),
        ("NumpadEqual", Ghostty::GHOSTTY_KEY_NUMPAD_EQUAL),
        ("NumpadMemoryAdd", Ghostty::GHOSTTY_KEY_NUMPAD_MEMORY_ADD),
        (
            "NumpadMemoryClear",
            Ghostty::GHOSTTY_KEY_NUMPAD_MEMORY_CLEAR,
        ),
        (
            "NumpadMemoryRecall",
            Ghostty::GHOSTTY_KEY_NUMPAD_MEMORY_RECALL,
        ),
        (
            "NumpadMemoryStore",
            Ghostty::GHOSTTY_KEY_NUMPAD_MEMORY_STORE,
        ),
        (
            "NumpadMemorySubtract",
            Ghostty::GHOSTTY_KEY_NUMPAD_MEMORY_SUBTRACT,
        ),
        ("NumpadMultiply", Ghostty::GHOSTTY_KEY_NUMPAD_MULTIPLY),
        ("NumpadParenLeft", Ghostty::GHOSTTY_KEY_NUMPAD_PAREN_LEFT),
        ("NumpadParenRight", Ghostty::GHOSTTY_KEY_NUMPAD_PAREN_RIGHT),
        ("NumpadSubtract", Ghostty::GHOSTTY_KEY_NUMPAD_SUBTRACT),
        ("NumpadSeparator", Ghostty::GHOSTTY_KEY_NUMPAD_SEPARATOR),
        ("NumpadUp", Ghostty::GHOSTTY_KEY_NUMPAD_UP),
        ("NumpadDown", Ghostty::GHOSTTY_KEY_NUMPAD_DOWN),
        ("NumpadRight", Ghostty::GHOSTTY_KEY_NUMPAD_RIGHT),
        ("NumpadLeft", Ghostty::GHOSTTY_KEY_NUMPAD_LEFT),
        ("NumpadBegin", Ghostty::GHOSTTY_KEY_NUMPAD_BEGIN),
        ("NumpadHome", Ghostty::GHOSTTY_KEY_NUMPAD_HOME),
        ("NumpadEnd", Ghostty::GHOSTTY_KEY_NUMPAD_END),
        ("NumpadInsert", Ghostty::GHOSTTY_KEY_NUMPAD_INSERT),
        ("NumpadDelete", Ghostty::GHOSTTY_KEY_NUMPAD_DELETE),
        ("NumpadPageUp", Ghostty::GHOSTTY_KEY_NUMPAD_PAGE_UP),
        ("NumpadPageDown", Ghostty::GHOSTTY_KEY_NUMPAD_PAGE_DOWN),
        ("Escape", Ghostty::GHOSTTY_KEY_ESCAPE),
        ("F1", Ghostty::GHOSTTY_KEY_F1),
        ("F2", Ghostty::GHOSTTY_KEY_F2),
        ("F3", Ghostty::GHOSTTY_KEY_F3),
        ("F4", Ghostty::GHOSTTY_KEY_F4),
        ("F5", Ghostty::GHOSTTY_KEY_F5),
        ("F6", Ghostty::GHOSTTY_KEY_F6),
        ("F7", Ghostty::GHOSTTY_KEY_F7),
        ("F8", Ghostty::GHOSTTY_KEY_F8),
        ("F9", Ghostty::GHOSTTY_KEY_F9),
        ("F10", Ghostty::GHOSTTY_KEY_F10),
        ("F11", Ghostty::GHOSTTY_KEY_F11),
        ("F12", Ghostty::GHOSTTY_KEY_F12),
        ("F13", Ghostty::GHOSTTY_KEY_F13),
        ("F14", Ghostty::GHOSTTY_KEY_F14),
        ("F15", Ghostty::GHOSTTY_KEY_F15),
        ("F16", Ghostty::GHOSTTY_KEY_F16),
        ("F17", Ghostty::GHOSTTY_KEY_F17),
        ("F18", Ghostty::GHOSTTY_KEY_F18),
        ("F19", Ghostty::GHOSTTY_KEY_F19),
        ("F20", Ghostty::GHOSTTY_KEY_F20),
        ("F21", Ghostty::GHOSTTY_KEY_F21),
        ("F22", Ghostty::GHOSTTY_KEY_F22),
        ("F23", Ghostty::GHOSTTY_KEY_F23),
        ("F24", Ghostty::GHOSTTY_KEY_F24),
        ("F25", Ghostty::GHOSTTY_KEY_F25),
        ("Fn", Ghostty::GHOSTTY_KEY_FN),
        ("FnLock", Ghostty::GHOSTTY_KEY_FN_LOCK),
        ("PrintScreen", Ghostty::GHOSTTY_KEY_PRINT_SCREEN),
        ("ScrollLock", Ghostty::GHOSTTY_KEY_SCROLL_LOCK),
        ("Pause", Ghostty::GHOSTTY_KEY_PAUSE),
        ("BrowserBack", Ghostty::GHOSTTY_KEY_BROWSER_BACK),
        ("BrowserFavorites", Ghostty::GHOSTTY_KEY_BROWSER_FAVORITES),
        ("BrowserForward", Ghostty::GHOSTTY_KEY_BROWSER_FORWARD),
        ("BrowserHome", Ghostty::GHOSTTY_KEY_BROWSER_HOME),
        ("BrowserRefresh", Ghostty::GHOSTTY_KEY_BROWSER_REFRESH),
        ("BrowserSearch", Ghostty::GHOSTTY_KEY_BROWSER_SEARCH),
        ("BrowserStop", Ghostty::GHOSTTY_KEY_BROWSER_STOP),
        ("Eject", Ghostty::GHOSTTY_KEY_EJECT),
        ("LaunchApp1", Ghostty::GHOSTTY_KEY_LAUNCH_APP_1),
        ("LaunchApp2", Ghostty::GHOSTTY_KEY_LAUNCH_APP_2),
        ("LaunchMail", Ghostty::GHOSTTY_KEY_LAUNCH_MAIL),
        ("MediaPlayPause", Ghostty::GHOSTTY_KEY_MEDIA_PLAY_PAUSE),
        ("MediaSelect", Ghostty::GHOSTTY_KEY_MEDIA_SELECT),
        ("MediaStop", Ghostty::GHOSTTY_KEY_MEDIA_STOP),
        ("MediaTrackNext", Ghostty::GHOSTTY_KEY_MEDIA_TRACK_NEXT),
        (
            "MediaTrackPrevious",
            Ghostty::GHOSTTY_KEY_MEDIA_TRACK_PREVIOUS,
        ),
        ("Power", Ghostty::GHOSTTY_KEY_POWER),
        ("Sleep", Ghostty::GHOSTTY_KEY_SLEEP),
        ("AudioVolumeDown", Ghostty::GHOSTTY_KEY_AUDIO_VOLUME_DOWN),
        ("AudioVolumeMute", Ghostty::GHOSTTY_KEY_AUDIO_VOLUME_MUTE),
        ("AudioVolumeUp", Ghostty::GHOSTTY_KEY_AUDIO_VOLUME_UP),
        ("WakeUp", Ghostty::GHOSTTY_KEY_WAKE_UP),
        ("Copy", Ghostty::GHOSTTY_KEY_COPY),
        ("Cut", Ghostty::GHOSTTY_KEY_CUT),
        ("Paste", Ghostty::GHOSTTY_KEY_PASTE),
    ]
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_code_parses_back_to_its_key() {
        for (code, ghostty) in KEYS {
            let key: Key = code.parse().unwrap();
            assert_eq!((key.code(), key.to_ghostty()), (code, ghostty));
        }
    }

    #[test]
    fn key_codes_are_unique() {
        let mut codes: Vec<&str> = KEYS.iter().map(|(code, _)| *code).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), KEYS.len());
    }

    #[test]
    fn unknown_key_code_is_an_error() {
        assert_eq!("keya".parse::<Key>(), Err(UnknownKey("keya".to_owned())));
    }
}
