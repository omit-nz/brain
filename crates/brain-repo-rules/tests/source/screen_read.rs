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
];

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
        let text = s.text.replace("::", ".").to_ascii_lowercase();
        for name in READS {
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
