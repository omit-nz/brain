//! The screen store has one door: `crates/brain-screen/src/store.rs` alone names its file, so
//! every open of it is keyed, and a delete there reaches every row.

use super::{FILES_RS, Source, repo_sources, src};

const STORE_RS: &str = "crates/brain-screen/src/store.rs";

/// Whether `text` holds `name` as a whole identifier, not as part of a longer one.
fn names(text: &str, name: &str) -> bool {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(name)
        .any(|(at, _)| !text[..at].ends_with(ident) && !text[at + name.len()..].starts_with(ident))
}

fn screen_store_doors(sources: &[Source]) -> Vec<String> {
    sources
        .iter()
        .filter(|s| s.path != STORE_RS && s.path != FILES_RS)
        .filter(|s| names(&s.text, "SCREEN") || s.text.contains("screen.db"))
        .map(|s| format!("{}: names the screen store outside {STORE_RS}", s.path))
        .collect()
}

#[test]
fn screen_store_has_one_door() {
    let sources = repo_sources();
    assert!(sources.iter().any(|s| s.path == STORE_RS));
    assert_eq!(screen_store_doors(&sources), Vec::<String>::new());

    for planted in [
        "let path = dirs.data.join(brain_index::files::SCREEN);",
        "use brain_index::files::{BRAIN, SCREEN};",
        "db::open_keyed(&dirs.data.join(\"screen/screen.db\"), m, &key)",
        "let file = dir.join(\"screen.db\");",
    ] {
        let s = src("brain", "crates/brain/src/daemon.rs", planted);
        assert_eq!(screen_store_doors(&[s]).len(), 1, "{planted}");
    }
    for harmless in [
        "files::SCREEN_DIR",
        "files::SCREEN_KEY_LOCK",
        "const SCREENSHOT_KEY: &str = \"x\";",
        "brain_screen::Store::open(&dirs, &keys)",
    ] {
        let s = src("brain", "crates/brain/src/daemon.rs", harmless);
        assert_eq!(screen_store_doors(&[s]), Vec::<String>::new(), "{harmless}");
    }
    let home = src("brain-screen", STORE_RS, "dirs.data.join(files::SCREEN)");
    assert_eq!(screen_store_doors(&[home]), Vec::<String>::new());
}
