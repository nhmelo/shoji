//! Proves the static library links, matches the headers the bindings were generated from,
//! and works through its basic lifecycle. Everything else is tested in `shoji-vt`.

#![allow(unsafe_code, reason = "these tests call the raw C API directly")]

use std::ffi::{CStr, c_void};
use std::ptr;

use shoji_vt_sys as sys;

#[test]
fn linked_library_is_the_version_the_bindings_were_generated_from() {
    // SAFETY: `ghostty_version` takes no arguments and has no preconditions (build_info.h).
    let version = unsafe { sys::ghostty_version() };
    // SAFETY: the returned pointer is never null and points to a NUL-terminated string
    // owned by the library, valid for as long as the library is loaded (build_info.h).
    let linked = unsafe { CStr::from_ptr(version) };

    assert_eq!(linked.to_bytes_with_nul(), sys::GHOSTTY_VT_VERSION);
}

#[test]
fn terminal_tracks_its_cursor_through_written_output() {
    let mut terminal: sys::GhosttyTerminal = ptr::null_mut();
    // SAFETY: a null allocator selects libghostty's default allocator, and `terminal` is a
    // valid place for the new handle (terminal.h).
    let created = unsafe { sys::ghostty_terminal_new(ptr::null(), &raw mut terminal, 80, 24) };
    assert_eq!(created, sys::GhosttyResult::GHOSTTY_SUCCESS);
    assert!(!terminal.is_null());

    let output = b"hello\r\nworld";
    // SAFETY: `terminal` is a live handle, and `output` is valid for `output.len()` bytes
    // for the duration of the call; libghostty doesn't keep the pointer.
    unsafe { sys::ghostty_terminal_vt_write(terminal, output.as_ptr(), output.len()) };

    let column = cursor_coordinate(
        terminal,
        sys::GhosttyTerminalData::GHOSTTY_TERMINAL_DATA_CURSOR_X,
    );
    let row = cursor_coordinate(
        terminal,
        sys::GhosttyTerminalData::GHOSTTY_TERMINAL_DATA_CURSOR_Y,
    );

    // SAFETY: `terminal` is live and is not used after this call.
    unsafe { sys::ghostty_terminal_free(terminal) };
    assert_eq!((column, row), (5, 1));
}

/// Reads a cursor coordinate, whose output type is `uint16_t` (terminal.h).
fn cursor_coordinate(terminal: sys::GhosttyTerminal, data: sys::GhosttyTerminalData) -> u16 {
    let mut value: u16 = u16::MAX;
    // SAFETY: `terminal` is live, and `value` is a valid `uint16_t`, the output type the
    // header documents for the cursor coordinates.
    let result =
        unsafe { sys::ghostty_terminal_get(terminal, data, (&raw mut value).cast::<c_void>()) };
    assert_eq!(result, sys::GhosttyResult::GHOSTTY_SUCCESS);
    value
}
