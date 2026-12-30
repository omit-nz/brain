/// The row rewritten in place while recording, as the text to write to the terminal.
public struct StatusRow {
    private var last: String?
    private let rewraps: Bool

    /// `terminalProgram` is TERM_PROGRAM. xterm.js, which VS Code and Cursor name `vscode`, never
    /// rewraps the line the cursor is on, and the row is always that line.
    public init(terminalProgram: String? = nil) {
        rewraps = terminalProgram != "vscode"
    }

    /// What shows `line` as one row in a window `width` columns wide, nil without a window.
    public mutating func show(_ line: String, width: Int?) -> String {
        guard let width else {
            last = line
            return "\r\u{1B}[2K\(line)"
        }
        // The last column stays free: some terminals wrap as soon as it is written.
        let row = cut(line, columns: width - 1)
        if row == last { return "" }
        defer { last = row }
        return redraw(row, width: width)
    }

    /// What leaves the row behind, before anything else goes on the screen.
    public mutating func end(width: Int?) -> String {
        guard let row = last else { return "" }
        defer { last = nil }
        guard let width, rows(row, width: width) > 1 else { return "\n" }
        return redraw(cut(row, columns: width - 1), width: width) + "\n"
    }

    /// A terminal that rewraps has wrapped the row standing in a window made smaller and left the
    /// cursor on its last part, so clearing starts that many rows up.
    private func redraw(_ row: String, width: Int) -> String {
        let above = rewraps ? last.map { rows($0, width: width) - 1 } ?? 0 : 0
        return "\r" + (above > 0 ? "\u{1B}[\(above)A" : "") + "\u{1B}[J" + row
    }
}

/// The start of `line` that fits in `columns` terminal columns.
func cut(_ line: String, columns: Int) -> String {
    var used = 0
    return String(
        line.prefix {
            used += width(of: $0)
            return used <= columns
        })
}

/// How many rows a terminal `width` columns wide gives `line`.
private func rows(_ line: String, width columns: Int) -> Int {
    var rows = 1
    var used = 0
    for character in line {
        let next = width(of: character)
        if used + next > columns && used > 0 {
            rows += 1
            used = 0
        }
        used += next
    }
    return rows
}

/// East Asian wide and fullwidth characters, which take two columns.
private let wide: [ClosedRange<UInt32>] = [
    0x1100...0x115F, 0x2E80...0x303E, 0x3041...0x33FF, 0x3400...0x4DBF, 0x4E00...0x9FFF, 0xA000...0xA4CF,
    0xAC00...0xD7A3, 0xF900...0xFAFF, 0xFE30...0xFE4F, 0xFF00...0xFF60, 0xFFE0...0xFFE6, 0x1F200...0x1F2FF,
    0x20000...0x3FFFD,
]

/// Terminals differ on emoji made of several parts, so each part counts: too wide cuts the row
/// short, too narrow would wrap it.
func width(of character: Character) -> Int {
    var total = 0
    for scalar in character.unicodeScalars {
        switch scalar.properties.generalCategory {
        case .nonspacingMark, .enclosingMark, .format:
            // U+FE0F asks for the emoji shape of a narrow character.
            continue
        default:
            if scalar.value == 0xFE0F { continue }
            total += scalar.properties.isEmojiPresentation || wide.contains { $0.contains(scalar.value) } ? 2 : 1
        }
    }
    return character.unicodeScalars.contains("\u{FE0F}") ? max(total, 2) : total
}
