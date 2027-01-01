import AVFoundation
import CoreAudio
import MeetCore

/// Everything this Mac plays, through a Core Audio process tap on a private aggregate device. It
/// needs the System Audio Recording permission; without it macOS delivers silence, not an error.
final class SystemAudio {
    private var tap = AudioObjectID(kAudioObjectUnknown)
    private var aggregate = AudioObjectID(kAudioObjectUnknown)
    private var procedure: AudioDeviceIOProcID?
    private let queue = DispatchQueue(label: "nz.omit.brain.meet.system-audio")

    /// Returns the name of the output the call is heard on.
    func start(into track: TrackWriter) throws -> String {
        let output = try defaultDevice(kAudioHardwarePropertyDefaultOutputDevice)
        let description = CATapDescription(stereoGlobalTapButExcludeProcesses: ownProcessObject().map { [$0] } ?? [])
        description.uuid = UUID()
        description.isPrivate = true
        description.muteBehavior = .unmuted
        try check(AudioHardwareCreateProcessTap(description, &tap), "creating the system audio tap")

        try check(AudioHardwareCreateAggregateDevice(captureDevice(tap: description.uuid) as CFDictionary, &aggregate), "creating the capture device")

        var property = address(kAudioTapPropertyFormat)
        var streamFormat = AudioStreamBasicDescription()
        var size = UInt32(MemoryLayout<AudioStreamBasicDescription>.size)
        try check(AudioObjectGetPropertyData(tap, &property, 0, nil, &size, &streamFormat), "reading the tap's format")
        guard let format = AVAudioFormat(streamDescription: &streamFormat) else {
            throw AudioError(what: "using the tap's format", status: kAudioHardwareUnsupportedOperationError)
        }

        try check(
            AudioDeviceCreateIOProcIDWithBlock(&procedure, aggregate, queue) { _, input, inputTime, _, _ in
                // An empty call holds no sound, which is not the same as sound that cannot be read.
                guard input.pointee.mBuffers.mDataByteSize > 0 else { return }
                guard let buffer = AVAudioPCMBuffer(pcmFormat: format, bufferListNoCopy: input, deallocator: nil) else {
                    track.unusable(hostTime: inputTime.pointee.mHostTime)
                    return
                }
                track.write(buffer, hostTime: inputTime.pointee.mHostTime)
            }, "reading the capture device")
        try check(AudioDeviceStart(aggregate, procedure), "starting the system audio")
        return string(output, kAudioObjectPropertyName) ?? "the default output"
    }

    func stop() {
        if let procedure {
            AudioDeviceStop(aggregate, procedure)
            AudioDeviceDestroyIOProcID(aggregate, procedure)
            self.procedure = nil
        }
        if aggregate != kAudioObjectUnknown {
            AudioHardwareDestroyAggregateDevice(aggregate)
            aggregate = AudioObjectID(kAudioObjectUnknown)
        }
        if tap != kAudioObjectUnknown {
            AudioHardwareDestroyProcessTap(tap)
            tap = AudioObjectID(kAudioObjectUnknown)
        }
        queue.sync {}
    }
}
