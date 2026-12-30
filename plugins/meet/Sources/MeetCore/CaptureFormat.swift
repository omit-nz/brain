import CoreAudioTypes

/// The format of what a capture device delivers for a tap: the tap's, at the device's rate. A headset
/// lowers that rate when its microphone goes on, and the tap can still tell the old one.
public func captureFormat(tap: AudioStreamBasicDescription, deviceRate: Float64) -> AudioStreamBasicDescription {
    var format = tap
    format.mSampleRate = deviceRate
    return format
}
