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

#[test]
fn brain_links_no_gui_crate() {
    let out = Command::new(env!("CARGO"))
        .args(["tree", "--locked", "--color", "never", "--target", "all"])
        .args(["-p", "brain", "-e", "normal,features"])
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
    assert_eq!(gui_crates(&tree), Vec::<&str>::new());

    for name in GUI {
        let planted = format!("brain v0.0.0\n└── {name} v1.0.0\n");
        assert_eq!(gui_crates(&planted), [*name]);
    }
}
