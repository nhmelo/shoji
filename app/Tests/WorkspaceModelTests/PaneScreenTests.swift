import ShojiProtocol
import TerminalRendering
import Testing

@testable import WorkspaceModel

struct PaneScreenTests {
    private let colors = TerminalColors.standard

    /// The text of `row`, cell by cell.
    private func text(_ snapshot: ScreenSnapshot, row: Int) -> String {
        String((0..<snapshot.size.columns).map { snapshot[row, $0].character })
    }

    @Test func `cells show their text, one grapheme each, and empty cells are spaces`() {
        var screen = PaneScreen(colors: colors)
        let snapshot = screen.apply(fullScreen(pane: 1, size: size(2, 6), ["ab", "é🇵🇹x"]))
        #expect(snapshot.size == GridSize(rows: 2, columns: 6))
        #expect(text(snapshot, row: 0) == "ab    ")
        #expect(text(snapshot, row: 1) == "é🇵🇹x   ")
        #expect(snapshot[0, 0].foreground == colors.foreground)
        #expect(snapshot[0, 5].background == colors.background)
    }

    @Test func `a wide character marks its first cell and leaves a space in the second`() {
        var screen = PaneScreen(colors: colors)
        let snapshot = screen.apply(
            update(pane: 1, size: size(1, 4), rows: [0: row("日a", columns: 4, wide: ["日"])]))
        #expect(text(snapshot, row: 0) == "日 a ")
        #expect(snapshot[0, 0].isWide)
        #expect(!snapshot[0, 1].isWide && !snapshot[0, 2].isWide)
    }

    @Test func `styles resolve to the colors and decorations to draw`() {
        let red: UInt32 = 0xFF0000
        let blue = RGBColor(red: 0, green: 0, blue: 0xFF)
        var plain = WireStyle()
        plain.foreground = red
        plain.background = 0x0000FF
        plain.bold = true
        plain.underline = .curly
        var inverse = plain
        inverse.inverse = true
        var faint = WireStyle()
        faint.faint = true
        var invisible = plain
        invisible.invisible = true

        var screen = PaneScreen(colors: colors)
        let snapshot = screen.apply(
            update(
                pane: 1, size: size(4, 1),
                rows: [
                    0: row("a", columns: 1, style: plain), 1: row("b", columns: 1, style: inverse),
                    2: row("c", columns: 1, style: faint),
                    3: row("d", columns: 1, style: invisible),
                ]))
        let redColor = RGBColor(red: 0xFF, green: 0, blue: 0)
        #expect(
            snapshot[0, 0]
                == Cell("a", foreground: redColor, background: blue, style: [.bold, .underline]))
        #expect(snapshot[1, 0].foreground == blue && snapshot[1, 0].background == redColor)
        let halfway = RGBColor(
            red: UInt8((UInt16(colors.foreground.red) + UInt16(colors.background.red)) / 2),
            green: UInt8((UInt16(colors.foreground.green) + UInt16(colors.background.green)) / 2),
            blue: UInt8((UInt16(colors.foreground.blue) + UInt16(colors.background.blue)) / 2))
        #expect(snapshot[2, 0].foreground == halfway)
        #expect(snapshot[3, 0].foreground == blue)
    }

    @Test func `rows an update doesn't list keep what the last one said`() {
        var screen = PaneScreen(colors: colors)
        _ = screen.apply(fullScreen(pane: 1, size: size(2, 3), ["one", "two"]))
        let snapshot = screen.apply(
            update(pane: 1, size: size(2, 3), rows: [1: row("2", columns: 3)]))
        #expect(text(snapshot, row: 0) == "one")
        #expect(text(snapshot, row: 1) == "2  ")
    }

    @Test func `a new size starts from a blank screen`() {
        var screen = PaneScreen(colors: colors)
        _ = screen.apply(fullScreen(pane: 1, size: size(2, 3), ["one", "two"]))
        let snapshot = screen.apply(
            update(pane: 1, size: size(3, 2), rows: [2: row("x", columns: 2)]))
        #expect(snapshot.size == GridSize(rows: 3, columns: 2))
        #expect((0..<3).map { text(snapshot, row: $0) } == ["  ", "  ", "x "])
    }

    @Test func `the cursor is drawn only while it's visible and on the screen`() {
        var screen = PaneScreen(colors: colors)
        var shown = update(pane: 1, size: size(2, 3), rows: [:], cursor: (1, 2))
        shown.cursor.shape = .bar
        #expect(
            screen.apply(shown).cursor
                == Cursor(row: 1, column: 2, shape: .bar, color: colors.cursor))

        var hidden = shown
        hidden.cursor.visible = false
        #expect(screen.apply(hidden).cursor == nil)

        var offScreen = shown
        offScreen.cursor.clearPosition()
        #expect(screen.apply(offScreen).cursor == nil)

        #expect(screen.apply(update(pane: 1, size: size(2, 3), rows: [:])).cursor == nil)
    }
}
