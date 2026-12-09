import ShojiProtocol
import Synchronization
import TerminalRendering

/// A pane's screen as the view draws it: rows, and how far they're scrolled.
public struct ScrolledScreen: Sendable {
    /// The rows to draw: the screen, and while the view is scrolled back, rows of the
    /// scrollback around what it shows.
    public let snapshot: ScreenSnapshot

    /// How many rows the snapshot is scrolled up by, fractions included: its rows from
    /// here on fill the view.
    public let offset: Double

    /// Changes whenever ``snapshot`` does, whatever the pane, so a view can tell a new
    /// snapshot from a new offset.
    public let snapshotID: Int

    /// The source of snapshot ids, shared by every pane.
    fileprivate static let lastSnapshotID = Atomic<Int>(0)
}

/// Where a pane's screen sits in its history, in row numbers: rows are numbered from the
/// first row the pane ever had, within a history generation (see the protocol's
/// `FetchRows`).
struct RowHistory: Hashable, Sendable {
    /// Which numbering the row numbers belong to.
    var generation: UInt64
    /// The number of the oldest row the pane keeps.
    var oldestRow: UInt64
    /// The number of the screen's top row.
    var topRow: UInt64

    init(generation: UInt64, oldestRow: UInt64, topRow: UInt64) {
        self.generation = generation
        self.oldestRow = oldestRow
        self.topRow = topRow
    }

    init(_ update: WireScreenUpdate) {
        self.init(
            generation: update.historyGeneration, oldestRow: update.oldestRow, topRow: update.topRow
        )
    }
}

/// The shown pane's scrollback, as much of it as the view needs: where the view is
/// scrolled to, the rows fetched around there, and the ``ScrolledScreen`` to draw.
///
/// The view either follows the bottom, showing the screen as output arrives, or is
/// scrolled back to a row number, where it stays while output arrives. Rows of the
/// scrollback come from the daemon; ``rowsToFetch()`` says which to ask for next, nearest
/// the view first, a few screens ahead each way, so scrolling rarely reaches rows that
/// haven't arrived (those show blank until they do). Rows far from the view are
/// forgotten, so memory stays bounded however long the scrollback.
///
/// A new history generation renumbers every row, so the rows fetched are dropped and
/// the view goes back to the bottom.
struct Scrollback {
    /// How many screens of rows beyond the view are fetched, on each side.
    static let prefetchScreens = 3

    /// How many screens of rows beyond the view a snapshot holds, on each side, so most
    /// scrolling only moves the offset.
    static let marginScreens = 1

    /// The most rows asked for at once: few enough to arrive quickly.
    static let fetchLimit: UInt64 = 250

    /// What to draw, or `nil` before the first screen.
    private(set) var screen: ScrolledScreen?

    private let decoder: RowDecoder
    private var live: ScreenSnapshot?
    private var history: RowHistory?
    /// Rows of the scrollback fetched in `history`'s generation, by row number.
    private var rows: [UInt64: [Cell]] = [:]
    /// The row number at the top of the view, fractions included, or `nil` while it
    /// follows the bottom.
    private(set) var viewTop: Double?
    /// The row numbers of `screen`'s rows, or `nil` when it shows only the live screen.
    private var window: Range<UInt64>?

    /// Creates a scrollback with nothing to show yet.
    init(colors: TerminalColors) {
        decoder = RowDecoder(colors: colors)
    }

    /// Takes the pane's latest screen and where it sits in its history.
    mutating func show(_ live: ScreenSnapshot, history: RowHistory) {
        if history.generation != self.history?.generation {
            rows.removeAll()
            viewTop = nil
        }
        self.live = live
        self.history = history
        clampViewTop()
        place(rebuild: true)
    }

    /// Scrolls the view by `delta` rows: positive goes back toward older rows. The view
    /// stops at the oldest row, and at the bottom, where it follows the screen again.
    mutating func scroll(by delta: Double) {
        guard let history else { return }
        viewTop = (viewTop ?? Double(history.topRow)) - delta
        clampViewTop()
        place(rebuild: false)
    }

    /// Makes the view follow the bottom again.
    mutating func scrollToBottom() {
        guard viewTop != nil else { return }
        viewTop = nil
        place(rebuild: false)
    }

    /// Adds rows fetched from the daemon: `fetched` is the rows from `firstRow` on, in
    /// generation `generation`, decoded by a ``RowDecoder`` of this scrollback's colors.
    /// Rows of another generation are ignored.
    mutating func insert(_ fetched: [[Cell]], from firstRow: UInt64, generation: UInt64) {
        guard generation == history?.generation, !fetched.isEmpty else { return }
        for (index, row) in fetched.enumerated() {
            rows[firstRow + UInt64(index)] = row
        }
        forgetFarRows()
        let inserted = firstRow..<firstRow + UInt64(fetched.count)
        place(rebuild: window?.overlaps(inserted) ?? false)
    }

