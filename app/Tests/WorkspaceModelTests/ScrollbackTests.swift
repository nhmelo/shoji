import ShojiProtocol
import TerminalRendering
import Testing

@testable import WorkspaceModel

struct ScrollbackTests {
    private var scrollback = Scrollback(colors: .standard)

    /// A two-row screen of four columns showing `lines`, with the cursor at `cursor`.
    private func live(_ lines: [String], cursor: (UInt32, UInt32)? = nil) -> ScreenSnapshot {
        var screen = PaneScreen(colors: .standard)
        var rows: [UInt32: WireRow] = [:]
        for (index, line) in lines.enumerated() {
            rows[UInt32(index)] = row(line, columns: 4)
        }
        return screen.apply(update(pane: 1, size: size(2, 4), rows: rows, cursor: cursor))
    }

    private func history(_ generation: UInt64 = 1, oldest: UInt64 = 0, top: UInt64)
        -> RowHistory
    {
        RowHistory(generation: generation, oldestRow: oldest, topRow: top)
    }

    /// Rows of the scrollback as fetched: `h` and the row number.
    private func fetched(_ rows: Range<UInt64>) -> [[Cell]] {
        let decoder = RowDecoder(colors: .standard)
        return rows.map { decoder.cells(of: row("h\($0)", columns: 4)) }
    }

    /// The text of the two rows the view shows, trimmed.
    private var visible: [String] {
        guard let screen = scrollback.screen else { return [] }
        let first = Int(screen.offset.rounded(.down))
        return (first..<first + 2).map { row in
            String((0..<4).map { screen.snapshot[row, $0].character })
                .trimmingCharacters(in: .whitespaces)
        }
    }

    @Test mutating func `at the bottom it shows the screen and fetches the scrollback above it`()
        throws
    {
        scrollback.show(live(["$ a", "$ b"]), history: history(top: 100))
        #expect(visible == ["$ a", "$ b"])
        #expect(scrollback.screen?.offset == 0)
        let next = try #require(scrollback.rowsToFetch())
        // Three screens above, nearest first.
        #expect(next.generation == 1 && next.rows == 94..<100)
    }

    @Test mutating func `scrolled back it shows fetched rows, blank until they arrive`() {
        scrollback.show(live(["$ a", "$ b"]), history: history(top: 100))
        scrollback.scroll(by: 3)
        #expect(scrollback.viewTop == 97)
        #expect(visible == ["", ""])

        scrollback.insert(fetched(94..<100), from: 94, generation: 1)
        #expect(visible == ["h97", "h98"])
        scrollback.scroll(by: -2)
        #expect(visible == ["h99", "$ a"])
    }

    @Test mutating func `scrolling keeps fractions of a row`() throws {
        scrollback.show(live(["$ a", "$ b"]), history: history(top: 100))
        scrollback.scroll(by: 0.25)
        #expect(scrollback.viewTop == 99.75)
        let offset = try #require(scrollback.screen?.offset)
        #expect(offset - offset.rounded(.down) == 0.75)
    }

    @Test mutating func `scrolling within the snapshot only moves the offset`() {
        scrollback.show(live(["$ a", "$ b"]), history: history(top: 100))
        scrollback.scroll(by: 3)
        let before = scrollback.screen
        scrollback.scroll(by: 1)
        #expect(scrollback.screen?.snapshotID == before?.snapshotID)
        #expect(scrollback.screen?.offset == (before?.offset ?? 0) - 1)
        scrollback.scroll(by: 20)
        #expect(scrollback.screen?.snapshotID != before?.snapshotID)
    }

    @Test mutating func `scrolling stops at the oldest row and follows the bottom again`() {
        scrollback.show(live(["$ a", "$ b"]), history: history(oldest: 90, top: 100))
        scrollback.scroll(by: 50)
        #expect(scrollback.viewTop == 90)
        scrollback.scroll(by: -50)
        #expect(scrollback.viewTop == nil)
        #expect(visible == ["$ a", "$ b"])
        #expect(scrollback.screen?.offset == 0)
    }

