import ShojiProtocol
import TerminalRendering

/// The colors a pane's screen uses where its program sets none.
public struct TerminalColors: Hashable, Sendable {
    /// The color of text with no foreground color of its own.
    public var foreground: RGBColor
    /// The color behind cells with no background color of their own, and around the grid.
    public var background: RGBColor
    /// The cursor's color.
    public var cursor: RGBColor

    /// Creates a set of default colors.
    public init(foreground: RGBColor, background: RGBColor, cursor: RGBColor) {
        self.foreground = foreground
        self.background = background
        self.cursor = cursor
    }

    /// Light text on a near-black background.
    public static let standard = TerminalColors(
        foreground: RGBColor(red: 0xD8, green: 0xD8, blue: 0xD8),
        background: RGBColor(red: 0x1C, green: 0x1C, blue: 0x1E),
        cursor: RGBColor(red: 0xD8, green: 0xD8, blue: 0xD8)
    )
}

/// One pane's screen as its updates have described it so far, which turns each update
/// into a snapshot to draw.
///
/// Cells are kept with their colors resolved, so a snapshot is a copy of the grid and
/// an update costs only the rows it lists.
struct PaneScreen {
    private let colors: TerminalColors
    private let decoder: RowDecoder
    private var size: GridSize?
    private var cells: [Cell] = []

    /// Creates a screen that has had no update yet.
    init(colors: TerminalColors) {
        self.colors = colors
        decoder = RowDecoder(colors: colors)
    }

    /// Applies `update` and returns the screen it leaves.
    ///
    /// Rows the update doesn't list keep what earlier updates said, or are blank if
    /// the screen has no rows of this size yet. That is only so when the update follows
    /// one for an earlier attachment: the first update after attaching lists every row.
    mutating func apply(_ update: WireScreenUpdate) -> ScreenSnapshot {
        let size = GridSize(update.size)
        if size != self.size {
            self.size = size
            cells = Array(repeating: decoder.blank, count: size.rows * size.columns)
        }
        for screenRow in update.rows {
            let row = Int(screenRow.index)
            precondition(row < size.rows, "the daemon sent row \(row) of a screen of \(size.rows)")
            decoder.decode(
                screenRow.row, into: &cells, at: row * size.columns, columns: size.columns)
        }
        return ScreenSnapshot(
            size: size, background: colors.background, cells: cells,
            cursor: update.hasCursor ? cursor(update.cursor) : nil)
    }

    /// The cursor to draw for `cursor`, or `nil` when it's hidden or off the screen.
    ///
    /// Blinking isn't drawn yet, and a hollow block is drawn as a block.
    private func cursor(_ cursor: WireCursor) -> Cursor? {
        guard cursor.visible, cursor.hasPosition else { return nil }
        let shape: CursorShape =
            switch cursor.shape {
            case .block, .hollowBlock: .block
            case .bar: .bar
            case .underline: .underline
            // A shape a newer daemon knows and this build doesn't.
            case .UNRECOGNIZED: .block
            }
        return Cursor(
            row: Int(cursor.position.row), column: Int(cursor.position.column), shape: shape,
            color: colors.cursor)
    }
}
