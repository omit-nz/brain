import CryptoKit
import Foundation
import Testing

@testable import MeetCore

private let t0 = Date(timeIntervalSince1970: 1_796_000_000)
private func at(_ seconds: Double) -> Date { t0 + seconds }

private func seat(_ pid: String, ok: Bool = true, here: Bool = true, label: String? = nil) -> Seat {
    Seat(pid: pid, ok: ok, here: here, label: label)
}

private func reading(
    _ seconds: Double, clean: Bool = true, why: Why? = nil, guests: [Seat] = [seat("a")], room: String? = "r1",
    margin: Int = 6000, hold: Bool = false, asOf: Date? = nil, presenceAt: Date? = nil
) -> Result<Reading, Error> {
    let stamp = asOf ?? at(seconds)
    return .success(
        Reading(
            asOf: stamp, presenceAt: presenceAt ?? stamp, marginMs: margin, room: room, hold: hold, clean: clean,
            why: why, guests: guests))
}

private func noneLive(_ seconds: Double) -> Result<Reading, Error> {
    reading(seconds, clean: false, why: .noneLive, guests: [], room: nil)
}

private func declined(_ seconds: Double, _ guests: [Seat] = [seat("a"), seat("b", ok: false)]) -> Result<Reading, Error> {
    reading(seconds, clean: false, why: .guestDeclined, guests: guests)
}

private struct Offline: Error {}
private let held = URL(fileURLWithPath: "/brain/held")

extension Tracker {
    /// A poll answered the moment it was sent.
    mutating func poll(_ seconds: Double, _ read: Result<Reading, Error>, hearing: Bool = true, people: Verdict = .allow) -> Step {
        step(read: read, sent: at(seconds), now: at(seconds), hearing: hearing, people: people)
    }

    /// Clean polls every 2 seconds, from `from` to `to`.
    mutating func cleanPolls(_ from: Int, _ to: Int, guests: [Seat] = [seat("a")]) {
        for second in stride(from: from, through: to, by: 2) {
            _ = poll(Double(second), reading(Double(second), guests: guests))
        }
    }
}

/// A call started by a read at 0 and recorded from `start`.
private func recording(guests: [Seat] = [seat("a")], since start: Double = 0) -> Tracker {
    var tracker = Tracker()
    #expect(tracker.poll(0, reading(0, guests: guests)) == .start(room: "r1"))
    tracker.recording(since: at(start))
    return tracker
}

@Test func `row 1 a clean read starts a session`() {
    var tracker = Tracker()
    #expect(tracker.poll(0, reading(0)) == .start(room: "r1"))
    #expect(tracker.watched?.cleanUntil == at(0))
    #expect(tracker.watched?.keepUntil == at(-6))
    #expect(tracker.watched?.firstSeen == ["a": at(0)])
}

@Test func `row 1 a clean read for a stopped room starts nothing`() {
    var tracker = recording()
    _ = tracker.poll(2, declined(2))
    #expect(tracker.poll(4, reading(4)) == .idle)
}

/// A refusal of a call already stopped would overwrite what meet was told about it.
@Test func `a stopped room that still reads not clean is not refused again`() {
    var tracker = recording()
    _ = tracker.poll(2, declined(2))
    #expect(tracker.poll(4, declined(4)) == .idle)
}

private let unusable: [(String, Result<Reading, Error>)] = [
    ("a thrown error", .failure(Offline())),
    ("401", .failure(ConsentError.status(401))),
    ("500", .failure(ConsentError.status(500))),
    ("asOf 11 s old", reading(2, asOf: at(-9))),
    ("asOf 11 s ahead", reading(2, asOf: at(13))),
    ("presenceAt after asOf", reading(2, presenceAt: at(2.001))),
    ("presenceAt 11 s before asOf", reading(2, presenceAt: at(-9))),
    ("times far out of range", reading(2, asOf: Date(timeIntervalSince1970: 1e297))),
    ("presenceAt far out of range", reading(2, presenceAt: Date(timeIntervalSince1970: -1e297))),
    ("another room read clean", reading(2, room: "r2")),
    ("clean with no room", reading(2, room: nil)),
    ("clean with a why", reading(2, why: .unknown)),
]

@Test func `every unusable read stops the recording`() {
    for (what, read) in unusable {
        var tracker = recording()
        #expect(tracker.poll(2, read) == .end(keepUntil: at(-6), stop: .unreachable), "\(what)")
    }
}

@Test func `exactly 10 seconds is usable`() {
    for read in [reading(2, asOf: at(-8)), reading(2, asOf: at(12)), reading(2, presenceAt: at(-8))] {
        var tracker = recording()
        #expect(tracker.poll(2, read) == .keep)
    }
}

/// The wire is whole milliseconds, and a date is not.
@Test func `ten seconds to the millisecond survives date arithmetic`() {
    let now = Date(timeIntervalSince1970: 1_796_300_000.123)
    let old = Date(timeIntervalSince1970: 1_796_299_990.123)
    var tracker = Tracker()
    let read = Reading(asOf: old, presenceAt: old, marginMs: 6000, room: "r1", hold: false, clean: true, why: nil, guests: [seat("a")])
    #expect(tracker.step(read: .success(read), sent: now, now: now, hearing: true, people: .allow) == .start(room: "r1"))
}

