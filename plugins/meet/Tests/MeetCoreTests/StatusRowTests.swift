import Testing

@testable import MeetCore

/// The part of a terminal the status row uses, with the rewrapping a resize does.
private struct Screen {
    private var rows: [(cells: [Character], continues: Bool)] = [([], false)]
    private var row = 0
    private var column = 0
    var width: Int
    /// False as in xterm.js, which cuts the cursor's line at the new width and wraps only the others.
    private let rewrapsCursorLine: Bool

    init(width: Int, rewrapsCursorLine: Bool = true) {
        self.width = width
        self.rewrapsCursorLine = rewrapsCursorLine
    }

    var text: [String] { rows.map { String($0.cells) } }

    static func columns(_ character: Character) -> Int { character.isASCII ? 1 : 2 }
    private static func columns(_ cells: [Character]) -> Int { cells.reduce(0) { $0 + columns($1) } }

    mutating func write(_ text: String) {
        var rest = Substring(text)
        while let next = rest.popFirst() {
            switch next {
            case "\r": column = 0
            case "\n": move(continues: false)
            case "\u{1B}":
                rest.removeFirst()
                let count = rest.prefix { $0.isNumber }
                rest.removeFirst(count.count)
                switch rest.removeFirst() {
                case "A": row = max(0, row - (Int(count) ?? 1))
                case "J":
                    rows.removeSubrange((row + 1)...)
                    rows[row].cells = Array(rows[row].cells.prefix(column))
                case "K": rows[row].cells = []
                case let other: Issue.record("unknown escape \(other)")
                }
            default:
                if column + Self.columns(next) > width { move(continues: true) }
                rows[row].cells.append(next)
                column += Self.columns(next)
            }
        }
    }

    private mutating func move(continues: Bool) {
        row += 1
        column = 0
        if row == rows.count { rows.append(([], continues)) }
    }

    /// Wrapped rows join and wrap again, and the cursor stays after the last character.
    mutating func resize(_ new: Int) {
        var lines: [[Character]] = []
        for old in rows {
            if old.continues { lines[lines.count - 1] += old.cells } else { lines.append(old.cells) }
        }
        width = new
        rows = [([], false)]
        row = 0
        column = 0
        for (index, line) in lines.enumerated() {
            if index > 0 { move(continues: false) }
            let cursorLine = index == lines.count - 1
            write(cursorLine && !rewrapsCursorLine ? cut(String(line), columns: width) : String(line))
        }
    }
}

private let long = "0:01  you silent: MacBook Pro Micropho  them silent: MacBook Pro Speakers"
private let later = "0:02  you silent: MacBook Pro Micropho  them silent: MacBook Pro Speakers"

@Test func aRowWiderThanTheWindowStaysOneRow() {
    var status = StatusRow()
    var screen = Screen(width: 40)
    screen.write(status.show(long, width: 40))
    screen.write(status.show(later, width: 40))
    #expect(screen.text == [String(later.prefix(39))])
}

@Test func aWindowMadeSmallerLeavesOneRowAndWhatWasAboveIt() {
    var status = StatusRow()
    var screen = Screen(width: 80)
    screen.write("Recording.\n")
    screen.write(status.show(long, width: 80))
    screen.resize(30)
    #expect(screen.text.count == 4)
    screen.write(status.show(later, width: 30))
    #expect(screen.text == ["Recording.", String(later.prefix(29))])
}

@Test func aLineSaidAfterTheWindowShrankLeavesTheRowAsOneRow() {
    var status = StatusRow()
    var screen = Screen(width: 80)
    screen.write(status.show(long, width: 80))
    screen.resize(30)
    screen.write(status.end(width: 30))
    screen.write("Transcribing...")
    #expect(screen.text == [String(long.prefix(29)), "Transcribing..."])
    #expect(status.end(width: 30) == "")
}

/// VS Code and Cursor.
@Test func aTerminalThatKeepsTheCursorLineKeepsWhatIsAboveTheRow() {
    var status = StatusRow(terminalProgram: "vscode")
    var screen = Screen(width: 80, rewrapsCursorLine: false)
    screen.write("Sample warning.\nRecording.\n")
    screen.write(status.show(long, width: 80))
    screen.resize(30)
    screen.write(status.show(later, width: 30))
    #expect(screen.text == ["Sample warning.", "Recording.", String(later.prefix(29))])
}

@Test func aLineSaidAfterSuchATerminalShrankKeepsWhatIsAboveTheRow() {
    var status = StatusRow(terminalProgram: "vscode")
    var screen = Screen(width: 80, rewrapsCursorLine: false)
    screen.write("Recording.\n")
    screen.write(status.show(long, width: 80))
    screen.resize(30)
    screen.write(status.end(width: 30))
    screen.write("Transcribing...")
    #expect(screen.text == ["Recording.", String(long.prefix(29)), "Transcribing..."])
}

@Test func aRowThatSaysTheSameIsNotWrittenAgain() {
    var status = StatusRow()
    #expect(status.show(long, width: 30) != "")
    #expect(status.show(long, width: 30) == "")
    // The second differs only past the edge of the window.
    #expect(status.show(long + "!", width: 30) == "")
    // Something was said in between, so the same row goes on a new line.
    _ = status.end(width: 30)
    #expect(status.show(long, width: 30) != "")
}

@Test func aPipeGetsEveryRowWhole() {
    var status = StatusRow()
    #expect(status.show(long, width: nil) == "\r\u{1B}[2K\(long)")
    #expect(status.show(long, width: nil) == "\r\u{1B}[2K\(long)")
    #expect(status.end(width: nil) == "\n")
    #expect(status.end(width: nil) == "")
}

@Test(arguments: [
    "0:01  you silent: 会議室のマイク会議室のマイク",
    "0:01  you silent: 🎤🎧🎤🎧🎤🎧🎤🎧🎤🎧🎤🎧",
])
func wideCharactersAreCutByColumns(line: String) {
    for width in [20, 21] {
        var status = StatusRow()
        var screen = Screen(width: width)
        screen.write(status.show(line, width: width))
        #expect(screen.text.count == 1)
        let used = screen.text[0].reduce(0) { $0 + Screen.columns($1) }
        #expect(used == width - 1 || used == width - 2)
    }
}

@Test func aWindowOfOneColumnGetsNoRow() {
    var status = StatusRow()
    var screen = Screen(width: 1)
    screen.write(status.show("会議", width: 1))
    #expect(screen.text == [""])
}

@Test func aWideDeviceNameLeavesRoomForTheOtherSide() {
    let line = statusLine(
        elapsed: 3 * 3600, peaks: [:], silent: [.you, .them],
        devices: [.you: String(repeating: "会議室", count: 10), .them: String(repeating: "🎧", count: 30)])
    #expect(line.reduce(0) { $0 + Screen.columns($1) } <= 79, "\(line)")
    #expect(line.contains("them silent: 🎧"))
}