    @Test mutating func `output while scrolled back leaves the view on the same rows`() {
        scrollback.show(live(["$ a", "$ b"]), history: history(top: 100))
        scrollback.insert(fetched(94..<100), from: 94, generation: 1)
        scrollback.scroll(by: 3)
        scrollback.show(live(["$ b", "$ c"]), history: history(top: 101))
        #expect(scrollback.viewTop == 97)
        #expect(visible == ["h97", "h98"])
    }

    @Test mutating func `oldest rows dropped from under the view move it to the oldest kept`() {
        scrollback.show(live(["$ a", "$ b"]), history: history(top: 100))
        scrollback.scroll(by: 10)
        scrollback.show(live(["$ a", "$ b"]), history: history(oldest: 95, top: 100))
        #expect(scrollback.viewTop == 95)
    }

    @Test mutating func `a new generation forgets the rows and goes back to the bottom`() {
        scrollback.show(live(["$ a", "$ b"]), history: history(top: 100))
        scrollback.insert(fetched(94..<100), from: 94, generation: 1)
        scrollback.scroll(by: 3)
        scrollback.show(live(["$ a", "$ b"]), history: history(2, top: 50))
        #expect(scrollback.viewTop == nil)
        #expect(scrollback.rowsToFetch()?.rows == 44..<50)
        scrollback.insert(fetched(44..<50), from: 44, generation: 1)
        #expect(scrollback.rowsToFetch()?.rows == 44..<50, "rows of the old generation are ignored")
    }

    @Test mutating func `the alternate screen, with no scrollback, doesn't scroll`() {
        scrollback.show(live(["top", ""]), history: history(oldest: 100, top: 100))
        scrollback.scroll(by: 5)
        #expect(scrollback.viewTop == nil)
        #expect(scrollback.rowsToFetch() == nil)
    }

    @Test mutating func `fetching continues ahead of the view, nearest first, then stops`() {
        scrollback.show(live(["$ a", "$ b"]), history: history(top: 100))
        scrollback.scroll(by: 50)
        // The view shows 50 to 52, and the row half in view below; then above; then below.
        #expect(scrollback.rowsToFetch()?.rows == 50..<53)
        scrollback.insert(fetched(50..<53), from: 50, generation: 1)
        #expect(scrollback.rowsToFetch()?.rows == 44..<50)
        scrollback.insert(fetched(44..<50), from: 44, generation: 1)
        #expect(scrollback.rowsToFetch()?.rows == 53..<59)
        scrollback.insert(fetched(53..<59), from: 53, generation: 1)
        #expect(scrollback.rowsToFetch() == nil)
    }

    @Test mutating func `rows far from the view are forgotten`() {
        scrollback.show(live(["$ a", "$ b"]), history: history(top: 1000))
        scrollback.insert(fetched(994..<1000), from: 994, generation: 1)
        scrollback.scroll(by: 500)
        scrollback.insert(fetched(500..<503), from: 500, generation: 1)
        scrollback.scrollToBottom()
        #expect(scrollback.rowsToFetch()?.rows == 994..<1000)
    }

    @Test mutating func `the cursor moves with the screen's rows in the snapshot`() throws {
        scrollback.show(live(["$ a", "$ b"], cursor: (1, 3)), history: history(top: 100))
        #expect(scrollback.screen?.snapshot.cursor?.row == 1)
        scrollback.scroll(by: 1)
        let screen = try #require(scrollback.screen)
        let window = Int(screen.offset.rounded(.down))
        // The view's top is row 99, one row of the scrollback above the screen.
        #expect(screen.snapshot.cursor?.row == window + 2)
        scrollback.scroll(by: 20)
        #expect(scrollback.screen?.snapshot.cursor == nil)
    }
}
