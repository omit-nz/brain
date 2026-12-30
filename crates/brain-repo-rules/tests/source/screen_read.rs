//! Screen capture keeps a window's metadata only: nothing under it reads text or pixels.

use super::{Source, repo_sources, src};

const DIRS: &[&str] = &[
    "crates/brain-platform/src/screen/",
    "crates/brain-screen/src/",
];

/// What a read of a window's text or pixels would have to name.
const READS: &[&str] = &[
    "window_text",
    "ocr_window",
    "kAXValueAttribute",
    "TextPattern",
    "TextPattern2",
    "IUIAutomationTextPattern",
    "IUIAutomationTextPattern2",
    "UIA_TextPatternId",
    "UIA_TextPattern2Id",
    "get_text",
    "get_text_at_offset",
    "get_string_at_offset",
    "SCScreenshotManager",
    "CGWindowListCreateImage",
    "Windows.Graphics.Capture",
    "GraphicsCaptureItem",
    "IGraphicsCaptureItemInterop",
    "BitBlt",
    "StretchBlt",
    "GetDIBits",
    "PrintWindow",
    // Linux: the accessibility tree's text, an X11 window's pixels, and a Wayland desktop's
    // screenshot and screen cast doors.
    "TextProxy",
    "TextProxyBlocking",
    "org.a11y.atspi.Text",
    "get_image",
    "shm_get_image",
    "GetImage",
    "XGetImage",
    "xcb_get_image",
    "name_window_pixmap",
    // X11 beyond the base's: Xlib's and libxcb's other image reads, the composite pixmap by
    // its Xlib name, and x11rb's image helper (`x11rb::image`, here as the scan spells a path),
    // whose `Image::get` reads a window's pixels.
    "XShmGetImage",
    "XGetSubImage",
    "xcb_shm_get_image",
    "XCompositeNameWindowPixmap",
    "x11rb.image",
    "org.freedesktop.portal.Screenshot",
    "org.freedesktop.portal.ScreenCast",
    "org.gnome.Shell.Screenshot",
    "org.gnome.Mutter.ScreenCast",
    "org.kde.KWin.ScreenShot2",
    "zwlr_screencopy_manager_v1",
    "ext_image_copy_capture_manager_v1",
    // Wayland, beyond the doors above: GNOME Shell's own recorder, KWin's first screenshot
    // door, wlroots' frame export, and a PipeWire stream a screen cast hands out.
    "org.gnome.Shell.Screencast",
    "org.kde.kwin.Screenshot",
    "zwlr_export_dmabuf_manager_v1",
    "pipewiresrc",
    "pw_stream_connect",
    // macOS: a window's or display's pixels by ScreenCaptureKit or Quartz, the accessibility
    // tree's text under the names the probe writes itself, and Vision's text reading.
    "SCStream",
    "SCContentFilter",
    "CGDisplayCreateImage",
    "kAXSelectedTextAttribute",
    "AXValue",
    "AXSelectedText",
    "AXStringForRange",
    "AXAttributedStringForRange",
    "VNRecognizeTextRequest",
    "CGDisplayCreateImageForRect",
    "CGWindowListCreateImageFromArray",
    "CGDisplayStream",
    "CGDisplayStreamCreate",
    "screencapture",
    "kAXStringForRangeParameterizedAttribute",
    "kAXAttributedStringForRangeParameterizedAttribute",
    // WebKit's text reads, by its own markers.
    "AXStringForTextMarkerRange",
    "AXAttributedStringForTextMarkerRange",
    // The ways to send another app an Apple event, by which it hands over its text, that need
    // no `osascript`.
    "NSAppleScript",
    "NSUserAppleScriptTask",
    "SBApplication",
];

/// The one file that may run AppleScript. What it asks is pinned by
/// `applescript_is_asked_for_an_address_and_a_mode_alone`.
const ASKER: &str = "crates/brain-platform/src/screen/mac/browser.rs";

/// What no other screen code may name: the program that runs AppleScript, and a script that
/// speaks to an app.
const APPLESCRIPT: &[&str] = &["osascript", "tell application"];

/// What the platform's screen code must not name either:
/// AppleScript runs a page's own script by `javascript`, and a page's script reads its text;
/// `text of` and `source of` a document are a Safari page's text and markup. `brain-screen`
/// names `javascript:` addresses to drop them, so that word is free there.
const PLATFORM_READS: &[&str] = &["javascript", "text of", "source of"];

