import ShojiProtocol

/// Input for a pane's program.
public enum PaneInput: Hashable, Sendable {
    /// A key pressed, repeated or released. The daemon encodes it the way the program
    /// asked for (application cursor keys, the kitty keyboard protocol).
    case key(KeyEvent)
    /// Text written to the program as it is, such as from an input method.
    case text(String)
    /// Pasted text, which the daemon marks as a paste if the program asked for that.
    case paste(String)

    var wire: WireSendInput.OneOf_Input {
        switch self {
        case .key(let key): .key(key.wire)
        case .text(let text): .text(text)
        case .paste(let text): .paste(text)
        }
    }
}

/// A keystroke: the physical key, the modifiers held, and the text it produced.
public struct KeyEvent: Hashable, Sendable {
    /// The physical key as a W3C `KeyboardEvent.code`, such as `KeyA` or `ArrowUp`,
    /// whatever the keyboard layout.
    public var code: String
    /// Whether the key went down, repeated or came up.
    public var action: KeyAction
    /// The modifiers held.
    public var modifiers: KeyModifiers
    /// The modifiers the keyboard layout used to produce ``text``, such as Shift for `A`.
    public var consumedModifiers: KeyModifiers
    /// The text the key produced with the current layout, such as `a`, `A` or `é`; empty
    /// for keys that produce none.
    public var text: String
    /// The character the key produces with no modifiers, such as `a` for Shift-A; empty
    /// if unknown.
    public var unshifted: String

    /// Creates a key event.
    public init(
        code: String, action: KeyAction, modifiers: KeyModifiers = [],
        consumedModifiers: KeyModifiers = [], text: String = "", unshifted: String = ""
    ) {
        self.code = code
        self.action = action
        self.modifiers = modifiers
        self.consumedModifiers = consumedModifiers
        self.text = text
        self.unshifted = unshifted
    }

    var wire: WireKeyEvent {
        .with {
            $0.code = code
            $0.action =
                switch action {
                case .press: .press
                case .repeat: .repeat
                case .release: .release
                }
            $0.modifiers = modifiers.wire
            $0.consumedModifiers = consumedModifiers.wire
            $0.text = text
            $0.unshifted = unshifted
        }
    }
}

/// What a key did.
public enum KeyAction: Hashable, Sendable {
    /// It went down.
    case press
    /// It's held down, and the system repeated it.
    case `repeat`
    /// It came up.
    case release
}

/// The modifier keys held during a keystroke.
public struct KeyModifiers: OptionSet, Hashable, Sendable {
    /// The bit set of modifiers.
    public let rawValue: UInt8

    /// Creates a set of modifiers from its bits.
    public init(rawValue: UInt8) {
        self.rawValue = rawValue
    }

    /// Shift.
    public static let shift = KeyModifiers(rawValue: 1 << 0)
    /// Control.
    public static let control = KeyModifiers(rawValue: 1 << 1)
    /// Option (Alt).
    public static let option = KeyModifiers(rawValue: 1 << 2)
    /// Command.
    public static let command = KeyModifiers(rawValue: 1 << 3)
    /// Caps Lock is on.
    public static let capsLock = KeyModifiers(rawValue: 1 << 4)

    var wire: WireModifiers {
        .with {
            $0.shift = contains(.shift)
            $0.control = contains(.control)
            $0.option = contains(.option)
            $0.command = contains(.command)
            $0.capsLock = contains(.capsLock)
        }
    }
}
