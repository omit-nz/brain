import Foundation

/// A piece of speech the transcriber heard, timed in its own track.
public struct Heard: Sendable {
    public let text: String
    public let start: TimeInterval
    public let end: TimeInterval

    public init(text: String, start: TimeInterval, end: TimeInterval) {
        self.text = text
        self.start = start
        self.end = end
    }
}

/// A stretch the diariser gave to one voice.
public struct Turn: Sendable {
    public let speaker: String
    public let start: TimeInterval
    public let end: TimeInterval

    public init(speaker: String, start: TimeInterval, end: TimeInterval) {
        self.speaker = speaker
        self.start = start
        self.end = end
    }
}

/// What one speaker said before another did.
public struct Line: Sendable {
    public let speaker: String
    public let start: TimeInterval
    public var text: String

    public init(speaker: String, start: TimeInterval, text: String) {
        self.speaker = speaker
        self.start = start
        self.text = text
    }
}

/// Both tracks as one conversation. Your track is you. Each piece of the other track takes the
/// voice it overlaps most (the rule of the omit iPhone app), and pieces are ordered by when they
/// began once each track's start is added.
public func lines(
    you: [Heard], youOffset: TimeInterval, them: [Heard], turns: [Turn], themOffset: TimeInterval,
    me: String, with: [String]
) -> [Line] {
    // Negative for a turn the piece misses, by the gap between them, so the largest is also the nearest.
    func overlap(_ h: Heard, _ t: Turn) -> TimeInterval { min(h.end, t.end) - max(h.start, t.start) }
    let theirs = them.sorted { $0.start < $1.start }.map { piece in
        (piece, turns.max { overlap(piece, $0) < overlap(piece, $1) }?.speaker ?? "")
    }
    var voices: [String] = []
    for (_, voice) in theirs where !voices.contains(voice) { voices.append(voice) }
    // A name is only put on a voice when there is no doubt whose it is.
    func name(_ voice: String) -> String {
        if voices.count == 1 && with.count == 1 { return with[0] }
        return "Speaker \((voices.firstIndex(of: voice) ?? 0) + 1)"
    }

    let all =
        you.map { (speaker: me, start: $0.start + youOffset, text: $0.text) }
        + theirs.map { (speaker: name($0.1), start: $0.0.start + themOffset, text: $0.0.text) }
    var lines: [Line] = []
    for piece in all.sorted(by: { $0.start < $1.start }) {
        let text = piece.text.trimmingCharacters(in: .whitespacesAndNewlines)
        if text.isEmpty { continue }
        if lines.last?.speaker == piece.speaker {
            lines[lines.count - 1].text += " " + text
        } else {
            lines.append(Line(speaker: piece.speaker, start: piece.start, text: text))
        }
    }
    return lines
}