/// Whether `text` holds `name` as a whole identifier, not as part of a longer one.
fn names(text: &str, name: &str) -> bool {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(name)
        .any(|(at, _)| !text[..at].ends_with(ident) && !text[at + name.len()..].starts_with(ident))
}

fn screen_reads(sources: &[Source]) -> Vec<String> {
    let mut out = Vec::new();
    for s in sources {
        if !DIRS.iter().any(|d| s.path.starts_with(d)) {
            continue;
        }
        // The `windows` crate spells a namespace in lower case and with `::`.
        // The probe holds the asker by its type, `Osascript`, which is not the program. After a
        // slash it is the program's path, which macOS finds however it is capitalised.
        let text = s.text.replace("::", ".");
        let text = text
            .replace("/Osascript", "/osascript")
            .replace("Osascript", "Asker");
        let text = text.to_ascii_lowercase();
        let platform = s.path.starts_with(DIRS[0]).then_some(PLATFORM_READS);
        let script = (s.path != ASKER).then_some(APPLESCRIPT);
        let own = platform.into_iter().chain(script).flatten();
        for name in READS.iter().chain(own) {
            if names(&text, &name.to_ascii_lowercase()) {
                out.push(format!("{}: {name}", s.path));
            }
        }
        if x11rb_image_in_braces(&text) {
            out.push(format!("{}: x11rb.{{image}}", s.path));
        }
    }
    out
}

/// Whether `text` takes x11rb's image module in a brace group, `x11rb.{image.Image, ..}`,
/// which the path `x11rb.image` does not match: an item of the group that starts with it.
fn x11rb_image_in_braces(text: &str) -> bool {
    text.match_indices("x11rb.{").any(|(at, open)| {
        let group = &text[at + open.len()..];
        let (mut depth, mut item) = (0, String::new());
        for c in group.chars() {
            match c {
                '{' => depth += 1,
                '}' if depth == 0 => return starts_image(&item),
                '}' => depth -= 1,
                ',' if depth == 0 => {
                    if starts_image(&item) {
                        return true;
                    }
                    item.clear();
                    continue;
                }
                _ => {}
            }
            item.push(c);
        }
        starts_image(&item)
    })
}

fn starts_image(item: &str) -> bool {
    let item = item.trim_start();
    item.strip_prefix("image")
        .is_some_and(|rest| !rest.starts_with(|c: char| c.is_alphanumeric() || c == '_'))
}

#[test]
fn no_screen_code_reads_text_or_pixels() {
    let sources = repo_sources();
    assert!(sources.iter().any(|s| s.path.starts_with(DIRS[0])));
    assert_eq!(screen_reads(&sources), Vec::<String>::new());

    for dir in DIRS {
        for name in READS {
            let planted = src("any", &format!("{dir}planted.rs"), &format!("x({name});"));
            assert_eq!(screen_reads(&[planted]).len(), 1, "{dir} {name}");
        }
    }
    for name in PLATFORM_READS {
        let planted = src(
            "any",
            &format!("{}planted.rs", DIRS[0]),
            &format!("x({name});"),
        );
        assert_eq!(screen_reads(&[planted]).len(), 1, "{name}");
    }
    for harmless in [
        "ContextPattern",
        "widget_text",
        "budget_text()",
        "get_texture",
    ] {
        let planted = src("any", &format!("{}planted.rs", DIRS[0]), harmless);
        assert_eq!(screen_reads(&[planted]), Vec::<String>::new(), "{harmless}");
    }
    let path = src(
        "brain-platform",
        "crates/brain-platform/src/screen/a.rs",
        "use windows::Graphics::Capture::Session;",
    );
    assert_eq!(screen_reads(&[path]).len(), 1);
}

