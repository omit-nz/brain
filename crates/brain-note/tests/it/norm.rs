use std::path::Path;

use brain_note::norm::{normalise, spelled, within};

fn n(p: &str) -> Option<String> {
    normalise(Path::new(p))
}

#[test]
fn clients_against_a_lower_case_floor_stay_floored() {
    assert_eq!(n("Clients/Acme"), n("clients/acme"));
    assert!(within(
        &n("Clients/Acme/x.md").unwrap(),
        &n("clients").unwrap()
    ));
}

#[test]
fn a_verbatim_prefix_is_stripped() {
    assert_eq!(n(r"\\?\C:\Vault\Clients"), n("c:/vault/clients"));
    assert_eq!(n(r"\\?\UNC\srv\share\x"), n("//srv/share/x"));
    assert_eq!(n(r"C:\Vault\Clients"), n(r"\\?\C:\Vault\Clients"));
}

#[test]
fn dot_dot_is_refused_and_dot_dropped() {
    assert_eq!(n("a/../b"), None);
    assert_eq!(n("../x"), None);
    assert_eq!(n("a/./b"), n("a/b"));
}

#[test]
fn nfd_and_nfc_are_one_folder() {
    let nfc = "caf\u{e9}/x";
    let nfd = "cafe\u{301}/x";
    assert_ne!(nfc, nfd);
    assert_eq!(n(nfc), n(nfd));
    assert_eq!(n("\u{c9}tat"), n("e\u{301}tat"));
}

#[test]
fn the_root_and_a_prefix_match_by_component() {
    assert!(within("anything/at/all", ""));
    assert!(within("retainers", "retainers"));
    assert!(within("retainers/a/b.md", "retainers"));
    assert!(!within("retainers-old/a.md", "retainers"));
    assert!(!within("retain", "retainers"));
}

#[cfg(unix)]
#[test]
fn a_symlinked_prefix_resolves() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("real");
    std::fs::create_dir(&real).unwrap();
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    assert_eq!(
        normalise(&link.join("notes/x.md")),
        normalise(&real.join("notes/x.md"))
    );
}

/// The verbatim form of a network share reads as the share, on every computer: the spelled form
/// touches no disk.
#[test]
fn a_verbatim_network_path_reads_as_the_share() {
    assert_eq!(
        spelled(Path::new(r"\\?\UNC\Shed\Kiln\Glazes")),
        n("shed/kiln/glazes")
    );
    assert_eq!(
        spelled(Path::new(r"\\?\UNC\Shed\Kiln")),
        spelled(Path::new(r"\\shed\kiln"))
    );
}

#[test]
fn a_spelled_path_is_folded_but_never_resolved() {
    assert_eq!(
        spelled(Path::new(r"\\?\C:\Vault\Clients")),
        n("c:/vault/clients")
    );
    assert_eq!(spelled(Path::new("Clients/./Acme")), n("clients/acme"));
    assert_eq!(spelled(Path::new("a/../b")), None);
    #[cfg(unix)]
    {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real");
        std::fs::create_dir(&real).unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        // The link keeps its own name, which a name made from the path as typed is made from.
        assert_ne!(spelled(&link), spelled(&real));
        assert_eq!(normalise(&link), normalise(&real));
    }
}

/// Simple lower case is the fold, so a spelling only a full case fold equates is a different
/// folder here: the gap is known and the choice is pinned.
#[test]
fn the_fold_is_simple_lower_case_not_the_full_case_fold() {
    assert_ne!(n("Straße"), n("STRASSE"));
    assert_eq!(n("STRAßE"), n("straße"));
}
