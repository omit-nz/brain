import AppKit
import Darwin

/// The app macOS charges the microphone and system audio to for this run: brain's own app when this
/// is its bundle's program, otherwise the nearest app above this process (the terminal brain runs in),
/// then the app that launched this shell. With none found the name is "your terminal" and there is no
/// file to offer: a grant given to one app does nothing for another.
struct Holder {
    let name: String
    let url: URL?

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
        // A shell that outlived its terminal (tmux, screen, ssh) hangs off launchd; LaunchServices left its app in the environment.
        if let id = ProcessInfo.processInfo.environment["__CFBundleIdentifier"], let url = NSWorkspace.shared.urlForApplication(withBundleIdentifier: id) {
            return Holder(name: FileManager.default.displayName(atPath: url.path).replacingOccurrences(of: ".app", with: ""), url: url)
        }
        return Holder(name: "your terminal", url: nil)
    }()
}
