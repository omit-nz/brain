import Foundation

public enum MicStatus: Sendable {
    case notDetermined, denied, authorized
}

/// The last time system audio was heard, and by which build. Beside the work folder, where no session lists it.
struct Stamp: Codable {
    var build: String
    var heardAt: Date

    static func read(_ url: URL) -> Stamp? {
        try? JSONDecoder().decode(Stamp.self, from: Data(contentsOf: url))
    }

    func write(_ url: URL) {
        try? JSONEncoder().encode(self).write(to: url, options: .atomic)
        try? FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: url.path)
    }
}