    /// The scrollback rows to fetch next: rows near the view that haven't been fetched,
    /// in the current generation; `nil` if there are none.
    func rowsToFetch() -> (generation: UInt64, rows: Range<UInt64>)? {
        guard let history, let live else { return nil }
        let (top, bottom) = visibleRows(live: live, history: history)
        let ahead = UInt64(live.size.rows * Self.prefetchScreens)
        let lowest = max(history.oldestRow, top.subtractingClamped(ahead))
        let highest = min(history.topRow, bottom + ahead)
        guard lowest < highest else { return nil }
        let missing = { (row: UInt64) in rows[row] == nil }
        // What's on view first, then above it (the way scrolling back goes), then below.
        let onView = rows(from: max(top, lowest), to: min(bottom, highest))
        if let first = onView.first(where: missing) {
            return (history.generation, run(from: first, upTo: onView.upperBound))
        }
        if let last = rows(from: lowest, to: min(top, highest)).reversed().first(where: missing) {
            var first = last
            while first > lowest, last - first + 1 < Self.fetchLimit, missing(first - 1) {
                first -= 1
            }
            return (history.generation, first..<last + 1)
        }
        if let first = rows(from: max(bottom, lowest), to: highest).first(where: missing) {
            return (history.generation, run(from: first, upTo: highest))
        }
        return nil
    }

    /// The rows from `first` up to `end`, or none if `end` is before `first`.
    private func rows(from first: UInt64, to end: UInt64) -> Range<UInt64> {
        first..<max(first, end)
    }

    /// The missing rows from `first` on, up to `limit` or the fetch limit.
    private func run(from first: UInt64, upTo limit: UInt64) -> Range<UInt64> {
        var end = first + 1
        while end < limit, end - first < Self.fetchLimit, rows[end] == nil {
            end += 1
        }
        return first..<end
    }

    /// The rows the view shows: from its top row to just past its bottom one, which a
    /// fractional offset leaves partly in view.
    private func visibleRows(live: ScreenSnapshot, history: RowHistory) -> (UInt64, UInt64) {
        let top = viewTop.map { UInt64($0.rounded(.down)) } ?? history.topRow
        return (top, top + UInt64(live.size.rows) + 1)
    }

    /// Keeps the view within the rows the pane keeps; at the bottom, it follows the screen.
    private mutating func clampViewTop() {
        guard let top = viewTop, let history else { return }
        let clamped = max(top, Double(history.oldestRow))
        viewTop = clamped < Double(history.topRow) ? clamped : nil
    }

    /// Forgets fetched rows far from the view, so they don't add up as it moves.
    private mutating func forgetFarRows() {
        guard let history, let live else { return }
        let (top, bottom) = visibleRows(live: live, history: history)
        let keep = UInt64(live.size.rows * Self.prefetchScreens * 2)
        let kept = top.subtractingClamped(keep)..<bottom + keep
        rows = rows.filter { kept.contains($0.key) }
    }

    /// Updates ``screen`` for where the view is: a new snapshot if `rebuild` says its rows
    /// changed or the view left them, else a new offset.
    private mutating func place(rebuild: Bool) {
        guard let live, let history else {
            screen = nil
            return
        }
        guard let viewTop else {
            if rebuild || window != nil || screen == nil {
                window = nil
                publish(live, offset: 0)
            }
            return
        }
        let (top, bottom) = visibleRows(live: live, history: history)
        guard let window, let screen, !rebuild, window.lowerBound <= top,
            bottom <= window.upperBound
        else {
            let margin = UInt64(live.size.rows * Self.marginScreens)
            let rows =
                max(
                    history.oldestRow, top.subtractingClamped(margin))..<min(
                    history.topRow + UInt64(live.size.rows), bottom + margin)
            self.window = rows
            publish(
                snapshot(of: rows, live: live, history: history),
                offset: viewTop - Double(rows.lowerBound))
            return
        }
        self.screen = ScrolledScreen(
            snapshot: screen.snapshot, offset: viewTop - Double(window.lowerBound),
            snapshotID: screen.snapshotID)
    }

    private mutating func publish(_ snapshot: ScreenSnapshot, offset: Double) {
        let id = ScrolledScreen.lastSnapshotID.add(1, ordering: .relaxed).newValue
        screen = ScrolledScreen(snapshot: snapshot, offset: offset, snapshotID: id)
    }

    /// The rows numbered `numbers`: fetched rows of the scrollback (blank where none has
    /// arrived yet), then rows of `live`, the screen whose top row is `history.topRow`.
    private func snapshot(of numbers: Range<UInt64>, live: ScreenSnapshot, history: RowHistory)
        -> ScreenSnapshot
    {
        let columns = live.size.columns
        let blankRow = Array(repeating: decoder.blank, count: columns)
        var cells: [Cell] = []
        cells.reserveCapacity(numbers.count * columns)
        for number in numbers {
            if number >= history.topRow {
                let row = Int(number - history.topRow)
                for column in 0..<columns {
                    cells.append(live[row, column])
                }
            } else {
                let row = rows[number] ?? blankRow
                precondition(
                    row.count == columns,
                    "a row of \(row.count) cells in a generation of \(columns) columns")
                cells.append(contentsOf: row)
            }
        }
        let screenStart = Int(history.topRow - numbers.lowerBound)
        let cursor = live.cursor.flatMap { cursor -> Cursor? in
            var shifted = cursor
            shifted.row += screenStart
            return shifted.row < numbers.count ? shifted : nil
        }
        return ScreenSnapshot(
            size: GridSize(rows: numbers.count, columns: columns), background: live.background,
            cells: cells, cursor: cursor)
    }
}

extension UInt64 {
    /// `self - other`, or 0 if `other` is larger.
    fileprivate func subtractingClamped(_ other: UInt64) -> UInt64 {
        self > other ? self - other : 0
    }
}