#[test]
fn windows_pixel_reads_are_refused() {
    let dir = "crates/brain-platform/src/screen/windows/";
    for (name, line) in [
        (
            "BitBlt",
            "unsafe { BitBlt(dc, 0, 0, w, h, screen, 0, 0, SRCCOPY) };",
        ),
        (
            "StretchBlt",
            "use windows_sys::Win32::Graphics::Gdi::StretchBlt;",
        ),
        (
            "GetDIBits",
            "let rows = unsafe { Gdi::GetDIBits(dc, bitmap, 0, h, bits, info, 0) };",
        ),
        (
            "PrintWindow",
            "unsafe { PrintWindow(hwnd, dc, PW_RENDERFULLCONTENT) };",
        ),
    ] {
        let planted = src("brain-platform", &format!("{dir}planted.rs"), line);
        assert_eq!(
            screen_reads(&[planted]),
            [format!("{dir}planted.rs: {name}")],
            "{name}"
        );
    }
    for harmless in ["PrintWindowTitle", "bitblt_count", "GetDIBitsLater"] {
        let planted = src("brain-platform", &format!("{dir}planted.rs"), harmless);
        assert_eq!(screen_reads(&[planted]), Vec::<String>::new(), "{harmless}");
    }
}

#[test]
fn linux_reads_of_text_or_pixels_are_caught() {
    for line in [
        "let text = TextProxyBlocking::builder(&bus).path(p)?.build()?;",
        "use atspi::proxy::text::TextProxy;",
        "bus.call_method(app, path, Some(\"org.a11y.atspi.Text\"), \"GetText\", &(0, -1))",
        "let reply = x11rb::protocol::xproto::get_image(&conn, ImageFormat::Z_PIXMAP, w, 0, 0, 9, 9, !0)?;",
        "conn.shm_get_image(w, 0, 0, 9, 9, !0, 2, seg, 0)?;",
        "let pixmap = conn.name_window_pixmap(w, p)?;",
        "proxy(\"org.freedesktop.portal.Desktop\", \"org.freedesktop.portal.Screenshot\")",
        "const CAST: &str = \"org.freedesktop.portal.ScreenCast\";",
        "Some(\"org.gnome.Shell.Screenshot\")",
        "interface = \"org.gnome.Mutter.ScreenCast\"",
        "\"org.kde.KWin.ScreenShot2\"",
        "globals.bind::<zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1, _, _>(&qh, 1..=3, ())",
        "ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1",
    ] {
        let planted = src(
            "brain-platform",
            "crates/brain-platform/src/screen/linux/x.rs",
            line,
        );
        assert!(!screen_reads(&[planted]).is_empty(), "{line}");
    }
    for harmless in [
        "let title = window.name()?;",
        "AccessibleProxyBlocking::builder(&bus)",
        "org.a11y.atspi.Accessible",
        "get_image_size()",
        "Role::PasswordText",
    ] {
        let planted = src(
            "brain-platform",
            "crates/brain-platform/src/screen/linux/x.rs",
            harmless,
        );
        assert_eq!(screen_reads(&[planted]), Vec::<String>::new(), "{harmless}");
    }
}

#[test]
fn x11_reads_of_pixels_are_caught() {
    for line in [
        "XShmGetImage(dpy, root, image, 0, 0, AllPlanes);",
        "XGetSubImage(dpy, w, 0, 0, 9, 9, AllPlanes, ZPixmap, dest, 0, 0);",
        "let cookie = xcb_shm_get_image(c, w, 0, 0, 9, 9, !0, 2, seg, 0);",
        "Pixmap p = XCompositeNameWindowPixmap(dpy, w);",
        "let (image, _) = x11rb::image::Image::get(&conn, w, 0, 0, 9, 9)?;",
        "use x11rb::image::{Image, PixelLayout};",
        "use x11rb::{image::Image, connection::Connection};",
        "use x11rb::{connection::Connection, image::{Image, PixelLayout}};",
        "use x11rb::{\n    connection::Connection,\n    image::Image,\n};",
        "use x11rb::{self, image};",
    ] {
        let planted = src(
            "brain-platform",
            "crates/brain-platform/src/screen/linux/x11.rs",
            line,
        );
        assert!(!screen_reads(&[planted]).is_empty(), "{line}");
    }
    for harmless in [
        "use x11rb::properties::WmClass;",
        "conn.screensaver_query_info(root)",
        "let images = x11rb_images();",
        "use x11rb::{connection::Connection, properties::WmClass};",
        "use x11rb::{protocol::{xproto, screensaver}, images_seen};",
    ] {
        let planted = src(
            "brain-platform",
            "crates/brain-platform/src/screen/linux/x11.rs",
            harmless,
        );
        assert_eq!(screen_reads(&[planted]), Vec::<String>::new(), "{harmless}");
    }
}

