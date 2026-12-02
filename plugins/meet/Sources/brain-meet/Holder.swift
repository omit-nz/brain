import AppKit
import Darwin

/// The app macOS charges the microphone and system audio to for this run: brain's own app when this
/// is its bundle's program, otherwise the nearest app above this process, which is the terminal brain
/// runs in. A grant given to one app does nothing for another.
struct Holder {
    let name: String
    let url: URL

    static let current: Holder = {
        if Bundle.main.bundleURL.pathExtension == "app" { return Holder(name: "brain", url: Bundle.main.bundleURL) }
        var pid = getppid()
        for _ in 0..<12 where pid > 1 {
            if let app = NSRunningApplication(processIdentifier: pid), app.activationPolicy == .regular, let url = app.bundleURL {
                return Holder(name: app.localizedName ?? url.deletingPathExtension().lastPathComponent, url: url)
            }
            var info = proc_bsdinfo()
            guard proc_pidinfo(pid, PROC_PIDTBSDINFO, 0, &info, Int32(MemoryLayout<proc_bsdinfo>.size)) > 0 else { break }
            pid = pid_t(info.pbi_ppid)
        }
        return Holder(name: "brain", url: Bundle.main.bundleURL)
    }()
}
