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
    "get_text",
    "SCScreenshotManager",
    "CGWindowListCreateImage",
    "Windows.Graphics.Capture",
    "GraphicsCaptureItem",
];

fn screen_reads(sources: &[Source]) -> Vec<String> {
    let mut out = Vec::new();
    for s in sources {
        if !DIRS.iter().any(|d| s.path.starts_with(d)) {
            continue;
        }
        // The `windows` crate spells a namespace in lower case and with `::`.
        let text = s.text.replace("::", ".").to_ascii_lowercase();
        for name in READS {
            if text.contains(&name.to_ascii_lowercase()) {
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
    let path = src(
        "brain-platform",
        "crates/brain-platform/src/screen/a.rs",
        "use windows::Graphics::Capture::Session;",
    );
    assert_eq!(screen_reads(&[path]).len(), 1);
}
