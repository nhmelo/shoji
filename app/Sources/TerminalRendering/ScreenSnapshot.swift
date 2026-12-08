/// An immutable copy of a pane's screen, as the renderer draws it: rows of cells, the
/// default background, and the cursor.
///
/// Colors and attributes are already resolved: palette indexes, inverse video, faint and
/// invisible text are applied before a snapshot is built, so every cell says exactly what
/// to draw. Snapshots are built off the main thread and handed to
/// ``SurfaceRenderer/show(_:)``.
public struct ScreenSnapshot: Sendable {
    /// The number of rows and columns of cells.
    public let size: GridSize

    /// The color behind every cell, and of any area the cells don't cover.
    public let background: RGBColor

    /// The cursor, or `nil` when it isn't drawn (hidden, or off in its blink cycle).
    public let cursor: Cursor?

    /// Every cell, row by row from the top.
    private let cells: [Cell]

    /// Creates a snapshot of `cells`, given row by row from the top.
    ///
    /// - Parameters:
    ///   - size: The number of rows and columns.
    ///   - background: The default background color.
    ///   - cells: `size.rows * size.columns` cells, row by row from the top.
    ///   - cursor: The cursor, or `nil` when none is drawn. Must lie inside the grid.
    public init(size: GridSize, background: RGBColor, cells: [Cell], cursor: Cursor?) {
        precondition(
            cells.count == size.rows * size.columns,
            "a snapshot needs exactly one cell per grid position"
        )
        if let cursor {
            precondition(
                (0..<size.rows).contains(cursor.row) && (0..<size.columns).contains(cursor.column),
                "the cursor must lie inside the grid"
            )
        }
        self.size = size
        self.background = background
        self.cells = cells
        self.cursor = cursor
    }

    /// The cell at `row` (from the top) and `column` (from the left).
    public subscript(row: Int, column: Int) -> Cell {
        cells[row * size.columns + column]
    }
}

/// A screen's dimensions in rows and columns. Never zero.
public struct GridSize: Hashable, Sendable {
    /// The number of rows. At least 1.
    public let rows: Int

    /// The number of columns. At least 1.
    public let columns: Int

    /// Creates a grid size. Both dimensions must be at least 1.
    public init(rows: Int, columns: Int) {
        precondition(rows >= 1 && columns >= 1, "a grid has at least one row and one column")
        self.rows = rows
        self.columns = columns
    }
}

/// One grid position: a grapheme, its colors and its style.
public struct Cell: Hashable, Sendable {
    /// The grapheme shown, or a space for an empty cell.
    public var character: Character

    /// The color of the grapheme and its decorations.
    public var foreground: RGBColor

    /// The color behind the grapheme.
    public var background: RGBColor

    /// The typeface variant and decorations.
    public var style: CellStyle

    /// Whether the grapheme is wide (CJK, most emoji) and spans this cell and the next.
    ///
    /// The next cell in the row is the wide grapheme's second half. It holds a space and
    /// its own background.
    public var isWide: Bool

    /// Creates a cell.
    public init(
        _ character: Character,
        foreground: RGBColor,
        background: RGBColor,
        style: CellStyle = [],
        isWide: Bool = false
    ) {
        self.character = character
        self.foreground = foreground
        self.background = background
        self.style = style
        self.isWide = isWide
    }
}

/// How a cell's grapheme is drawn: its typeface variant and its decorations.
public struct CellStyle: OptionSet, Hashable, Sendable {
    /// The bit set of styles.
    public let rawValue: UInt8

    /// Creates a style from its bit set.
    public init(rawValue: UInt8) {
        self.rawValue = rawValue
    }

    /// The bold variant of the font.
    public static let bold = CellStyle(rawValue: 1 << 0)
    /// The italic variant of the font.
    public static let italic = CellStyle(rawValue: 1 << 1)
    /// A line under the grapheme, in its foreground color.
    public static let underline = CellStyle(rawValue: 1 << 2)
    /// A line through the grapheme, in its foreground color.
    public static let strikethrough = CellStyle(rawValue: 1 << 3)
}

/// An opaque color in the sRGB color space.
public struct RGBColor: Hashable, Sendable {
    /// The red component.
    public var red: UInt8
    /// The green component.
    public var green: UInt8
    /// The blue component.
    public var blue: UInt8

    /// Creates a color from its sRGB components.
    public init(red: UInt8, green: UInt8, blue: UInt8) {
        self.red = red
        self.green = green
        self.blue = blue
    }
}

/// Where the cursor is and how it looks.
public struct Cursor: Hashable, Sendable {
    /// The row it's on, from the top.
    public var row: Int
    /// The column it's on, from the left.
    public var column: Int
    /// Its shape.
    public var shape: CursorShape
    /// Its color. A block cursor shows the grapheme under it in that cell's background color.
    public var color: RGBColor

    /// Creates a cursor.
    public init(row: Int, column: Int, shape: CursorShape, color: RGBColor) {
        self.row = row
        self.column = column
        self.shape = shape
        self.color = color
    }
}

/// The shape of the cursor.
public enum CursorShape: Hashable, Sendable {
    /// Fills the whole cell (both cells of a wide grapheme).
    case block
    /// A thin vertical bar at the cell's left edge.
    case bar
    /// A thin line along the cell's bottom edge.
    case underline
}
