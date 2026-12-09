import ShojiProtocol

/// A wire grid size.
func size(_ rows: UInt32, _ columns: UInt32) -> WireGridSize {
    .with {
        $0.rows = rows
        $0.columns = columns
    }
}

/// A wire row of `columns` cells showing `text`, one character a cell, then empty cells,
/// in `style`. Characters in `wide` take two cells.
func row(_ text: String, columns: Int, style: WireStyle = WireStyle(), wide: Set<Character> = [])
    -> WireRow
{
    var row = WireRow()
    row.text = text
    for character in text {
        row.cellTextLengths.append(UInt32(character.utf8.count))
        if wide.contains(character) {
            row.wideCells.append(UInt32(row.cellTextLengths.count - 1))
            row.cellTextLengths.append(0)
        }
    }
    row.cellTextLengths += Array(repeating: 0, count: columns - row.cellTextLengths.count)
    row.styles = [
        .with {
            $0.cells = UInt32(columns)
            $0.style = style
        }
    ]
    return row
}

/// A screen update for `pane` of `size`, listing `rows` by index, with the cursor at
/// `cursor` (or none).
func update(
    pane: UInt64, size: WireGridSize, rows: [UInt32: WireRow], cursor: (UInt32, UInt32)? = nil
) -> WireScreenUpdate {
    .with { update in
        update.paneID = pane
        update.size = size
        update.rows = rows.keys.sorted().map { index in
            .with {
                $0.index = index
                $0.row = rows[index]!
            }
        }
        if let cursor {
            update.cursor = .with {
                $0.visible = true
                $0.position = .with {
                    $0.row = cursor.0
                    $0.column = cursor.1
                }
            }
        }
    }
}

/// A full-screen update for `pane`: each line of `lines` on its own row, at `history`
/// (generation, oldest row, top row) in the pane's history.
func fullScreen(
    pane: UInt64, size: WireGridSize, _ lines: [String],
    history: (UInt64, UInt64, UInt64) = (1, 0, 0)
) -> WireScreenUpdate {
    var rows: [UInt32: WireRow] = [:]
    for index in 0..<Int(size.rows) {
        rows[UInt32(index)] = row(
            index < lines.count ? lines[index] : "", columns: Int(size.columns))
    }
    var update = update(pane: pane, size: size, rows: rows)
    (update.historyGeneration, update.oldestRow, update.topRow) = history
    return update
}
