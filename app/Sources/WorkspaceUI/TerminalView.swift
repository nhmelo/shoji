import AppKit
import TerminalRendering
import WorkspaceModel
import os

/// The view that shows the pane on show and takes its keyboard input.
///
/// It draws nothing itself: its layer is the renderer's, sized and scaled as the view
/// is. Keys go to the store as key events, after the input method has seen them, so
/// dead keys and composition (Japanese, Chinese, Korean input) work; text being
/// composed is shown at the cursor until it's committed.
final class TerminalView: NSView {
    private let renderer: SurfaceRenderer
    private let store: WorkspaceStore

    /// The text the input method is composing, or `nil` when it isn't.
    private var markedText: String?
    /// Shows ``markedText`` over the cell at the cursor.
    private let markedTextLabel = NSTextField(labelWithString: "")
    /// The text the input method committed while handling the current key, or `nil`
    /// outside ``keyDown(with:)``.
    private var committedText: String?

    init(renderer: SurfaceRenderer, store: WorkspaceStore) {
        self.renderer = renderer
        self.store = store
        super.init(frame: .zero)
        wantsLayer = true
        renderer.drawInStep(with: self)
        markedTextLabel.isHidden = true
        markedTextLabel.drawsBackground = true
        addSubview(markedTextLabel)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("TerminalView isn't loaded from archives")
    }

    override func makeBackingLayer() -> CALayer {
        renderer.layer
    }

    override var isFlipped: Bool { true }

    override var acceptsFirstResponder: Bool { true }

    // MARK: - Size

    override func layout() {
        super.layout()
        fitRenderer()
    }

    override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        fitRenderer()
    }

    /// Sizes the renderer to the view at once, and tells the store the grid that fits,
    /// which it sends to the daemon once resizing settles.
    private func fitRenderer() {
        renderer.resize(to: bounds.size, scale: Double(window?.backingScaleFactor ?? 2))
        store.fit(renderer.gridSize(fitting: bounds.size))
    }

    // MARK: - Keys

    override func keyDown(with event: NSEvent) {
        let wasComposing = markedText != nil
        committedText = ""
        interpretKeyEvents([event])
        let text = committedText ?? ""
        committedText = nil
        if markedText != nil {
            return  // The key belongs to the composition.
        }
        if wasComposing {
            // The key ended a composition: what it committed is the input, not the key.
            if !text.isEmpty { send(.text(text)) }
            return
        }
        let action: KeyAction = event.isARepeat ? .repeat : .press
        if let key = KeyEvent(event, action: action, text: text) {
            send(.key(key))
        } else if !text.isEmpty {
            send(.text(text))
        }
    }

    override func keyUp(with event: NSEvent) {
        guard markedText == nil, let key = KeyEvent(event, action: .release, text: "") else {
            return
        }
        send(.key(key))
    }

    /// Swallows the commands the input method maps keys to (`insertNewline:`,
    /// `moveLeft:`): the key event already says which key it was, and the daemon decides
    /// what the program gets.
    override func doCommand(by selector: Selector) {}

    // MARK: - Scrolling

    /// Whether the rest of a flick's momentum is ignored, because input brought the view
    /// back to the bottom while it was still coming.
    private var ignoresMomentum = false

    /// The wheel rows still to scroll, eased over the next refreshes.
    private var wheelGlide = WheelGlide()

    /// Steps ``wheelGlide`` at each refresh of the view's display while it glides; `nil`
    /// outside a window.
    private var glideLink: CADisplayLink?

    override func scrollWheel(with event: NSEvent) {
        if event.phase == .began || event.phase == .mayBegin {
            ignoresMomentum = false
        }
        if ignoresMomentum, !event.momentumPhase.isEmpty { return }
        // A trackpad or Magic Mouse gesture, and its momentum, follow the fingers as they
        // come. A wheel's notches (in lines, or points from some mouse drivers) carry no
        // gesture phase, and glide.
        let rows =
            event.hasPreciseScrollingDeltas
            ? event.scrollingDeltaY / renderer.rowHeight : event.scrollingDeltaY
        inputSignposter.emitEvent(
            "Scroll",
            "\(rows, format: .fixed(precision: 2)) rows, phase \(event.phase.rawValue), momentum \(event.momentumPhase.rawValue)"
        )
        if event.phase.isEmpty, event.momentumPhase.isEmpty {
            wheelGlide.add(rows)
            glideLink?.isPaused = false
        } else {
            wheelGlide.stop()
            store.scroll(by: rows)
        }
    }

    @objc private func stepGlide(_ link: CADisplayLink) {
        let rows = wheelGlide.rows(
            forFrameAt: link.targetTimestamp, refresh: link.targetTimestamp - link.timestamp)
        if rows != 0 {
            store.scroll(by: rows)
        }
        link.isPaused = !wheelGlide.isGliding
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        // The link holds the view, so it's made only while the view is in a window.
        glideLink?.invalidate()
        glideLink = nil
        guard window != nil else { return }
        let link = displayLink(target: self, selector: #selector(stepGlide(_:)))
        link.isPaused = !wheelGlide.isGliding
        link.add(to: .main, forMode: .common)
        glideLink = link
    }

    /// Sends `input` to the pane on show, which brings the view back to the bottom.
    private func send(_ input: PaneInput) {
        ignoresMomentum = true
        wheelGlide.stop()
        store.send(input)
    }

    // MARK: - Paste

    @objc func paste(_ sender: Any?) {
        guard let text = NSPasteboard.general.string(forType: .string) else { return }
        send(.paste(text))
    }

    // MARK: - Composition

    /// Shows ``markedText`` over the cursor's cell, or hides it.
    private func showMarkedText() {
        guard let markedText, !markedText.isEmpty, let cursor = cursorFrame else {
            markedTextLabel.isHidden = true
            return
        }
        markedTextLabel.attributedStringValue = NSAttributedString(
            string: markedText,
            attributes: [
                .underlineStyle: NSUnderlineStyle.single.rawValue,
                .font: NSFont.monospacedSystemFont(ofSize: NSFont.systemFontSize, weight: .regular),
            ])
        markedTextLabel.sizeToFit()
        markedTextLabel.frame.origin = cursor.origin
        markedTextLabel.isHidden = false
    }

    /// Where the cursor's cell is drawn in the view, or `nil` when there's no cursor.
    private var cursorFrame: CGRect? {
        guard let screen = store.screen, let cursor = screen.snapshot.cursor else { return nil }
        return renderer.frame(ofRow: cursor.row, column: cursor.column)
            .offsetBy(dx: 0, dy: -screen.offset * renderer.rowHeight)
    }

    /// The cursor's cell in screen coordinates, where input method windows go.
    private func cursorRectOnScreen() -> NSRect {
        let cell = cursorFrame ?? renderer.frame(ofRow: 0, column: 0)
        let inWindow = convert(cell, to: nil)
        return window?.convertToScreen(inWindow) ?? inWindow
    }
}