#[test]
fn wayland_reads_of_pixels_are_caught() {
    for line in [
        "Some(\"org.gnome.Shell.Screencast\"), \"Screencast\", &(file, options)",
        "const KWIN: &str = \"org.kde.kwin.Screenshot\";",
        "globals.bind::<zwlr_export_dmabuf_manager_v1::ZwlrExportDmabufManagerV1, _, _>(&qh, 1..=1, ())",
        "Command::new(\"gst-launch-1.0\").args([\"pipewiresrc\", &format!(\"path={node}\")])",
        "unsafe { pw_stream_connect(stream, SPA_DIRECTION_INPUT, node, flags, params, 1) }",
    ] {
        let planted = src(
            "brain-platform",
            "crates/brain-platform/src/screen/linux/wayland.rs",
            line,
        );
        assert!(!screen_reads(&[planted]).is_empty(), "{line}");
    }
    for harmless in [
        "Some(\"org.gnome.Mutter.IdleMonitor\"), \"GetIdletime\"",
        "\"org.gnome.Shell\", \"OverviewActive\"",
        "let id = desktop_id(line)?;",
    ] {
        let planted = src(
            "brain-platform",
            "crates/brain-platform/src/screen/linux/wayland.rs",
            harmless,
        );
        assert_eq!(screen_reads(&[planted]), Vec::<String>::new(), "{harmless}");
    }
}

#[test]
fn mac_reads_of_text_or_pixels_are_caught() {
    for line in [
        "let stream = unsafe { SCStream::initWithFilter_configuration_delegate(alloc, &f, &c, None) };",
        "let filter = SCContentFilter::initWithDesktopIndependentWindow(alloc, &window);",
        "let image = CGDisplayCreateImage(display);",
        "let name = CFString::from_static_str(kAXSelectedTextAttribute);",
        "const VALUE: &str = \"AXValue\";",
        "self.mac.attribute(&field, \"AXSelectedText\")",
        "copy_parameterized_attribute_value(&CFString::from_str(\"AXStringForRange\"), range, out)",
        "\"AXAttributedStringForRange\"",
        "let request = VNRecognizeTextRequest::new();",
        "let image = CGDisplayCreateImageForRect(display, rect);",
        "let image = CGWindowListCreateImageFromArray(bounds, &windows, options);",
        "let stream: CGDisplayStream = make();",
        "let stream = CGDisplayStreamCreate(display, w, h, format, None, handler);",
        "Command::new(\"/usr/sbin/screencapture\").arg(\"-x\")",
        "let name = CFString::from_static_str(kAXStringForRangeParameterizedAttribute);",
        "let name = CFString::from_static_str(kAXAttributedStringForRangeParameterizedAttribute);",
        "self.ask(id, \"execute front window's active tab javascript \\\"document.title\\\"\")",
        "tell(\"com.apple.Safari\", \"get text of front document\")",
        "tell(\"com.apple.Safari\", \"get source of front document\")",
        "copy_parameterized_attribute_value(\"AXStringForTextMarkerRange\", range, out)",
        "copy_parameterized_attribute_value(\"AXAttributedStringForTextMarkerRange\", range, out)",
    ] {
        let planted = src(
            "brain-platform",
            "crates/brain-platform/src/screen/mac/x.rs",
            line,
        );
        assert!(!screen_reads(&[planted]).is_empty(), "{line}");
    }
    for harmless in [
        "pub const ROLE: &str = \"AXRole\";",
        "pub const SECURE_TEXT_FIELD: &str = \"AXSecureTextField\";",
        "const DOCUMENT: &str = \"AXDocument\";",
        "AXValueGetType(value)",
        "copy_attribute_value(&name, out)",
        "CGWindowListCopyWindowInfo(options, kCGNullWindowID)",
        "SCStreamConfiguration",
    ] {
        let planted = src(
            "brain-platform",
            "crates/brain-platform/src/screen/mac/x.rs",
            harmless,
        );
        assert_eq!(screen_reads(&[planted]), Vec::<String>::new(), "{harmless}");
    }
}

