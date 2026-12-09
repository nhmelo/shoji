import ShojiProtocol
import TerminalRendering

/// Turns the daemon's rows into cells to draw, with their colors and styles resolved.
struct RowDecoder: Sendable {
    let colors: TerminalColors

    /// An empty cell in the default colors.
    var blank: Cell {
        Cell(" ", foreground: colors.foreground, background: colors.background)
    }

    /// The cells of `row`, one per column.
    func cells(of row: WireRow) -> [Cell] {
        let columns = row.cellTextLengths.count
        var cells = Array(repeating: blank, count: columns)
        decode(row, into: &cells, at: 0, columns: columns)
        return cells
    }

    /// Writes the `columns` cells of `row` to `cells`, starting at `start`.
    func decode(_ row: WireRow, into cells: inout [Cell], at start: Int, columns: Int) {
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