extension TerminalView: NSTextInputClient {
    func insertText(_ string: Any, replacementRange: NSRange) {
        let text = Self.plainString(string)
        markedText = nil
        showMarkedText()
        if committedText != nil {
            committedText? += text
        } else {
            // Not from a key: the emoji picker, dictation.
            send(.text(text))
        }
    }

    func setMarkedText(_ string: Any, selectedRange: NSRange, replacementRange: NSRange) {
        let text = Self.plainString(string)
        markedText = text.isEmpty ? nil : text
        showMarkedText()
    }

    func unmarkText() {
        markedText = nil
        showMarkedText()
    }

    func selectedRange() -> NSRange {
        NSRange(location: NSNotFound, length: 0)
    }

    func markedRange() -> NSRange {
        guard let markedText else { return NSRange(location: NSNotFound, length: 0) }
        return NSRange(location: 0, length: markedText.utf16.count)
    }

    func hasMarkedText() -> Bool {
        markedText != nil
    }

    func attributedSubstring(forProposedRange range: NSRange, actualRange: NSRangePointer?)
        -> NSAttributedString?
    {
        nil
    }

    func validAttributesForMarkedText() -> [NSAttributedString.Key] {
        []
    }

    func firstRect(forCharacterRange range: NSRange, actualRange: NSRangePointer?) -> NSRect {
        cursorRectOnScreen()
    }

    func characterIndex(for point: NSPoint) -> Int {
        NSNotFound
    }

    /// The text of an input method's string, which is a `String` or an
    /// `NSAttributedString`.
    private static func plainString(_ string: Any) -> String {
        (string as? NSAttributedString)?.string ?? (string as? String) ?? ""
    }
}

extension KeyEvent {
    /// The key event for `event`, or `nil` for a key programs can't be sent.
    ///
    /// - Parameters:
    ///   - event: A key down or key up event.
    ///   - action: Whether the key went down, repeated or came up.
    ///   - text: What the input method committed for the key, which is what the key
    ///     typed.
    init?(_ event: NSEvent, action: KeyAction, text: String) {
        guard let code = KeyCodes.code(for: event.keyCode) else { return nil }
        let flags = event.modifierFlags
        var modifiers: KeyModifiers = []
        if flags.contains(.shift) { modifiers.insert(.shift) }
        if flags.contains(.control) { modifiers.insert(.control) }
        if flags.contains(.option) { modifiers.insert(.option) }
        if flags.contains(.command) { modifiers.insert(.command) }
        if flags.contains(.capsLock) { modifiers.insert(.capsLock) }
        let text = Self.printable(text)
        var consumed: KeyModifiers = []
        if !text.isEmpty {
            if flags.contains(.shift) { consumed.insert(.shift) }
            if flags.contains(.option),
                event.characters(byApplyingModifiers: flags.subtracting(.option)) != text
            {
                consumed.insert(.option)
            }
        }
        self.init(
            code: code, action: action, modifiers: modifiers, consumedModifiers: consumed,
            text: text, unshifted: Self.printable(event.characters(byApplyingModifiers: []) ?? ""))
    }

    /// `text`, or nothing if it's a control character or one of AppKit's private-use
    /// characters for function keys: those are keys, not text.
    private static func printable(_ text: String) -> String {
        let isKey = text.unicodeScalars.contains { scalar in
            scalar.value < 0x20 || scalar.value == 0x7F || (0xF700...0xF8FF).contains(scalar.value)
        }
        return isKey ? "" : text
    }
}