#[test]
fn a_javascript_address_is_named_freely_outside_the_platform() {
    // The redaction drops a `javascript:` address by its scheme, and runs no script.
    let scrub = src(
        "brain-screen",
        "crates/brain-screen/src/scrub/url.rs",
        "for scheme in [\"data:\", \"javascript:\"] {",
    );
    assert_eq!(screen_reads(&[scrub]), Vec::<String>::new());
    // The platform's screen code speaks AppleScript, where the word runs a page's script.
    let platform = src(
        "brain-platform",
        "crates/brain-platform/src/screen/mac/x.rs",
        "for scheme in [\"data:\", \"javascript:\"] {",
    );
    assert_eq!(screen_reads(&[platform]).len(), 1);
}

#[test]
fn brain_screen_runs_no_applescript() {
    let path = "crates/brain-screen/src/capture.rs";
    for (name, line) in [
        (
            "osascript",
            r#"Command::new("osascript").args(["-e", "tell front window's active tab to execute javascript \"document.body.innerText\""])"#,
        ),
        (
            "NSAppleScript",
            "let script = NSAppleScript::initWithSource(NSAppleScript::alloc(), &said);",
        ),
        (
            "SBApplication",
            "let app = SBApplication::applicationWithBundleIdentifier(id);",
        ),
        (
            "NSUserAppleScriptTask",
            "let task = NSUserAppleScriptTask::initWithURL_error(alloc, &url);",
        ),
    ] {
        let planted = src("brain-screen", path, line);
        assert_eq!(screen_reads(&[planted]), [format!("{path}: {name}")]);
    }
}

#[test]
fn only_one_file_runs_applescript() {
    let every_app = "tell application \\\"System Events\\\" to get value of every text area";
    for (name, line) in [
        ("osascript", "const SYSTEM: &str = \"/usr/bin/osascript\";"),
        ("osascript", "Command::new(\"/usr/bin/Osascript\")"),
        ("tell application", every_app),
        (
            "tell application",
            "Tell Application id \\\"com.example.Mail\\\"",
        ),
    ] {
        for path in [
            "crates/brain-platform/src/screen/mac/mod.rs",
            "crates/brain-screen/src/capture.rs",
        ] {
            let planted = src("any", path, line);
            assert_eq!(screen_reads(&[planted]), [format!("{path}: {name}")]);
        }
        let planted = src("brain-platform", ASKER, line);
        assert_eq!(screen_reads(&[planted]), Vec::<String>::new());
    }
    // The probe names the asker's type.
    let path = "crates/brain-platform/src/screen/mac/mod.rs";
    let held = src("brain-platform", path, "script: Osascript,");
    assert_eq!(screen_reads(&[held]), Vec::<String>::new());
}

/// What each call of `name` in `text` is given, up to its first closing bracket, on one line.
fn given(text: &str, name: &str) -> Vec<String> {
    text.split(name)
        .skip(1)
        .map(|rest| rest[..rest.find(')').unwrap_or(rest.len())].trim())
        .map(|args| args.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect()
}

#[test]
fn applescript_is_asked_for_an_address_and_a_mode_alone() {
    let sources = repo_sources();
    let asker = sources.iter().find(|s| s.path == ASKER).unwrap();
    // The first is `ask` itself.
    let asked = [
        "&self, bundle_id: &str, what: &str",
        "bundle_id, \"URL of active tab of front window\"",
        "bundle_id, \"mode of front window\"",
    ];
    let mut found = given(&asker.text, "ask(");
    found.sort();
    assert_eq!(found, asked);
    // Nothing else is run, and the script is built from these two. That it is sent as built,
    // with nothing added, is held by the probe's test `an_ask_sends_exactly_its_one_line`.
    assert_eq!(given(&asker.text, "Command::new("), ["&self.program"]);
    assert_eq!(given(&asker.text, ".args("), ["[\"-e\", &script]"]);
    assert_eq!(given(&asker.text, ".arg("), Vec::<String>::new());
    assert_eq!(
        given(&asker.text, "format!("),
        [
            "\"application id \\\"{bundle_id}\\\"\"",
            "\"if {app} is running then tell {app} to get {what}\"",
        ]
    );

    // A string wrapped onto its own line is still read.
    let wrapped = "self.ask(\n    bundle_id,\n    \"properties of front document\",\n)";
    let read = ["bundle_id, \"properties of front document\","];
    assert_eq!(given(wrapped, "ask("), read);
}
