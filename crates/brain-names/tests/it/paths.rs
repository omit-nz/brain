use std::fs;
use std::path::{Path, PathBuf};

use brain_names::expand;

fn why(pattern: &Path) -> String {
    expand(pattern).expect_err("no file is named").to_string()
}

#[test]
fn a_path_that_names_no_file_says_why() {
    assert_eq!(
        why(Path::new("clients/names.txt")),
        "refused: clients/names.txt is not a full path, so no name is known"
    );
    let root = tempfile::tempdir().unwrap();
    let gone = root.path().join("gone").join("*");
    assert_eq!(
        why(&gone),
        format!(
            "refused: {} cannot be listed, so no name is known",
            gone.display()
        )
    );
    let bare = root.path().join("*");
    assert_eq!(
        why(&bare),
        format!(
            "refused: {} matches no folder, so no name is known",
            bare.display()
        )
    );
}

#[test]
fn a_star_gives_each_folder_there_in_order() {
    let root = tempfile::tempdir().unwrap();
    // Enough of them that a folder is not listed in this order by chance.
    let folders: Vec<String> = (0..40).map(|n| format!("client-{n:02}")).collect();
    for folder in folders.iter().rev() {
        fs::create_dir(root.path().join(folder)).unwrap();
    }
    fs::write(root.path().join("notes.md"), "x").unwrap();
    let found = expand(&root.path().join("*").join("names.txt")).unwrap();
    let want: Vec<PathBuf> = folders
        .iter()
        .map(|folder| root.path().join(folder).join("names.txt"))
        .collect();
    assert_eq!(found, want);
}
