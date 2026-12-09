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
    private var size: GridSize?
    private var cells: [Cell] = []

    /// Creates a screen that has had no update yet.
    init(colors: TerminalColors) {
        self.colors = colors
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
            let blank = Cell(" ", foreground: colors.foreground, background: colors.background)
            cells = Array(repeating: blank, count: size.rows * size.columns)
        }
        for screenRow in update.rows {
            let row = Int(screenRow.index)
            precondition(row < size.rows, "the daemon sent row \(row) of a screen of \(size.rows)")
            decode(screenRow.row, into: row * size.columns, columns: size.columns)
        }
        return ScreenSnapshot(
            size: size, background: colors.background, cells: cells,
            cursor: update.hasCursor ? cursor(update.cursor) : nil)
    }

    /// Writes the `columns` cells of `row` to `cells`, starting at `start`.
    private mutating func decode(_ row: WireRow, into start: Int, columns: Int) {
        precondition(
            row.cellTextLengths.count == columns,
            "the daemon sent a row of \(row.cellTextLengths.count) cells for \(columns) columns"
        )
        var text = row.text
        text.withUTF8 { bytes in
            var offset = 0
            for (column, length) in row.cellTextLengths.enumerated() {
                let end = offset + Int(length)
                cells[start + column].character =
                    switch length {
                    case 0: " "
                    case 1: Character(Unicode.Scalar(bytes[offset]))
                    default: Character(String(decoding: bytes[offset..<end], as: UTF8.self))
                    }
                cells[start + column].isWide = false
                offset = end
            }
            precondition(
                offset == bytes.count, "the daemon sent a row whose text doesn't fit its cells")
        }
        for column in row.wideCells {
            cells[start + Int(column)].isWide = true
        }
        var column = 0
        for run in row.styles {
            let (foreground, background, style) = resolve(run.style)
            for index in start + column..<start + column + Int(run.cells) {
                cells[index].foreground = foreground
                cells[index].background = background
                cells[index].style = style
            }
            column += Int(run.cells)
        }
        precondition(
            column == columns, "the daemon sent style runs covering \(column) of \(columns) cells")
    }

    /// The colors and style to draw a cell of `style` with.
    ///
    /// Blink, overline and the underline's own color aren't drawn yet, and every kind of
    /// underline is drawn as a single line.
    private func resolve(_ style: WireStyle) -> (RGBColor, RGBColor, CellStyle) {
        var foreground = style.hasForeground ? RGBColor(style.foreground) : colors.foreground
        var background = style.hasBackground ? RGBColor(style.background) : colors.background
        if style.inverse {
            swap(&foreground, &background)
        }
        if style.faint {
            foreground = foreground.halfway(to: background)
        }
        if style.invisible {
            foreground = background
        }
        var cellStyle: CellStyle = []
        if style.bold { cellStyle.insert(.bold) }
        if style.italic { cellStyle.insert(.italic) }
        if style.underline != .none { cellStyle.insert(.underline) }
        if style.strikethrough { cellStyle.insert(.strikethrough) }
        return (foreground, background, cellStyle)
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

extension RGBColor {
    /// The color of a wire style: `0xRRGGBB`.
    fileprivate init(_ rgb: UInt32) {
        self.init(
            red: UInt8(truncatingIfNeeded: rgb >> 16), green: UInt8(truncatingIfNeeded: rgb >> 8),
            blue: UInt8(truncatingIfNeeded: rgb))
    }

    /// The color halfway between this one and `other`.
    fileprivate func halfway(to other: RGBColor) -> RGBColor {
        func mix(_ a: UInt8, _ b: UInt8) -> UInt8 { UInt8((UInt16(a) + UInt16(b)) / 2) }
        return RGBColor(
            red: mix(red, other.red), green: mix(green, other.green), blue: mix(blue, other.blue))
    }
}
