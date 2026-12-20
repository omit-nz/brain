import Foundation

/// The line said to the other people before recording.
public let consentLine = "Mind if I record this? It's for my notes, and my AI assistant helps me write them up."

private func date(_ format: String, _ timeZone: TimeZone) -> DateFormatter {
    let formatter = DateFormatter()
    formatter.locale = Locale(identifier: "en_NZ_POSIX")
    formatter.timeZone = timeZone
    formatter.dateFormat = format
    return formatter
}

/// A YAML double-quoted string on one line, whatever a person typed.
private func quoted(_ text: String) -> String {
    let flat = text.components(separatedBy: .controlCharacters).filter { !$0.isEmpty }.joined(separator: " ")
    return "\"" + flat.replacingOccurrences(of: "\\", with: "\\\\").replacingOccurrences(of: "\"", with: "\\\"") + "\""
}

/// Why a watched call was stopped, said of "a guest" and never of a name.
private func because(_ stop: Stop) -> String? {
    switch stop {
    case .guestDeclined: "a guest asked not to be recorded"
    case .unknown: "a guest could not be matched"
    case .multiple: "two calls were live at once"
    case .unreachable: "the consent check could not be reached"
    // Nothing of a silent call is kept, so no note speaks of one.
    case .noSound: nil
    }
}

/// The meeting's note. `kind` and `visibility` make it brain's: history, and private.
public func note(_ session: Session, lines: [Line], timeZone: TimeZone = .current) -> String {
    let stamp = date("yyyy-MM-dd'T'HH:mm:ssxxx", timeZone)
    let minutes = Int(((session.ended ?? session.started).timeIntervalSince(session.started) / 60).rounded())
    let speakers = Set(lines.map(\.speaker)).count
    let unheard = session.unheard ?? []
    // How consent was had: asked aloud by a person, or watched on the source guest by guest.
    let consent: [String]
    var stopped = ""
    if let watched = session.meetCall {
        let last = date("HH:mm:ss", timeZone).string(from: watched.cleanUntil)
        consent = [
            "consent: \(quoted("every guest chose 'That's fine, join' before admission; checked every \(Int(Tracker.poll)) seconds, last at \(last)"))",
            "guests: \(watched.firstSeen.count)",
        ]
        if let why = watched.stop.flatMap(because) {
            let at = date("HH:mm", timeZone).string(from: watched.keepUntil)
            stopped = "Recording stopped at \(at) because \(why). What came before was kept.\n\n"
        }
    } else {
        consent = [
            "consent: \(quoted("confirmed by \(session.me) at \(stamp.string(from: session.consentAt)), before recording started"))",
            "asked: \(quoted(consentLine))",
        ]
    }
    let front =
        ["kind: history", "visibility: private"]
        + (session.meetCall == nil ? [] : ["source: meet"])
        + ["started: \(stamp.string(from: session.started))", "minutes: \(minutes)"]
        + consent
        + ["with: [\(session.with.map(quoted).joined(separator: ", "))]", "speakers: \(speakers)"]
        + (unheard.isEmpty ? [] : ["unheard: [\(unheard.map(\.rawValue).joined(separator: ", "))]"])
    var text = "---\n\(front.joined(separator: "\n"))\n---\n\n"
    text += "# Meeting, \(date("d MMMM yyyy HH:mm", timeZone).string(from: session.started))\n\n" + stopped
    if let warning = unheardLine(unheard) { text += warning + "\n\n" }
    for line in lines {
        let at = Int(line.start)
        text += "**\(line.speaker)** (\(at / 60):\(String(format: "%02d", at % 60))): \(line.text)\n\n"
    }
    if lines.isEmpty { text += "Nothing was heard.\n" }
    // The last line ends the file with one newline.
    while text.hasSuffix("\n") { text.removeLast() }
    return text + "\n"
}

/// Writes a new note, never over one that is there: a second call in a minute gets `-2`.
public func writeNote(_ text: String, started: Date, into folder: URL, timeZone: TimeZone = .current) throws -> URL {
    let stamp = date("yyyy-MM-dd-HHmm", timeZone).string(from: started)
    var nth = 1
    while true {
        let url = folder.appendingPathComponent("\(stamp)-meeting\(nth == 1 ? "" : "-\(nth)").md")
        let descriptor = open(url.path, O_CREAT | O_EXCL | O_WRONLY, 0o600)
        if descriptor >= 0 {
            let file = FileHandle(fileDescriptor: descriptor, closeOnDealloc: true)
            try file.write(contentsOf: Data(text.utf8))
            try file.close()
            return url
        }
        guard errno == EEXIST else { throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO) }
        nth += 1
    }
}

private func unheardLine(_ unheard: [Side]) -> String? {
    switch unheard {
    case []: nil
    case [.them]: "Nothing was heard from them, so this note holds only your side."
    case [.you]: "Nothing was heard from you, so this note holds only their side."
    default: "Nothing was heard from either side."
    }
}