@Test func `row 2 idle stays idle on an unusable read`() {
    for (what, read) in unusable where what != "another room read clean" {
        var tracker = Tracker()
        #expect(tracker.poll(2, read) == .idle, "\(what)")
        #expect(tracker.watched == nil)
    }
}

@Test func `decision row 3 gap`() {
    // The first gap counts from when recording began, here 9 s after the read that started the call,
    var tracker = recording(since: 9)
    #expect(tracker.poll(17.001, reading(17.001)) == .end(keepUntil: at(-6), stop: .unreachable))
    var onTime = recording(since: 9)
    #expect(onTime.poll(17, reading(17)) == .keep)
    // and each after it from the answer before.
    #expect(onTime.poll(25.001, reading(25.001)) == .end(keepUntil: at(11), stop: .unreachable))
}

/// Starting a call only offers it: until it is said to be recorded there is none to follow, and its
/// room may start again.
@Test func `a call is followed only once it is said to be recorded`() {
    var tracker = Tracker()
    #expect(tracker.poll(0, reading(0)) == .start(room: "r1"))
    #expect(tracker.poll(100, reading(100)) == .start(room: "r1"))
}

@Test func `host left keeps through cleanUntil less the margin and posts ended with kept all`() {
    var tracker = recording()
    tracker.cleanPolls(2, 20)
    #expect(tracker.poll(22, noneLive(22)) == .keep)
    #expect(tracker.poll(24, noneLive(24)) == .end(keepUntil: at(14), stop: nil))
    #expect(Reason(nil) == .ended)
    #expect(Kept(keepUntil: at(14), started: at(0), stop: nil) == .all)
}

@Test func `one none_live between two clean reads does not end the call`() {
    var tracker = recording()
    #expect(tracker.poll(2, noneLive(2)) == .keep)
    #expect(tracker.poll(4, reading(4)) == .keep)
    #expect(tracker.poll(6, noneLive(6)) == .keep)
    #expect(tracker.watched?.cleanUntil == at(4))
}

@Test func `a usable not-clean read with no why stops the call as unknown`() {
    var tracker = recording()
    #expect(tracker.poll(2, reading(2, clean: false)) == .end(keepUntil: at(-6), stop: .unknown))
}

@Test func `unknown and multiple each stop with their own Stop and the posted reasons`() {
    var first = recording()
    #expect(first.poll(2, reading(2, clean: false, why: .unknown)) == .end(keepUntil: at(-6), stop: .unknown))
    var second = recording()
    #expect(second.poll(2, reading(2, clean: false, why: .multiple, guests: [], room: nil)) == .end(keepUntil: at(-6), stop: .multiple))
    #expect(Reason(.unknown) == .unknown)
    #expect(Reason(.multiple) == .unknown)
    #expect(Reason(.guestDeclined) == .guest_declined)
    #expect(Reason(.unreachable) == .unreachable)
    #expect(Reason(.noSound) == .no_sound)
}

@Test func `row 1b a not-clean read while idle is refused and the room is not stopped`() {
    var tracker = Tracker()
    #expect(tracker.poll(0, declined(0)) == .refuse(room: "r1", stop: .guestDeclined))
    #expect(tracker.poll(2, reading(2)) == .start(room: "r1"))
}

@Test func `a guest ok and here for 10 reads, then ok:false and here in read 11, keeps nothing of them`() {
    var tracker = recording()
    tracker.cleanPolls(2, 18)
    #expect(tracker.poll(20, declined(20, [seat("a", ok: false)])) == .end(keepUntil: at(-6), stop: .guestDeclined))
    #expect(Kept(keepUntil: at(-6), started: at(0), stop: .guestDeclined) == .none)
}

@Test func `stoppedRooms: stop, none_live, then a clean read starts a new session`() {
    var tracker = recording()
    _ = tracker.poll(2, declined(2))
    #expect(tracker.poll(4, noneLive(4)) == .idle)
    #expect(tracker.poll(6, noneLive(6)) == .idle)
    #expect(tracker.poll(8, reading(8)) == .start(room: "r1"))
}

@Test func `after a stop one none_live read does not reopen the room`() {
    var tracker = recording()
    _ = tracker.poll(2, declined(2))
    #expect(tracker.poll(4, reading(4)) == .idle)
    #expect(tracker.poll(6, noneLive(6)) == .idle)
    #expect(tracker.poll(8, reading(8)) == .idle)
    // Nor do two that are not in a row.
    _ = tracker.poll(10, noneLive(10))
    _ = tracker.poll(12, .failure(Offline()))
    _ = tracker.poll(14, noneLive(14))
    #expect(tracker.poll(16, reading(16)) == .idle)
}

