import CryptoKit
import Foundation

/// What a call note says about the call, apart from its words.
public struct CallFacts: Sendable {
    public let id8: String
    public let started: Date
    public let minutes: Int
    public let number: String?
    public let with: [String]

    public init(id8: String, started: Date, minutes: Int, number: String?, with: [String]) {
        self.id8 = id8
        self.started = started
        self.minutes = minutes
        self.number = number
        self.with = with
    }
}

/// A call's short name: the first eight hex digits of the SHA-256 of its media row's identifier.
public func callID(mediaID: String) -> String {
    SHA256.hash(data: Data(mediaID.utf8)).prefix(4).map { String(format: "%02x", $0) }.joined()
}

public func callName(started: Date, id8: String, timeZone: TimeZone) -> String {
    "\(date("yyyy-MM-dd-HHmm", timeZone).string(from: started))-call-\(id8).md"
}

/// The call's note, wherever it was put, whatever time stamp it was named with.
public func existingCall(_ id8: String, in folders: [URL]) -> URL? {
    for folder in folders {
        let names = (try? FileManager.default.contentsOfDirectory(atPath: folder.path)) ?? []
        if let name = names.sorted().first(where: { $0.hasSuffix("-call-\(id8).md") }) { return folder.appendingPathComponent(name) }
    }
    return nil
}

/// The call's note. The iPhone told both sides it was recording, and brain asked nobody, so the note says that.
public func callNote(_ facts: CallFacts, lines: [Line], timeZone: TimeZone) -> String {
    let stamp = date("yyyy-MM-dd'T'HH:mm:ssxxx", timeZone)
    var text = """
        ---
        kind: history
        visibility: private
        source: call
        route: ios-native
        call: \(facts.id8)
        direction: unknown

        """
    if let number = facts.number { text += "number: \(quoted(number))\n" }
    text += """
        with: [\(facts.with.map(quoted).joined(separator: ", "))]
        started: \(stamp.string(from: facts.started))
        minutes: \(facts.minutes)
        consent: \(quoted("the iPhone's own recording notice, played to both people when the recording started; brain did not ask"))
        asked: \(quoted("iPhone call recording notice, played by Apple"))
        speakers: \(Set(lines.map(\.speaker)).count)
        ---

        # Call, \(date("d MMMM yyyy HH:mm", timeZone).string(from: facts.started))


        """
    for line in lines {
        let at = Int(line.start)
        text += "**\(line.speaker)** (\(at / 60):\(String(format: "%02d", at % 60))): \(line.text)\n\n"
    }
    if lines.isEmpty { text += "Nothing was heard.\n" }
    while text.hasSuffix("\n") { text.removeLast() }
    return text + "\n"
}

/// The volume cannot move a file in without replacing one that is there.
public struct CannotPublishWhole: Error, Equatable {
    public init() {}
}

public struct NoteExists: Error, Equatable {
    public init() {}
}

/// Writes the note beside its destination in a hidden folder, then moves it in, failing if the name is taken:
/// a reader sees the whole note or none, and a name is published once.
public func publishCall(
    _ text: String, name: String, into folder: URL,
    rename: (String, String) -> Int32 = { renamex_np($0, $1, UInt32(RENAME_EXCL)) }
) throws -> URL {
    let writing = folder.appendingPathComponent(".writing")
    try FileManager.default.createDirectory(at: writing, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
    let temporary = writing.appendingPathComponent("\(name).\(UUID().uuidString)")
    sweepWriting(writing, now: Date())
    guard FileManager.default.createFile(atPath: temporary.path, contents: nil, attributes: [.posixPermissions: 0o600]) else {
        throw CocoaError(.fileWriteUnknown)
    }
    let file = try FileHandle(forWritingTo: temporary)
    try file.write(contentsOf: Data(text.utf8))
    try file.synchronize()
    try file.close()
    let destination = folder.appendingPathComponent(name)
    guard rename(temporary.path, destination.path) == 0 else {
        let code = errno
        try? FileManager.default.removeItem(at: temporary)
        if code == EEXIST { throw NoteExists() }
        if code == ENOTSUP || code == EINVAL { throw CannotPublishWhole() }
        throw POSIXError(POSIXErrorCode(rawValue: code) ?? .EIO)
    }
    return destination
}

/// Removes what a cut off publish left behind. A file under ten minutes old may be being written now.
func sweepWriting(_ folder: URL, now: Date) {
    for name in (try? FileManager.default.contentsOfDirectory(atPath: folder.path)) ?? [] {
        let file = folder.appendingPathComponent(name)
        let modified = (try? FileManager.default.attributesOfItem(atPath: file.path))?[.modificationDate] as? Date
        if let modified, now.timeIntervalSince(modified) > 600 { try? FileManager.default.removeItem(at: file) }
    }
}
