/// The row rewritten in place while recording, as the text to write to the terminal.
public struct StatusRow {
    private var last: String?

    public init() {}

    /// What shows `line` as one row in a window `width` columns wide, nil without a window. Only the
    /// cursor's row is cleared: terminals differ on whether a row wraps when its window is made
    /// smaller, so moving up could erase what was said. A piece of the old row may stay behind.
    public mutating func show(_ line: String, width: Int?) -> String {
        // The last column stays free: some terminals wrap as soon as it is written.
        let row = width.map { cut(line, columns: $0 - 1) } ?? line
        if width != nil && row == last { return "" }
        last = row
        return "\r\u{1B}[2K\(row)"
    }

    /// What leaves the row behind, before anything else goes on the screen.
    public mutating func end() -> String {
        defer { last = nil }
        return last == nil ? "" : "\n"
    }
}

/// The start of `line` that fits in `columns` terminal columns, without control characters: a device
/// name holding a newline or an escape would break the row.
func cut(_ line: String, columns: Int) -> String {
    var used = 0
    let printable = String(String.UnicodeScalarView(line.unicodeScalars.filter { $0.properties.generalCategory != .control }))
    return String(
        printable.prefix {
            used += width(of: $0)
            return used <= columns
        })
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
            // U+FE0F, one of these, asks for the emoji shape of a narrow character.
            continue
        default:
            total += scalar.properties.isEmojiPresentation || wide.contains { $0.contains(scalar.value) } ? 2 : 1
        }
    }
    return character.unicodeScalars.contains("\u{FE0F}") ? max(total, 2) : total
}
