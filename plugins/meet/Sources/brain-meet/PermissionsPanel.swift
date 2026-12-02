import AppKit
import AVFoundation
import MeetCore

private let ink = NSColor(red: 0.07, green: 0.07, blue: 0.07, alpha: 1)
private let paper = NSColor(red: 0.957, green: 0.961, blue: 0.941, alpha: 1)
private let amber = NSColor(red: 0.96, green: 0.725, blue: 0.26, alpha: 1)

/// The icon to drag: brain's ring on near-black. Dragging it hands over the recorder's own file, which
/// is what System Settings' list takes.
private final class DragIcon: NSView, NSDraggingSource {
    override var isFlipped: Bool { true }

    override func draw(_ dirtyRect: NSRect) {
        ink.setFill()
        NSBezierPath(roundedRect: bounds, xRadius: 18, yRadius: 18).fill()
        paper.setStroke()
        let ring = NSBezierPath(ovalIn: bounds.insetBy(dx: 20, dy: 20))
        ring.lineWidth = 9
        ring.stroke()
    }

    override func mouseDown(with event: NSEvent) {
        let item = NSDraggingItem(pasteboardWriter: Holder.current.url as NSURL)
        item.setDraggingFrame(bounds, contents: NSImage(size: bounds.size, flipped: true) { _ in self.draw(self.bounds); return true })
        beginDraggingSession(with: [item], event: event, source: self)
    }

    func draggingSession(_ session: NSDraggingSession, sourceOperationMaskFor context: NSDraggingContext) -> NSDragOperation { .copy }
}

private final class FloatingPanel: NSPanel {
    var onKey: ((String) -> Void)?
    override var canBecomeKey: Bool { true }

    override func keyDown(with event: NSEvent) {
        switch event.keyCode {
        case 36, 76: onKey?("return")
        case 53: onKey?("escape")
        default: super.keyDown(with: event)
        }
    }
}

@MainActor private func label(_ size: CGFloat, _ weight: NSFont.Weight, _ alpha: CGFloat = 1) -> NSTextField {
    let field = NSTextField(labelWithString: "")
    field.font = .systemFont(ofSize: size, weight: weight)
    field.textColor = paper.withAlphaComponent(alpha)
    field.maximumNumberOfLines = 0
    field.lineBreakMode = .byWordWrapping
    return field
}

@MainActor private func button(_ title: String, primary: Bool, key: String) -> NSButton {
    let button = NSButton(title: "\(title)  \(key)", target: nil, action: nil)
    button.isBordered = false
    button.wantsLayer = true
    button.layer?.cornerRadius = 7
    button.layer?.borderWidth = 1
    button.layer?.borderColor = paper.withAlphaComponent(primary ? 1 : 0.55).cgColor
    button.layer?.backgroundColor = primary ? paper.cgColor : nil
    button.attributedTitle = NSAttributedString(
        string: "\(title)  \(key)", attributes: [.foregroundColor: primary ? ink : paper, .font: NSFont.systemFont(ofSize: 13, weight: primary ? .semibold : .regular)])
    return button
}

/// One permission's panel: docked beside System Settings, it tests when asked and when the person
/// comes back, and says only what `Panel` says.
@MainActor
private final class PermissionsWindow {
    private var panel: Panel
    private let permission: Permission
    private let window: FloatingPanel
    private let steps = label(13, .medium)
    private let status = label(13, .regular)
    private let ring = CAShapeLayer()
    private let again = button("Check again", primary: true, key: "return")
    private let later = button("Not now", primary: false, key: "esc")
    private let done: () -> Void
    private var finished = false

