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
    }
    out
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
