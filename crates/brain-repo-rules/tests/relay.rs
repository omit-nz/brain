//! The relay stores ciphertext and must have no way to open it: as deployed it links no cipher that
//! could, and its source names none.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Crates that open what a computer sealed, or that lead to one.
const BANNED: &[&str] = &[
    "brain-seal",
    "brain-sync",
    "brain-note",
    "brain-index",
    "hpke",
    "hpke-rs",
    "chacha20poly1305",
    "chacha20",
    "poly1305",
    "aes",
    "aes-gcm",
    "aead",
    "x25519-dalek",
    "ml-kem",
    "x-wing",
    "crypto_box",
    "crypto_secretbox",
    "dryoc",
    "libsodium-sys",
    "sodiumoxide",
    "orion",
    "openssl",
    "age",
    "ring",
    "aws-lc-rs",
];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// C libraries that hold ciphers, which SQLite's encrypted build brings. brain keeps its own
/// databases with them, and the relay's tests run on that same SQLite, so only what is deployed is
/// held to these.
const BANNED_DEPLOYED: &[&str] = &[
    "boring-sys",
    "openssl-sys",
    "openssl-src",
    "libsqlite3-sys",
    "rusqlite",
    "sqlcipher-src",
];

/// Every crate `brain-relay` builds or tests with in the workspace at `dir`, on any target and
/// with every feature.
fn linked(dir: &Path, how: &str) -> Vec<String> {
    tree(
        dir,
        "brain-relay",
        &[how, "--all-features", "-e", "normal,build,dev"],
    )
}

/// Every crate of the relay as it is deployed: its default features and no test dependency.
fn deployed(dir: &Path, how: &str) -> Vec<String> {
    tree(dir, "brain-relay", &[how, "-e", "normal,build"])
}

fn tree(dir: &Path, krate: &str, how: &[&str]) -> Vec<String> {
    let out = Command::new(env!("CARGO"))
        .current_dir(dir)
        .args(["tree", "-p", krate, "--target", "all"])
        .args(how)
        .args(["--prefix", "none", "--format", "{p}"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let names: Vec<String> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .map(str::to_owned)
        .collect();
    assert!(names.iter().any(|name| name == krate), "{names:?}");
    names
}

fn banned(names: &[String]) -> Vec<&str> {
    named(names, BANNED)
}

fn named<'a>(names: &'a [String], banned: &[&str]) -> Vec<&'a str> {
    let mut found: Vec<&str> = names
        .iter()
        .map(String::as_str)
        .filter(|name| banned.contains(name))
        .collect();
    found.sort_unstable();
    found.dedup();
    found
}

/// A workspace of empty crates: `brain-relay` with `relay` as its dependency tables, `mid`, which
/// depends on the cipher, and the cipher.
fn planted(relay: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let cipher = "[dependencies]\nchacha20poly1305 = { path = \"../chacha20poly1305\" }\n";
    let members = [
        ("brain-relay", relay),
        ("mid", cipher),
        ("chacha20poly1305", ""),
    ];
    for (name, tables) in members {
        let krate = dir.path().join(name);
        fs::create_dir_all(krate.join("src")).unwrap();
        fs::write(krate.join("src/lib.rs"), "").unwrap();
        let package = "version = \"0.0.0\"\nedition = \"2024\"\n";
        let manifest = format!("[package]\nname = \"{name}\"\n{package}{tables}");
        fs::write(krate.join("Cargo.toml"), manifest).unwrap();
    }
    let workspace = "[workspace]\nresolver = \"3\"\nmembers = [\"*\"]\n";
    fs::write(dir.path().join("Cargo.toml"), workspace).unwrap();
    dir
}

#[test]
fn the_relay_never_links_a_decryptor() {
    assert_eq!(banned(&linked(&root(), "--locked")), Vec::<&str>::new());

    let direct = "chacha20poly1305 = { path = \"../chacha20poly1305\" }\n";
    let cases = [
        format!("[dependencies]\n{direct}"),
        "[dependencies]\nmid = { path = \"../mid\" }\n".into(),
        format!("[dev-dependencies]\n{direct}"),
        format!("[build-dependencies]\n{direct}"),
        format!("[target.'cfg(windows)'.dependencies]\n{direct}"),
        "[dependencies]\nchacha20poly1305 = { path = \"../chacha20poly1305\", optional = true }\n"
            .into(),
    ];
    for case in cases {
        let dir = planted(&case);
        let names = linked(dir.path(), "--offline");
        assert_eq!(banned(&names), ["chacha20poly1305"], "{case}");
    }
    let dir = planted("");
    assert_eq!(banned(&linked(dir.path(), "--offline")), Vec::<&str>::new());
}