    init(permission: Permission, alreadyGranted: Bool, done: @escaping () -> Void) {
        self.permission = permission
        self.done = done
        panel = Panel(permission: permission, alreadyGranted: alreadyGranted, holder: Holder.current.name)
        window = FloatingPanel(
            contentRect: NSRect(x: 0, y: 0, width: 296, height: 256), styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        window.level = .floating
        window.isOpaque = false
        window.backgroundColor = .clear
        window.hasShadow = true
        window.onKey = { [weak self] key in key == "return" ? self?.primary() : self?.close() }
        build()
        render()
    }

    private func build() {
        let content = NSView(frame: window.contentRect(forFrameRect: window.frame))
        content.wantsLayer = true
        content.layer?.backgroundColor = ink.cgColor
        content.layer?.cornerRadius = 14
        window.contentView = content

        let heading = label(15, .semibold)
        heading.stringValue = "Let \(Holder.current.name) hear your calls"
        heading.frame = NSRect(x: 18, y: 256 - 36, width: 260, height: 20)

        let icon = DragIcon(frame: NSRect(x: 28, y: 256 - 142, width: 80, height: 80))
        icon.wantsLayer = true
        icon.layer?.shadowOpacity = 0.6
        icon.layer?.shadowRadius = 6
        icon.layer?.shadowOffset = CGSize(width: 0, height: -6)

        ring.frame = NSRect(x: 10, y: 256 - 160, width: 116, height: 116)
        ring.path = CGPath(ellipseIn: CGRect(x: 4, y: 4, width: 108, height: 108), transform: nil)
        ring.fillColor = nil
        ring.lineWidth = 2
        ring.lineCap = .round
        content.layer?.addSublayer(ring)

        steps.frame = NSRect(x: 134, y: 256 - 130, width: 148, height: 76)
        let find = NSButton(title: "Show \(Holder.current.name) in Finder", target: self, action: #selector(reveal))
        find.isBordered = false
        find.attributedTitle = NSAttributedString(
            string: "Show \(Holder.current.name) in Finder",
            attributes: [.foregroundColor: paper, .font: NSFont.systemFont(ofSize: 12), .underlineStyle: NSUnderlineStyle.single.rawValue])
        find.frame = NSRect(x: 130, y: 256 - 150, width: 150, height: 18)
        status.frame = NSRect(x: 18, y: 256 - 214, width: 262, height: 40)

        again.frame = NSRect(x: 296 - 12 - 126, y: 8, width: 126, height: 30)
        later.frame = NSRect(x: 296 - 12 - 126 - 8 - 96, y: 8, width: 96, height: 30)
        again.target = self
        again.action = #selector(primary)
        later.target = self
        later.action = #selector(close)
        for view in [heading, icon, steps, find, status, again, later] { content.addSubview(view) }
        let rule = NSBox(frame: NSRect(x: 0, y: 46, width: 296, height: 1))
        rule.boxType = .separator
        content.addSubview(rule)
    }

    private func render() {
        steps.stringValue = panel.steps.enumerated().map { "\($0.offset + 1)  \($0.element)" }.joined(separator: "\n\n")
        steps.alphaValue = panel.state == .heard ? 0.55 : 1
        status.stringValue = panel.status
        again.isEnabled = panel.canCheck
        again.alphaValue = panel.canCheck ? 1 : 0.45
        let closed = panel.state == .heard || panel.state == .alreadyOn
        ring.strokeColor = (panel.state == .notHeard ? amber : paper).cgColor
        ring.strokeStart = 0
        ring.strokeEnd = closed ? 1 : (panel.state == .notHeard ? 0.62 : 0.82)
        ring.lineWidth = closed ? 3.5 : 2
        // The gap faces the Settings list, to the left; a closed ring has none.
        ring.setAffineTransform(CGAffineTransform(rotationAngle: closed ? 0 : .pi * 1.17))
        ring.removeAllAnimations()
        if panel.state == .playing && !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion {
            let spin = CABasicAnimation(keyPath: "transform.rotation.z")
            spin.fromValue = 0
            spin.toValue = Double.pi * 2
            spin.duration = 1.2
            spin.repeatCount = .infinity
            ring.add(spin, forKey: "spin")
        }
        if panel.closesItself { DispatchQueue.main.asyncAfter(deadline: .now() + 1.5) { [weak self] in self?.close() } }
    }

    func show() {
        window.setFrame(window.frame, display: false)
        dock()
        window.makeKeyAndOrderFront(nil)
        if panel.state == .alreadyOn { return }
        NSWorkspace.shared.open(permission.pane)
        Timer.scheduledTimer(withTimeInterval: 0.25, repeats: true) { [weak self] _ in MainActor.assumeIsolated { self?.dock() } }
        NSWorkspace.shared.notificationCenter.addObserver(forName: NSWorkspace.didDeactivateApplicationNotification, object: nil, queue: .main) { [weak self] note in
            let app = note.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication
            if app?.bundleIdentifier == "com.apple.systempreferences" { MainActor.assumeIsolated { self?.primary() } }
        }
    }

    /// Beside the System Settings window, wherever it is; to the screen's right edge until it opens.
    private func dock() {
        let screen = NSScreen.main?.frame ?? .zero
        var origin = CGPoint(x: screen.maxX - 296 - 24, y: screen.midY)
        let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]] ?? []
        if let settings = windows.first(where: { ($0[kCGWindowOwnerName as String] as? String) == "System Settings" && ($0[kCGWindowLayer as String] as? Int) == 0 }),
            let bounds = (settings[kCGWindowBounds as String] as? NSDictionary).flatMap({ CGRect(dictionaryRepresentation: $0 as CFDictionary) })
        {
            origin = CGPoint(x: min(bounds.maxX + 12, screen.maxX - 296), y: screen.height - bounds.minY - 256)
        }
        window.setFrameOrigin(origin)
    }

    @objc private func primary() {
        if panel.state == .heard || panel.state == .alreadyOn { return close() }
        guard !finished, panel.begin(at: Date()) else { return }
        render()
        Task { @MainActor in
            let verdict = await self.test()
            self.panel.finish(verdict)
            self.render()
        }
    }

    private func test() async -> Verdict {
        if permission == .systemAudio {
            return await testSystemAudio(capture: MacCapture(), outputAudible: outputIsAudible, playSound: playSound)
        }
        if AVCaptureDevice.authorizationStatus(for: .audio) == .notDetermined { _ = await AVCaptureDevice.requestAccess(for: .audio) }
        return AVCaptureDevice.authorizationStatus(for: .audio) == .authorized ? .granted : .notHeard
    }

    @objc private func reveal() {
        NSWorkspace.shared.activateFileViewerSelecting([Holder.current.url])
    }

    @objc private func close() {
        guard !finished else { return }
        finished = true
        window.orderOut(nil)
        done()
    }
}

/// `brain-meet permissions`: one panel for each permission that is not working, microphone first.
@MainActor
func runPermissionsPanel() {
    let app = NSApplication.shared
    app.setActivationPolicy(.accessory)
    var queue = Permission.allCases
    var current: PermissionsWindow?
    func next() {
        guard !queue.isEmpty else { return app.terminate(nil) }
        let permission = queue.removeFirst()
        Task { @MainActor in
            let granted = permission == .microphone
                ? AVCaptureDevice.authorizationStatus(for: .audio) == .authorized
                : await testSystemAudio(capture: MacCapture(), outputAudible: outputIsAudible, playSound: playSound) == .granted
            current = PermissionsWindow(permission: permission, alreadyGranted: granted, done: next)
            current?.show()
        }
    }
    next()
    app.run()
}
