import CoreAudio

/// The private device a tap is read through: the tap alone. With the output device in it, a headset's
/// microphone lowers the rate under the format the tap tells, and a second stream arrives that cannot
/// be read, so the other side is written at the wrong speed or not at all.
public func captureDevice(tap: UUID) -> [String: Any] {
    [
        kAudioAggregateDeviceNameKey: "brain meet",
        kAudioAggregateDeviceUIDKey: "nz.omit.brain.meet.\(UUID().uuidString)",
        kAudioAggregateDeviceIsPrivateKey: true,
        kAudioAggregateDeviceTapListKey: [[kAudioSubTapUIDKey: tap.uuidString, kAudioSubTapDriftCompensationKey: true]],
        kAudioAggregateDeviceTapAutoStartKey: true,
    ]
}