@Test func `stoppedRooms survives a restart mid-call`() throws {
    let folders = try Folders()
    var tracker = recording()
    _ = tracker.poll(2, declined(2))
    try tracker.save(folders.env.work)
    var restarted = Tracker(folders.env.work)
    #expect(restarted.poll(4, reading(4)) == .idle)
    let state = folders.env.work.appendingPathComponent("watch-state.json")
    let mode = try FileManager.default.attributesOfItem(atPath: state.path)[.posixPermissions] as? Int
    #expect(mode == 0o600)
}

@Test func `a stopped room is forgotten after 12 hours`() {
    var tracker = recording()
    _ = tracker.poll(2, declined(2))
    #expect(tracker.poll(2 + 12 * 3600 - 1, reading(2 + 12 * 3600 - 1)) == .idle)
    #expect(tracker.poll(2 + 12 * 3600 + 1, reading(2 + 12 * 3600 + 1)) == .start(room: "r1"))
}

@Test func `every clean poll writes keepUntil`() throws {
    var tracker = recording()
    var session = Session(started: at(0), consentAt: at(0), me: "robin", with: [], notes: "/tmp")
    for second in [2.0, 4, 6] {
        _ = tracker.poll(second, reading(second))
        session.vouch(try #require(tracker.watched), held: held)
        #expect(session.watched?.keepUntil == at(second - 6))
        #expect(session.watched?.cleanUntil == at(second))
    }
    // A killed recorder has only what is on disk.
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent("session-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: folder) }
    try session.save(folder)
    session = try Session.read(folder)
    let mode = try FileManager.default.attributesOfItem(atPath: folder.appendingPathComponent("watch.json").path)[.posixPermissions] as? Int
    #expect(mode == 0o600)
    #expect(session.watched?.keepUntil == at(0))
    #expect(session.watched?.room == "r1")
    #expect(session.watched?.firstSeen == ["a": at(0)])
    #expect(session.watched?.notOk == [])
    #expect(session.watched?.margin == 6)
}

@Test func `row 5 guest declined from the first poll leaves nothing`() {
    var tracker = Tracker()
    #expect(tracker.poll(0, declined(0, [seat("b", ok: false)])) == .refuse(room: "r1", stop: .guestDeclined))
    #expect(tracker.watched == nil)
}

@Test func `a guest ok for 10 reads then not, after leaving, trims at their firstSeen`() {
    var tracker = recording()
    tracker.cleanPolls(2, 10)
    tracker.cleanPolls(12, 30, guests: [seat("a"), seat("b")])
    let gone = declined(32, [seat("a"), seat("b", ok: false, here: false)])
    #expect(tracker.poll(32, gone) == .end(keepUntil: at(6), stop: .guestDeclined))
    #expect(Kept(keepUntil: at(6), started: at(0), stop: .guestDeclined) == .part)
}

@Test func `a guest who withdraws after leaving stops the call at that read`() {
    var tracker = recording()
    tracker.cleanPolls(2, 8)
    tracker.cleanPolls(10, 20, guests: [seat("a"), seat("b")])
    // The room itself still reads clean.
    let read = reading(22, guests: [seat("a"), seat("b", ok: false, here: false)])
    #expect(tracker.poll(22, read) == .end(keepUntil: at(4), stop: .guestDeclined))
    #expect(Kept(keepUntil: at(4), started: at(0), stop: .guestDeclined) == .part)
}

@Test func `nothing past the last clean presence is kept however stale the reads`() {
    var tracker = Tracker()
    _ = tracker.poll(0, reading(0, presenceAt: at(-9)))
    tracker.recording(since: at(0))
    for second in stride(from: 2.0, through: 20, by: 2) {
        _ = tracker.poll(second, reading(second, presenceAt: at(second - 9)))
    }
    #expect(tracker.poll(22, .failure(Offline())) == .end(keepUntil: at(5), stop: .unreachable))
}

@Test func `a call is vouched for from the presence its first read speaks of`() {
    var tracker = Tracker()
    _ = tracker.poll(0, reading(0, presenceAt: at(-9)))
    #expect(tracker.watched?.cleanUntil == at(-9))
}

/// A guest first seen at the last clean read takes nothing from what it vouched for.
@Test func `a no that moves no cut is not the reason a call stopped`() {
    var tracker = recording()
    _ = tracker.poll(2, reading(2, guests: [seat("a"), seat("b")]))
    let read = reading(4, clean: false, why: .unknown, guests: [seat("a"), seat("b", ok: false)])
    #expect(tracker.poll(4, read) == .end(keepUntil: at(-4), stop: .unknown))
}

@Test func `a later read of another room takes nothing from a call`() throws {
    var tracker = recording()
    tracker.cleanPolls(2, 20)
    var watched = try #require(tracker.watched)
    let other = try reading(22, guests: [seat("a", ok: false, here: false)], room: "r2", hold: true).get()
    watched.withdraw(other, sent: at(22))
    #expect(watched.keepUntil == at(14))
    #expect(watched.stop == nil && !watched.hold)
}

@Test func `a later read with an older presence takes back nothing vouched for`() {
    var tracker = recording()
    _ = tracker.poll(2, reading(2))
    _ = tracker.poll(4, reading(4, presenceAt: at(-5)))
    #expect(tracker.watched?.cleanUntil == at(2))
}

@Test func `a not-clean read about another room stops the call as unreachable and adds nothing`() {
    var tracker = recording()
    let read = reading(2, clean: false, why: .guestDeclined, guests: [seat("z", ok: false)], room: "r2")
    #expect(tracker.poll(2, read) == .end(keepUntil: at(-6), stop: .unreachable))
    #expect(tracker.watched?.firstSeen == ["a": at(0)])
    #expect(tracker.watched?.notOk == [])
}

@Test func `a second guest joining at read 5 and staying ok does not extend it`() {
    var tracker = recording()
    tracker.cleanPolls(2, 8)
    tracker.cleanPolls(10, 20, guests: [seat("a"), seat("b")])
    let read = declined(22, [seat("a", ok: false), seat("b")])
    #expect(tracker.poll(22, read) == .end(keepUntil: at(-6), stop: .guestDeclined))
}

@Test func `a not-here no-record row contributes no firstSeen`() {
    var tracker = recording(guests: [seat("a"), seat("n", ok: false, here: false)])
    tracker.cleanPolls(2, 20, guests: [seat("a"), seat("n", ok: false, here: false)])
    #expect(tracker.watched?.firstSeen == ["a": at(0)])
    #expect(tracker.watched?.keepUntil == at(14))
}

/// meet's clock 9 seconds ahead: presence is placed on this Mac's clock by its age in the read.
@Test func `firstSeen is the earlier of request-sent and presenceAt`() {
    var tracker = Tracker()
    let read = reading(0, asOf: at(9), presenceAt: at(6))
    _ = tracker.step(read: read, sent: at(0), now: at(0.5), hearing: true, people: .allow)
    #expect(tracker.watched?.firstSeen == ["a": at(-3)])
}

@Test func `margin is the larger of the floor and marginMs`() {
    var small = Tracker()
    _ = small.poll(0, reading(0, margin: 1000))
    #expect(small.watched?.keepUntil == at(-6))
    var large = Tracker()
    _ = large.poll(0, reading(0, margin: 12_000))
    large.recording(since: at(0))
    #expect(large.watched?.keepUntil == at(-12))
    // A stop the source did not answer keeps the last read's margin.
    #expect(large.poll(2, .failure(Offline())) == .end(keepUntil: at(-12), stop: .unreachable))
}

@Test func `the margin only grows within a call, so a later read loosens no cut`() {
    var tracker = Tracker()
    _ = tracker.poll(0, reading(0, margin: 6000))
    tracker.recording(since: at(0))
    _ = tracker.poll(2, reading(2, margin: 12_000))
    _ = tracker.poll(4, reading(4, margin: 6000))
    #expect(tracker.watched?.keepUntil == at(-8))
}

@Test func `row 7 silence ends with no_sound and keeps nothing`() throws {
    var tracker = recording()
    tracker.cleanPolls(2, 28)
    #expect(tracker.poll(30, reading(30), hearing: false) == .end(keepUntil: .distantPast, stop: .noSound))
    #expect(Kept(keepUntil: .distantPast, started: at(0), stop: .noSound) == .none)
    // The session is what a trim or a recovery reads.
    var session = Session(started: at(0), consentAt: at(0), me: "robin", with: [], notes: "/tmp")
    session.vouch(try #require(tracker.watched), held: held)
    #expect(session.watched?.keepUntil == .distantPast)
    #expect(session.watched?.stop == .noSound)
}

/// A call known silent keeps nothing, however the poll that found it so also ends it.
@Test func `a silent call keeps nothing whatever else ends it`() {
    let reads: [(Result<Reading, Error>, Stop)] = [(.failure(Offline()), .unreachable), (declined(30), .guestDeclined)]
    for (read, stop) in reads {
        var tracker = recording()
        tracker.cleanPolls(2, 28)
        #expect(tracker.poll(30, read, hearing: false) == .end(keepUntil: .distantPast, stop: stop), "\(stop)")
        #expect(tracker.watched?.keepUntil == .distantPast)
    }
}

@Test func `a damaged watch-state file starts nothing until a none_live read`() throws {
    let folders = try Folders()
    try Data("{garbage".utf8).write(to: folders.env.work.appendingPathComponent("watch-state.json"))
    var tracker = Tracker(folders.env.work)
    #expect(tracker.poll(0, reading(0)) == .idle)
    #expect(tracker.poll(13 * 3600, reading(13 * 3600)) == .idle)
    // Another restart before the way out still starts nothing.
    try tracker.save(folders.env.work)
    var again = Tracker(folders.env.work)
    #expect(again.poll(13 * 3600 + 2, reading(13 * 3600 + 2)) == .idle)
    #expect(again.poll(13 * 3600 + 4, noneLive(13 * 3600 + 4)) == .idle)
    #expect(again.poll(13 * 3600 + 6, noneLive(13 * 3600 + 6)) == .idle)
    #expect(again.poll(13 * 3600 + 8, reading(13 * 3600 + 8)) == .start(room: "r1"))
}

@Test func `with no watch-state file a clean read starts`() throws {
    var tracker = Tracker(try Folders().env.work)
    #expect(tracker.poll(0, reading(0)) == .start(room: "r1"))
}

@Test func `skew is measured when the read is taken`() {
    var tracker = Tracker()
    let read = reading(12)
    #expect(tracker.step(read: read, sent: at(0), now: at(3), hearing: true, people: .allow) == .start(room: "r1"))
}

@Test func `a call that ended on two none_live reads is over and its room may start again`() {
    var tracker = recording()
    _ = tracker.poll(2, noneLive(2))
    #expect(tracker.poll(4, noneLive(4)) == .end(keepUntil: at(-6), stop: nil))
    #expect(tracker.poll(6, reading(6)) == .start(room: "r1"))
}

@Test func `a people deny stops as guest_declined and a failure as unreachable`() {
    for (verdict, stop) in [(Verdict.deny(["a"]), Stop.guestDeclined), (.failed, .unreachable)] {
        var tracker = recording()
        #expect(tracker.poll(2, reading(2), people: verdict) == .end(keepUntil: at(-6), stop: stop))
    }
    var idle = Tracker()
    #expect(idle.poll(0, reading(0), people: .deny(["a"])) == .refuse(room: "r1", stop: .guestDeclined))
    #expect(idle.poll(2, reading(2), people: .failed) == .idle)
}

/// The read that people turns down still says who withdrew.
@Test func `a withdrawal in the read people turned down still trims`() {
    var tracker = recording(guests: [seat("a"), seat("b")])
    tracker.cleanPolls(2, 20, guests: [seat("a"), seat("b")])
    let read = reading(22, guests: [seat("a"), seat("b", ok: false, here: false)])
    #expect(tracker.poll(22, read, people: .failed) == .end(keepUntil: at(-6), stop: .guestDeclined))
}

/// brain's no and the source's, of the same guest on the same read, keep the same.
@Test func `a brain deny cuts what the source's own no would`() {
    let rows = [seat("a"), seat("b")]
    var bySource = recording()
    bySource.cleanPolls(2, 20)
    let no = reading(22, clean: false, why: .guestDeclined, guests: [seat("a"), seat("b", ok: false)], presenceAt: at(13))
    #expect(bySource.poll(22, no) == .end(keepUntil: at(7), stop: .guestDeclined))
    var byBrain = recording()
    byBrain.cleanPolls(2, 20)
    #expect(byBrain.poll(22, reading(22, guests: rows, presenceAt: at(13)), people: .deny(["b"])) == .end(keepUntil: at(7), stop: .guestDeclined))
    // Even when the read comes too late to keep recording on.
    var late = recording()
    late.cleanPolls(2, 8)
    late.cleanPolls(10, 20, guests: rows)
    #expect(late.poll(30, reading(30, guests: rows), people: .deny(["b"])) == .end(keepUntil: at(4), stop: .guestDeclined))
}

@Test func hold_is_sticky_for_the_session() throws {
    var tracker = recording()
    _ = tracker.poll(2, reading(2, hold: true))
    _ = tracker.poll(4, reading(4, hold: false))
    #expect(tracker.watched?.hold == true)
    var session = Session(started: at(0), consentAt: at(0), me: "robin", with: [], notes: "/tmp")
    session.vouch(try #require(tracker.watched), held: held)
    #expect(session.watched?.hold == true)
}

@Test func `a hold in the read that stops the call still holds it`() {
    var tracker = recording()
    _ = tracker.poll(2, reading(2, clean: false, why: .unknown, hold: true))
    #expect(tracker.watched?.hold == true)
}

@Test func `hold moves the notes once and never back`() throws {
    var tracker = recording()
    var session = Session(started: at(0), consentAt: at(0), me: "robin", with: [], notes: "/vault/meetings")
    session.vouch(try #require(tracker.watched), held: held)
    #expect(session.notes == "/vault/meetings")
    _ = tracker.poll(2, reading(2, hold: true))
    session.vouch(try #require(tracker.watched), held: held)
    #expect(session.notes == "/brain/held")
    _ = tracker.poll(4, reading(4, hold: false))
    session.vouch(try #require(tracker.watched), held: held)
    // Even a history that no longer says hold does not bring the note back.
    session.vouch(Watched(room: "r1", cleanUntil: at(4)), held: held)
    #expect(session.notes == "/brain/held")
}

@Test func `a hold on another room does not hold this call`() {
    var tracker = recording()
    _ = tracker.poll(2, reading(2, clean: false, why: .unknown, room: "r2", hold: true))
    #expect(tracker.watched?.hold == false)
}

/// The released brain meet knows sessions by `session.json` and would write any it finds up uncut.
@Test func `a watched session is saved where a released brain meet does not look`() throws {
    let folders = try Folders()
    let folder = try folders.left("watched", started: at(0))
    try FileManager.default.removeItem(at: folder.appendingPathComponent("session.json"))
    var session = Session(started: at(0), consentAt: at(0), me: "robin", with: [], notes: "/tmp")
    session.watched = Watched(room: "r1", cleanUntil: at(4))
    try session.save(folder)
    #expect(!FileManager.default.fileExists(atPath: folder.appendingPathComponent("session.json").path))
    #expect(try Session.read(folder).watched?.room == "r1")
    #expect(unfinished(in: folders.env.work).map(\.lastPathComponent) == ["watched"])
    let mode = try FileManager.default.attributesOfItem(atPath: folder.appendingPathComponent("watch.json").path)[.posixPermissions] as? Int
    #expect(mode == 0o600)
}

@Test func `a lock is told as held without being taken`() throws {
    let folders = try Folders()
    let work = folders.env.work
    #expect(!recordingHeld(in: work))
    var lock = recordingLock(in: work)
    #expect(recordingHeld(in: work))
    lock = nil
    _ = lock
    #expect(!recordingHeld(in: work))
}

/// A program being started holds a copy of every descriptor until it is running.
@Test func `a lock given up is free though a copy of its descriptor lives on`() throws {
    let work = try Folders().env.work
    var lock = recordingLock(in: work)
    #expect(lock != nil)
    let copy = dup(try descriptor(of: work.appendingPathComponent("recording/lock")))
    defer { close(copy) }
    lock = nil
    _ = lock
    #expect(!recordingHeld(in: work))
    #expect(recordingLock(in: work) != nil)
}

@Test func `a program started while a lock is held does not keep it past a kill`() async throws {
    let work = try Folders().env.work
    let lock = try #require(recordingLock(in: work))
    // Never given up, as by a process that is killed.
    _ = Unmanaged.passRetained(lock)
    let held = try descriptor(of: work.appendingPathComponent("recording/lock"))
    // A plain spawn, which hands on every descriptor not marked to close.
    let words: [UnsafeMutablePointer<CChar>?] = [strdup("/bin/sleep"), strdup("30"), nil]
    defer { words.forEach { free($0) } }
    var child = pid_t()
    try #require(posix_spawn(&child, "/bin/sleep", nil, nil, words, nil) == 0)
    defer {
        kill(child, SIGKILL)
        waitpid(child, nil, 0)
    }
    // What the system does for a process that is killed.
    close(held)
    // Another test's program may hold a copy until it is running; this one would hold it for 30 s.
    var again: FileLock?
    for _ in 0..<500 where again == nil {
        again = recordingLock(in: work)
        if again == nil { try await Task.sleep(for: .milliseconds(10)) }
    }
    #expect(again != nil)
}

/// How often another process is refused the lock on `folder` while `asking` is done over and over.
/// It is another process so that nothing this one spawns can hold a copy of what it takes.
private func refusals(of folder: URL, while asking: () -> Void) throws -> String {
    let taker = Process()
    taker.executableURL = URL(fileURLWithPath: "/usr/bin/perl")
    taker.arguments = [
        "-MFcntl=:flock", "-e",
        "open(my $f, '+>>', $ARGV[0]) or die; my $n = 0; for (1..100000) { if (flock($f, LOCK_EX|LOCK_NB)) { flock($f, LOCK_UN) } else { $n++ } } print $n",
        folder.appendingPathComponent("lock").path,
    ]
    let said = Pipe()
    taker.standardOutput = said
    try taker.run()
    while taker.isRunning { asking() }
    return String(decoding: said.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
}

@Test func `a lock that cannot be asked about counts as held`() throws {
    let work = try Folders().env.work
    _ = recordingLock(in: work)
    let file = work.appendingPathComponent("recording/lock")
    try FileManager.default.setAttributes([.posixPermissions: 0], ofItemAtPath: file.path)
    defer { try? FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: file.path) }
    #expect(recordingHeld(in: work))
}

@Test func `asking whether a call is being recorded never takes the lock`() throws {
    let work = try Folders().env.work
    _ = recordingLock(in: work)
    #expect(try refusals(of: work.appendingPathComponent("recording")) { _ = recordingHeld(in: work) } == "0")
}

@Test func `listing unfinished sessions never takes their locks`() throws {
    let folders = try Folders()
    let folder = try folders.left("one", started: at(0))
    #expect(try refusals(of: folder) { _ = unfinished(in: folders.env.work) } == "0")
}

@Test func `an old 0.4.0 session.json decodes`() throws {
    let folders = try Folders()
    let folder = folders.env.work.appendingPathComponent("old")
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    let old = #"{"started":818000000,"consentAt":818000000,"me":"robin","with":["Ana"],"notes":"/tmp/n","youOffset":0.5}"#
    try Data(old.utf8).write(to: folder.appendingPathComponent("session.json"))
    let session = try Session.read(folder)
    #expect(session.watched == nil)
    #expect(session.youOffset == 0.5)
}

@Test func `kept is all on a normal end, part on a partial stop and none when nothing remains`() {
    #expect(Kept(keepUntil: at(60), started: at(0), stop: nil) == .all)
    #expect(Kept(keepUntil: at(60), started: at(0), stop: .unreachable) == .part)
    #expect(Kept(keepUntil: at(0), started: at(0), stop: .unreachable) == .none)
    #expect(Kept(keepUntil: at(-6), started: at(0), stop: nil) == .none)
}

// The client and the contract.

private func fixtureData() throws -> Data {
    try Data(contentsOf: URL(fileURLWithPath: #filePath).deletingLastPathComponent().appendingPathComponent("Fixtures/consent-contract.json"))
}

/// One body of the contract, as meet serves it.
private func body(_ section: String, _ name: String) throws -> Data {
    let all = try #require(try JSONSerialization.jsonObject(with: fixtureData()) as? [String: Any])
    let bodies = try #require(all[section] as? [String: Any])
    return try JSONSerialization.data(withJSONObject: try #require(bodies[name]))
}

private final class FakeTransport: @unchecked Sendable {
    private let lock = NSLock()
    private(set) var asked: [(path: String, method: String, headers: [String: String], body: Data?)] = []
    var answer: Result<(status: Int, data: Data), Error> = .success((200, Data()))

    var transport: Transport {
        { request in
            self.lock.withLock { self.asked.append((request.path, request.method, request.headers, request.body)) }
            return try self.answer.get()
        }
    }
}

@Test func contract_fixture_is_the_pinned_one() throws {
    let hash = SHA256.hash(data: try fixtureData()).map { String(format: "%02x", $0) }.joined()
    #expect(hash == "07714592a0ff197e43722c8008d5df357b683a40df3bd447636f806bb5c6201f")
}

@Test func `a literal body with real millisecond values decodes`() async throws {
    let fake = FakeTransport()
    fake.answer = .success((200, try body("live", "clean")))
    let read = try await ConsentClient(transport: fake.transport, token: { "tok" }).read()
    #expect(read.asOf == Date(timeIntervalSince1970: 1_796_300_000))
    #expect(read.presenceAt == Date(timeIntervalSince1970: 1_796_299_998))
    #expect(read.marginMs == 12000)
    #expect(read.room == "abcdefghijklmnopqrst")
    #expect(read.guests.map(\.here) == [true, false])
    #expect(read.guests.first?.label == "Sam Example")
}

@Test func contract_bodies_decode_and_decide() async throws {
    let now = Date(timeIntervalSince1970: 1_796_300_000)
    let wanted: [(String, Step, Bool)] = [
        ("clean", .start(room: "abcdefghijklmnopqrst"), false),
        ("clean_held", .start(room: "abcdefghijklmnopqrst"), true),
        ("guest_declined", .refuse(room: "abcdefghijklmnopqrst", stop: .guestDeclined), false),
        ("unknown", .refuse(room: "abcdefghijklmnopqrst", stop: .unknown), false),
        ("none_live", .idle, false),
        ("multiple", .refuse(room: nil, stop: .multiple), false),
    ]
    for (name, step, held) in wanted {
        let fake = FakeTransport()
        fake.answer = .success((200, try body("live", name)))
        let read = try await ConsentClient(transport: fake.transport, token: { "tok" }).read()
        var tracker = Tracker()
        #expect(tracker.step(read: .success(read), sent: now, now: now, hearing: true, people: .allow) == step, "\(name)")
        #expect((tracker.watched?.hold ?? false) == held, "\(name)")
    }
}

@Test func `a body with no hold, or a hold that is no boolean, does not decode`() async throws {
    let clean = try #require(String(data: try body("live", "clean"), encoding: .utf8))
    #expect(clean.contains("\"hold\":false"))
    for broken in [clean.replacingOccurrences(of: "\"hold\":false,", with: "").replacingOccurrences(of: ",\"hold\":false", with: ""), clean.replacingOccurrences(of: "\"hold\":false", with: "\"hold\":\"no\"")] {
        let fake = FakeTransport()
        fake.answer = .success((200, Data(broken.utf8)))
        await #expect(throws: (any Error).self) { try await ConsentClient(transport: fake.transport, token: { "tok" }).read() }
    }
}

@Test func `ConsentClient maps 401, timeout and garbage to unusable`() async throws {
    let fake = FakeTransport()
    let client = ConsentClient(transport: fake.transport, token: { "tok" })
    let clean = try body("live", "clean")
    let answers: [Result<(status: Int, data: Data), Error>] = [
        .success((401, clean)), .success((204, clean)), .success((500, clean)), .failure(URLError(.timedOut)),
        .success((200, Data("<html>".utf8))), .success((200, Data("{}".utf8))),
    ]
    for answer in answers {
        fake.answer = answer
        await #expect(throws: (any Error).self) { try await client.read() }
    }
    #expect(fake.asked.allSatisfy { $0.path == "/device/live" && $0.method == "GET" && $0.body == nil })
    #expect(fake.asked.allSatisfy { $0.headers == ["Authorization": "Bearer tok"] })
    fake.answer = .success((401, clean))
    await #expect(throws: ConsentError.status(401)) { try await client.read() }
}

/// A request that goes on for twenty seconds whatever is asked of it, and notes being let go.
private final class Hanging: @unchecked Sendable {
    private let lock = NSLock()
    private var count = 0
    var letGo: Int { lock.withLock { count } }

    var transport: Transport {
        { _ in
            await withTaskCancellationHandler {
                await Task.detached { try? await Task.sleep(for: .seconds(20)) }.value
            } onCancel: {
                self.lock.withLock { self.count += 1 }
            }
            return (200, try body("live", "clean"))
        }
    }
}

@Test func `a request not answered in time is given up, read or post`() async throws {
    let source = Hanging()
    let client = ConsentClient(transport: source.transport, patience: .milliseconds(100), token: { "tok" })
    let began = ContinuousClock.now
    async let posted: Void = client.post(room: nil, state: .idle, reason: nil, kept: nil)
    await #expect(throws: URLError(.timedOut)) { try await client.read() }
    await posted
    let waited = ContinuousClock.now - began
    #expect(waited >= .milliseconds(100))
    #expect(waited < .seconds(15))
    #expect(source.letGo == 2)
}

@Test func `a request is given four seconds and brain people one`() throws {
    var env = Env(notes: URL(fileURLWithPath: "/n"), work: URL(fileURLWithPath: "/w"), me: "robin")
    env.watchURL = "https://consent.example"
    env.tokenFile = "/brain/token"
    env.people = true
    #expect(try source(env, transport: { _ in FakeTransport().transport }).patience == .seconds(4))
    #expect(BrainPeople(env, terminal: FakeTerminal(), spawn: FakePeople().spawn)?.patience == .seconds(1))
}

@Test func `the token is read for every call, and none sends nothing`() async throws {
    let fake = FakeTransport()
    let client = ConsentClient(transport: fake.transport, token: { throw CocoaError(.fileNoSuchFile) })
    await #expect(throws: (any Error).self) { try await client.read() }
    await client.post(room: nil, state: .idle, reason: nil, kept: nil)
    #expect(fake.asked.isEmpty)
}

@Test func `state posts are the contract's bodies`() async throws {
    let room = "abcdefghijklmnopqrst"
    let posts: [(String, String?, State, Reason?, Kept?)] = [
        ("idle", nil, .idle, nil, nil),
        ("recording", room, .recording, nil, nil),
        ("stopped_part", room, .stopped, .guest_declined, .part),
        ("ended_all", room, .stopped, .ended, .all),
    ]
    for (name, room, state, reason, kept) in posts {
        let fake = FakeTransport()
        fake.answer = .success((204, Data()))
        await ConsentClient(transport: fake.transport, token: { "tok" }).post(room: room, state: state, reason: reason, kept: kept)
        let sent = try #require(fake.asked.first)
        #expect(sent.path == "/device/state" && sent.method == "POST")
        #expect(sent.headers["Authorization"] == "Bearer tok")
        #expect(sent.headers["Content-Type"] == "application/json")
        let got = try JSONSerialization.jsonObject(with: try #require(sent.body)) as? NSDictionary
        let want = try JSONSerialization.jsonObject(with: body("state", name)) as? NSDictionary
        #expect(got == want, "\(name)")
    }
}

@Test func `only a read of the call's own room is heeded ahead of the step`() {
    var tracker = recording()
    guard case .success(let other) = reading(2, guests: [seat("z", ok: false)], room: "r2", margin: 20_000),
        case .success(let own) = reading(2, guests: [seat("a"), seat("b", ok: false, here: false)])
    else { return }
    tracker.heed(other, sent: at(2))
    #expect(tracker.watched?.notOk == [])
    #expect(tracker.watched?.margin == 6)
    tracker.heed(own, sent: at(2))
    #expect(tracker.watched?.notOk == ["b"])
}

/// A no that reaches a call a watch left stops that room, and no other call being recorded.
@Test func `a late no about another room leaves the call being recorded alone`() {
    var tracker = recording()
    tracker.declined("r2", vouched: at(1), now: at(1))
    #expect(tracker.poll(2, reading(2)) == .keep)
    #expect(tracker.isStopped("r2") && !tracker.isStopped("r1"))
    // A call that was never recorded is not there to end, so its room is stopped.
    var offered = Tracker()
    _ = offered.poll(0, reading(0))
    offered.declined("r1", vouched: at(3), now: at(3))
    #expect(offered.isStopped("r1") && offered.watched?.halted == nil)
}

/// The Mac slept for half a day with a left call still waiting on the room being recorded.
@Test func `a no about a call that is past ends no recording of its room`() {
    var tracker = recording()
    tracker.declined("r1", vouched: at(0), now: at(12 * 3600))
    #expect(tracker.watched?.halted == nil)
    #expect(tracker.watched?.room == "r1")
    tracker.declined("r1", vouched: at(0), now: at(12 * 3600 - 1))
    #expect(tracker.watched?.halted == .guestDeclined)
}
