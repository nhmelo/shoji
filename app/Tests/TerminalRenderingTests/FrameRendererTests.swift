import Metal
import Testing

@testable import TerminalRendering

/// Offscreen renderings compared with reference images, and the frame ring.
struct FrameRendererTests {
    static let red = RGBColor(red: 0xE0, green: 0x40, blue: 0x40)
    static let green = RGBColor(red: 0x40, green: 0xC0, blue: 0x60)
    static let blue = RGBColor(red: 0x30, green: 0x60, blue: 0xD0)
    static let yellow = RGBColor(red: 0xF0, green: 0xD0, blue: 0x40)

    let harness: RenderHarness

    init() throws {
        harness = try RenderHarness()
    }

    /// Text in several colors, backgrounds, bold, italic, underline, strikethrough, and
    /// a block cursor.
    static var styledText: ScreenSnapshot {
        var builder = SnapshotBuilder(rows: 6, columns: 30)
        builder.write("$ ls -la ~/shoji", row: 0)
        builder.write("drwxr-xr-x", row: 1, foreground: green)
        builder.write("README.md", row: 1, column: 12, foreground: blue, style: .bold)
        builder.write("error:", row: 2, foreground: red, style: .bold)
        builder.write("italic", row: 2, column: 8, style: .italic)
        builder.write("both", row: 2, column: 16, style: [.bold, .italic])
        builder.write("underlined", row: 3, style: .underline)
        builder.write("struck", row: 3, column: 12, style: .strikethrough)
        builder.write(" selected ", row: 4, foreground: SnapshotBuilder.black, background: yellow)
        builder.write("{}[]()<>|\\/_-=+*&^%$#@!?", row: 5)
        builder.cursor = Cursor(row: 0, column: 2, shape: .block, color: SnapshotBuilder.white)
        return builder.snapshot
    }

    @Test func drawsStyledText() throws {
        let image = try harness.render(Self.styledText)
        try harness.expectMatchesReference(image, named: "styled-text")
    }

    @Test func drawsStyledTextAtDoubleScale() throws {
        let image = try harness.render(Self.styledText, scale: 2)
        try harness.expectMatchesReference(image, named: "styled-text@2x")
    }

    /// Wide CJK and emoji graphemes spanning two cells, graphemes of several scalars,
    /// combining marks, and a block cursor on a wide grapheme.
    @Test func drawsWideAndComposedGraphemes() throws {
        var builder = SnapshotBuilder(rows: 3, columns: 16)
        builder.write("漢字かな", row: 0, wide: ["漢", "字", "か", "な"])
        builder.write("😀👩‍💻🇵🇹", row: 1, wide: ["😀", "👩‍💻", "🇵🇹"])
        builder.write("e\u{301} n\u{303} a", row: 2)
        builder.cursor = Cursor(row: 0, column: 2, shape: .block, color: Self.yellow)

        let image = try harness.render(builder.snapshot, scale: 2)

        try harness.expectMatchesReference(image, named: "wide-graphemes@2x")
    }

    @Test(arguments: [CursorShape.bar, .underline])
    func drawsThinCursorsOverText(shape: CursorShape) throws {
        var builder = SnapshotBuilder(rows: 1, columns: 6)
        builder.write("cursor", row: 0)
        builder.cursor = Cursor(row: 0, column: 1, shape: shape, color: Self.yellow)

        let image = try harness.render(builder.snapshot)

        try harness.expectMatchesReference(image, named: "cursor-\(shape)")
    }

    @Test func fillsCellsWithTheirBackgroundAndTheRestWithTheDefault() throws {
        var builder = SnapshotBuilder(rows: 2, columns: 2)
        builder.background = Self.blue
        builder.write(" ", row: 0, background: Self.red)
        let snapshot = builder.snapshot
        let renderer = try harness.makeRenderer()
        renderer.show(snapshot)
        let (width, height) = harness.pixelSize(of: snapshot.size, scale: 1)

        // One pixel wider and taller than the cells.
        let image = try harness.render(with: renderer, width: width + 1, height: height + 1)

        #expect(image.color(x: 0, y: 0) == Self.red)
        #expect(image.color(x: width - 1, y: 0) == SnapshotBuilder.black)
        #expect(image.color(x: width, y: height) == Self.blue)
    }

    @Test func scrollingMovesContentUpByWholePixels() throws {
        let renderer = try harness.makeRenderer(scale: 2)
        renderer.show(Self.styledText)
        let (width, height) = harness.pixelSize(of: Self.styledText.size, scale: 2)

        let still = try harness.render(with: renderer, width: width, height: height)
        // 5.3 points at 2× is 10.6 pixels, drawn at 11.
        let scrolled = try harness.render(
            with: renderer, width: width, height: height, scrollOffset: 5.3
        )

        #expect(
            scrolled.rows(from: 0, count: height - 11) == still.rows(from: 11, count: height - 11))
    }

    @Test func newContentReplacesTheOld() throws {
        var first = SnapshotBuilder(rows: 1, columns: 4)
        first.write("old", row: 0)
        var second = SnapshotBuilder(rows: 1, columns: 4)
        second.write("new", row: 0)
        let renderer = try harness.makeRenderer()
        let (width, height) = harness.pixelSize(of: first.size, scale: 1)

        renderer.show(first.snapshot)
        _ = try harness.render(with: renderer, width: width, height: height)
        renderer.show(second.snapshot)
        let replaced = try harness.render(with: renderer, width: width, height: height)

        #expect(replaced == (try harness.render(second.snapshot)))
    }

    @Test func aScaleChangeDrawsAsIfMadeAtTheNewScale() throws {
        let renderer = try harness.makeRenderer(scale: 1)
        renderer.show(Self.styledText)
        let (width, height) = harness.pixelSize(of: Self.styledText.size, scale: 1)
        _ = try harness.render(with: renderer, width: width, height: height)

        renderer.setScale(2)
        let (doubleWidth, doubleHeight) = harness.pixelSize(of: Self.styledText.size, scale: 2)
        let rescaled = try harness.render(with: renderer, width: doubleWidth, height: doubleHeight)

        #expect(rescaled == (try harness.render(Self.styledText, scale: 2)))
    }

    @Test func refusesAFrameWhileTheGPUHoldsEverySlot() async throws {
        let renderer = try harness.makeRenderer()
        renderer.show(Self.styledText)
        let target = harness.makeTarget(width: 16, height: 16)

        let held = (0..<FrameRenderer.slotCount).compactMap { _ in
            renderer.encodeFrame(scrollOffset: 0, into: target)
        }
        let refused = renderer.encodeFrame(scrollOffset: 0, into: target)
        // Completion handlers run in the order they were added, so these run after the
        // renderer's own have returned the slots.
        for frame in held {
            await withCheckedContinuation { continuation in
                frame.addCompletedHandler { _ in continuation.resume() }
                frame.commit()
            }
        }
        let afterwards = renderer.encodeFrame(scrollOffset: 0, into: target)
        afterwards?.commit()

        #expect(held.count == FrameRenderer.slotCount)
        #expect(refused == nil)
        #expect(afterwards != nil)
    }
}
