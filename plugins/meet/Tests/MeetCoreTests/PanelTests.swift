import Foundation
import Testing

@testable import MeetCore

private let t0 = Date(timeIntervalSince1970: 1_796_000_000)

@Test func aSecondCheckWithinFiveSecondsWaits() {
    var panel = Panel(permission: .systemAudio, alreadyGranted: false, holder: "brain")
    let first = panel.begin(at: t0)
    #expect(first)
    panel.finish(.notHeard)
    let again = panel.begin(at: t0 + 4.9)
    #expect(!again)
    #expect(panel.state == .notHeard)
}

@Test func aCheckAfterFiveSecondsRuns() {
    var panel = Panel(permission: .systemAudio, alreadyGranted: false, holder: "brain")
    _ = panel.begin(at: t0)
    panel.finish(.notHeard)
    let ran = panel.begin(at: t0 + 5)
    #expect(ran)
    #expect(panel.state == .playing)
}

@Test func playingDisablesCheckAgain() {
    var panel = Panel(permission: .systemAudio, alreadyGranted: false, holder: "brain")
    #expect(panel.canCheck)
    _ = panel.begin(at: t0)
    #expect(!panel.canCheck)
    let ran = panel.begin(at: t0 + 60)
    #expect(!ran)
}

@Test func anAlreadyGrantedPanelClosesItself() {
    let panel = Panel(permission: .systemAudio, alreadyGranted: true, holder: "brain")
    #expect(panel.state == .alreadyOn)
    #expect(panel.closesItself)
}

@Test func aHeardPanelWaitsForDone() {
    var panel = Panel(permission: .systemAudio, alreadyGranted: false, holder: "brain")
    _ = panel.begin(at: t0)
    panel.finish(.granted)
    #expect(panel.state == .heard)
    #expect(!panel.closesItself)
}

@Test func notHeardAndSoundOffHaveDifferentWords() {
    var heard = Panel(permission: .systemAudio, alreadyGranted: false, holder: "brain")
    _ = heard.begin(at: t0)
    heard.finish(.notHeard)
    var muted = Panel(permission: .systemAudio, alreadyGranted: false, holder: "brain")
    _ = muted.begin(at: t0)
    muted.finish(.soundOff)
    #expect(heard.status != muted.status)
    #expect(muted.status.contains("sound is off"))
}

@Test func theMicrophoneHasOnlyTheSwitchStep() {
    #expect(Panel(permission: .microphone, alreadyGranted: false, holder: "brain").steps == ["Switch it on"])
    #expect(Panel(permission: .systemAudio, alreadyGranted: false, holder: "brain").steps.count == 2)
}

@Test func statusWordsAreTheSpecsExactly() {
    var panel = Panel(permission: .systemAudio, alreadyGranted: false, holder: "brain")
    #expect(panel.status == "Listening for a test tone")
    _ = panel.begin(at: t0)
    #expect(panel.status == "Playing a short tone")
    panel.finish(.notHeard)
    #expect(panel.status == "No tone yet. Check brain is switched on and your sound is up.")
    _ = panel.begin(at: t0 + 6)
    panel.finish(.soundOff)
    #expect(panel.status == "Your sound is off. Turn it up and the check will run again.")
    _ = panel.begin(at: t0 + 12)
    panel.finish(.granted)
    #expect(panel.status == "")
    #expect(Panel(permission: .systemAudio, alreadyGranted: true, holder: "brain").status == "Nothing to do. brain can already hear your calls.")
}

@Test func aCheckThatCouldNotRunSaysSoAndAllowsAnother() {
    var panel = Panel(permission: .systemAudio, alreadyGranted: false, holder: "brain")
    _ = panel.begin(at: t0)
    panel.finish(.couldNotTest)
    #expect(panel.status == "The check could not run. Check again in a moment.")
    #expect(panel.canCheck)
}

@Test func theMicrophonePanelNeverTalksOfATone() {
    var panel = Panel(permission: .microphone, alreadyGranted: false, holder: "Rex")
    #expect(!panel.status.lowercased().contains("tone"))
    _ = panel.begin(at: t0)
    #expect(!panel.status.lowercased().contains("tone"))
    panel.finish(.notHeard)
    #expect(panel.status == "Not on yet. Check Microphone is switched on for Rex.")
}
