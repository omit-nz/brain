import CoreAudio
import Foundation

/// Whether the Mac's output would play a sound now. A device that reports neither a mute nor a volume
/// counts as audible, so only a known mute or zero volume says "sound off".
func outputIsAudible() -> Bool {
    guard let device = try? defaultDevice(kAudioHardwarePropertyDefaultOutputDevice) else { return true }
    func value(_ selector: AudioObjectPropertySelector) -> UInt32? {
        var property = AudioObjectPropertyAddress(mSelector: selector, mScope: kAudioDevicePropertyScopeOutput, mElement: kAudioObjectPropertyElementMain)
        guard AudioObjectHasProperty(device, &property) else { return nil }
        if selector == kAudioDevicePropertyVolumeScalar {
            var volume = Float32(0)
            var size = UInt32(MemoryLayout<Float32>.size)
            guard AudioObjectGetPropertyData(device, &property, 0, nil, &size, &volume) == noErr else { return nil }
            return volume > 0 ? 1 : 0
        }
        var flag = UInt32(0)
        var size = UInt32(MemoryLayout<UInt32>.size)
        return AudioObjectGetPropertyData(device, &property, 0, nil, &size, &flag) == noErr ? flag : nil
    }
    return value(kAudioDevicePropertyMute) != 1 && value(kAudioDevicePropertyVolumeScalar) != 0
}
