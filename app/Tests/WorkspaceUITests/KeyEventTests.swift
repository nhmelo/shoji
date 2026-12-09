import AppKit
import Testing
import WorkspaceModel

@testable import WorkspaceUI

/// Turning AppKit key events into the daemon's key events.
struct KeyEventTests {
    /// A key-down event for the key with virtual key code `keyCode`.
    private func keyDown(
        _ keyCode: UInt16, _ flags: NSEvent.ModifierFlags = [], characters: String = ""
    ) throws -> NSEvent {
        try #require(
            NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: flags, timestamp: 0,
                windowNumber: 0, context: nil, characters: characters,
                charactersIgnoringModifiers: characters, isARepeat: false, keyCode: keyCode))
    }

    @Test func controlKeysSendTheKeyAndModifiersButNoText() throws {
        let key = try #require(
            KeyEvent(
                try keyDown(0x08, .control, characters: "\u{3}"), action: .press, text: "\u{3}"))
        #expect(key.code == "KeyC")
        #expect(key.modifiers == [.control])
        #expect(key.text.isEmpty && key.consumedModifiers.isEmpty)
    }

    @Test func shiftedTextConsumesShift() throws {
        let key = try #require(
            KeyEvent(try keyDown(0x00, .shift, characters: "A"), action: .press, text: "A"))
        #expect(key.code == "KeyA")
        #expect(key.text == "A" && key.consumedModifiers == [.shift])
    }

    @Test func functionKeysCarryNoText() throws {
        let key = try #require(
            KeyEvent(try keyDown(0x7E, characters: "\u{F700}"), action: .repeat, text: "\u{F700}"))
        #expect(key.code == "ArrowUp" && key.action == .repeat)
        #expect(key.text.isEmpty && key.unshifted.isEmpty)
    }

    @Test func keysProgramsCantBeSentAreNil() throws {
        #expect(KeyEvent(try keyDown(0x3F), action: .press, text: "") == nil, "Fn")
    }
}
