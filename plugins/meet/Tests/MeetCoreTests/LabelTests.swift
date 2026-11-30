import Testing

@testable import MeetCore

private func piece(_ text: String, _ start: Double, _ end: Double) -> Heard { Heard(text: text, start: start, end: end) }
private func turn(_ speaker: String, _ start: Double, _ end: Double) -> Turn { Turn(speaker: speaker, start: start, end: end) }

private func spoken(_ lines: [Line]) -> [String] { lines.map { "\($0.speaker): \($0.text)" } }

@Test func twoTracksInterleaveByTheirOffsets() {
    // `them` began 2 s late, so its first piece comes after your piece at 1 s.
    let said = lines(you: [piece("hello", 1, 1.5)], youOffset: 0, them: [piece("hi", 0, 0.5)], turns: [turn("A", 0, 1)], themOffset: 2, me: "robin", with: ["Ana"])
    #expect(spoken(said) == ["robin: hello", "Ana: hi"])
    #expect(said.map(\.start) == [1, 2])
}

@Test func overlappingSpeechKeepsBothSides() {
    let said = lines(
        you: [piece("one", 0, 2), piece("three", 4, 5)], youOffset: 0,
        them: [piece("two", 1, 3), piece("four", 6, 7)], turns: [turn("A", 0, 8)], themOffset: 0, me: "robin", with: ["Ana"])
    #expect(spoken(said) == ["robin: one", "Ana: two", "robin: three", "Ana: four"])
}

@Test func consecutivePiecesOfOneVoiceAreOneLine() {
    let said = lines(you: [piece("so", 0, 1), piece(" then ", 1, 2), piece("  ", 2, 3)], youOffset: 0, them: [], turns: [], themOffset: 0, me: "robin", with: [])
    #expect(spoken(said) == ["robin: so then"])
}

@Test func oneVoiceAndOneNameIsNamed() {
    let said = lines(you: [], youOffset: 0, them: [piece("a", 0, 1), piece("b", 5, 6)], turns: [turn("X", 0, 10)], themOffset: 0, me: "robin", with: ["Ana"])
    #expect(spoken(said) == ["Ana: a b"])
}

@Test func twoVoicesAreNumberedNotNamed() {
    // One name was given, but two voices are heard: neither is guessed to be them.
    let said = lines(
        you: [], youOffset: 0, them: [piece("a", 0, 1), piece("b", 3, 4), piece("c", 6, 7)],
        turns: [turn("S9", 0, 1.5), turn("S2", 2.5, 4.5), turn("S9", 5.5, 8)], themOffset: 0, me: "robin", with: ["Ana"])
    #expect(spoken(said) == ["Speaker 1: a", "Speaker 2: b", "Speaker 1: c"])
}

@Test func aPieceBetweenTurnsTakesTheNearest() {
    let said = lines(you: [], youOffset: 0, them: [piece("a", 0, 1), piece("b", 9, 9.5)], turns: [turn("A", 0, 1), turn("B", 10, 11)], themOffset: 0, me: "robin", with: [])
    #expect(spoken(said) == ["Speaker 1: a", "Speaker 2: b"])
}

@Test func wordsWithNoTurnsAreKept() {
    let said = lines(you: [], youOffset: 0, them: [piece("a", 0, 1)], turns: [], themOffset: 0, me: "robin", with: ["Ana", "Bo"])
    #expect(spoken(said) == ["Speaker 1: a"])
}
