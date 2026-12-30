import Testing

@testable import MeetCore

/// The part of a terminal the status row uses, with the rewrapping a resize does.
private struct Screen {
    private var rows: [(cells: [Character], continues: Bool)] = [([], false)]
    private var row = 0
    private var column = 0
    var width: Int

    init(width: Int) { self.width = width }

    var text: [String] { rows.map { String($0.cells) } }

    static func columns(_ character: Character) -> Int { character.isASCII ? 1 : 2 }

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
                // Clearing the cursor's row is all the status row may do: a cursor move fails the test.
                let last = rest.removeFirst()
                if count == "2" && last == "K" {
                    rows[row].cells = []
                } else {
                    Issue.record("escape \(count)\(last)")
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
            write(String(line))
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

/// Terminals differ on whether the row standing there wraps, so the cursor never moves up: a piece
/// of the old row may stay behind, and no line said before is ever cleared.
@Test func aWindowMadeSmallerKeepsEveryLineSaidAndThenAddsNoRow() {
    var status = StatusRow()
    var screen = Screen(width: 80)
    screen.write("Sample warning.\nRecording.\n")
    screen.write(status.show(long, width: 80))
    screen.resize(30)
    let rows = screen.text.count
    for second in 10..<20 {
        let line = "0:\(second)" + long.dropFirst(4)
        screen.write(status.show(line, width: 30))
        #expect(screen.text.count == rows)
        #expect(screen.text.last == String(line.prefix(29)))
    }
    #expect(Array(screen.text.prefix(2)) == ["Sample warning.", "Recording."])
}

@Test func aLineSaidGoesBelowTheRow() {
    var status = StatusRow()
    var screen = Screen(width: 80)
    screen.write(status.show(long, width: 80))
    screen.write(status.end())
    screen.write("Transcribing...")
    #expect(screen.text == [long, "Transcribing..."])
    #expect(status.end() == "")
}

@Test func aRowThatSaysTheSameIsNotWrittenAgain() {
    var status = StatusRow()
    #expect(status.show(long, width: 30) != "")
    #expect(status.show(long, width: 30) == "")
    // The second differs only past the edge of the window.
    #expect(status.show(long + "!", width: 30) == "")
    // Something was said in between, so the same row goes on a new line.
    _ = status.end()
    #expect(status.show(long, width: 30) != "")
}

@Test func aPipeGetsEveryRowWhole() {
    var status = StatusRow()
    #expect(status.show(long, width: nil) == "\r\u{1B}[2K\(long)")
    #expect(status.show(long, width: nil) == "\r\u{1B}[2K\(long)")
    #expect(status.end() == "\n")
    #expect(status.end() == "")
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

@Test func aControlCharacterInADeviceNameNeverReachesTheRow() {
    let line = statusLine(
        elapsed: 1, peaks: [:], silent: [.you, .them],
        devices: [.you: "Desk\nMic\r\n", .them: "\tUSB\u{1B}Out"])
    #expect(line == "0:01  you silent: DeskMic  them silent: USBOut")
}
