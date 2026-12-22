//! `brain` must run on a machine with no display, so no GUI library may reach it.

use std::process::Command;

use super::root;

const GUI: &[&str] = &[
    "brain-platform feature \"gui\"",
    "tray-icon",
    "global-hotkey",
    "gtk",
    "muda",
];

/// The names in `tree` that would link a GUI library into `brain`.
fn gui_crates(tree: &str) -> Vec<&'static str> {
    GUI.iter()
        .copied()
        .filter(|name| tree.contains(name))
        .collect()
}

/// What `package` links, on every system, one crate or feature a line.
fn tree(package: &str) -> String {
    let out = Command::new(env!("CARGO"))
        .args(["tree", "--locked", "--color", "never", "--target", "all"])
        .args(["-p", package, "-e", "normal,features"])
        .current_dir(root())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let tree = String::from_utf8(out.stdout).unwrap();
    assert!(tree.contains("brain-platform"), "the tree was not read");
    tree
}

#[test]
fn brain_links_no_gui_crate() {
    let tree = tree("brain");
    assert_eq!(gui_crates(&tree), Vec::<&str>::new());

    for name in GUI {
        let planted = format!("brain v0.0.0\n└── {name} v1.0.0\n");
        assert_eq!(gui_crates(&planted), [*name]);
    }
}

/// The tray only runs `brain`. The index would bring a database, a model runtime and a tokenizer.
#[test]
fn the_tray_does_not_link_the_index() {
    assert!(!tree("brain-tray").contains("brain-index"));
    assert!(
        tree("brain").contains("brain-index"),
        "it goes by that name"
    );
}