#[test]
fn the_deployed_relay_links_no_c_cipher() {
    let names = deployed(&root(), "--locked");
    assert_eq!(banned(&names), Vec::<&str>::new());
    assert_eq!(named(&names, BANNED_DEPLOYED), Vec::<&str>::new());
    // The tests do link one, so this list is not read from a tree that could never show it.
    assert!(!named(&linked(&root(), "--locked"), BANNED_DEPLOYED).is_empty());

    let direct = "chacha20poly1305 = { path = \"../chacha20poly1305\" }\n";
    for (table, found) in [
        ("dependencies", 1),
        ("build-dependencies", 1),
        ("dev-dependencies", 0),
    ] {
        let dir = planted(&format!("[{table}]\n{direct}"));
        let names = deployed(dir.path(), "--offline");
        assert_eq!(banned(&names).len(), found, "{table}");
    }
}

/// What a person installs holds no team sync until the review of its cryptography is recorded.
#[test]
fn the_default_build_has_no_team_sync() {
    let sync = ["brain-seal", "brain-sync", "brain-wire"];
    let default = tree(&root(), "brain", &["--locked", "-e", "normal,build"]);
    assert_eq!(named(&default, &sync), Vec::<&str>::new());
    assert_eq!(named(&default, &["brain-relay"]), Vec::<&str>::new());
    let on = ["--locked", "-e", "normal,build", "-F", "team-sync"];
    let on = tree(&root(), "brain", &on);
    assert_eq!(named(&on, &sync), sync);
    assert_eq!(named(&on, &["brain-relay"]), Vec::<&str>::new());
}

fn rust_files(dir: &Path, out: &mut Vec<(PathBuf, String)>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() && !path.ends_with("target") {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            let text = fs::read_to_string(&path).unwrap();
            out.push((path, text));
        }
    }
}

/// Also the names a Worker would reach the runtime's own ciphers by, which link no crate, in any
/// case and with or without an underscore. It catches a slip, not someone who hides one.
const OPENING: &[&str] = &[
    "decrypt",
    "subtlecrypto",
    "unwrapkey",
    "derivebits",
    "derivekey",
];

fn naming_decrypt(files: &[(PathBuf, String)]) -> Vec<String> {
    files
        .iter()
        .filter(|(_, text)| {
            let text = text.to_lowercase().replace('_', "");
            // `crypto.subtle`, `crypto()?.subtle()` and `["crypto", "subtle"]` are one name.
            let letters: String = text.chars().filter(char::is_ascii_alphabetic).collect();
            letters.contains("cryptosubtle") || OPENING.iter().any(|name| text.contains(name))
        })
        .map(|(path, _)| path.display().to_string())
        .collect()
}

#[test]
fn neither_the_relay_nor_the_wire_names_a_decryption() {
    let mut files = Vec::new();
    for krate in ["brain-wire", "brain-relay"] {
        rust_files(&root().join("crates").join(krate), &mut files);
    }
    assert!(files.len() > 10, "{} files", files.len());
    assert_eq!(naming_decrypt(&files), Vec::<String>::new());
    let planted = [(PathBuf::from("a.rs"), "fn Decrypt() {}".to_string())];
    assert_eq!(naming_decrypt(&planted).len(), 1);
    for bound in [
        "#[wasm_bindgen(js_namespace = crypto.subtle)]",
        "#[wasm_bindgen(js_namespace = [\"crypto\", \"subtle\"])]",
        "scope.crypto()?.subtle()",
        "use web_sys::SubtleCrypto;",
        "subtle.unwrap_key()",
        "subtle.derive_key()",
    ] {
        let file = [(PathBuf::from("b.rs"), bound.to_string())];
        assert_eq!(naming_decrypt(&file).len(), 1, "{bound}");
    }
}
