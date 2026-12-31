//! What one build leaves for the next. A command that names one crate and one that names the
//! workspace share `target/`, so each finds the other's work there, and a changed file is always
//! compiled again.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The crates that compile a C library from source, minutes for OpenSSL on a busy machine, and
/// `rusqlite`: a feature of its own alone has it and every crate above it compiled again.
const COSTLY: &[&str] = &["openssl-sys", "libsqlite3-sys", "aws-lc-sys", "rusqlite"];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn toml_at(path: &Path) -> toml::Table {
    let text = fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    text.parse()
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Every crate of the workspace: its name and its manifest.
fn crates() -> Vec<(String, toml::Table)> {
    let mut out: Vec<_> = fs::read_dir(root().join("crates"))
        .unwrap()
        .map(|e| e.unwrap().path().join("Cargo.toml"))
        .filter(|p| p.exists())
        .map(|p| {
            let manifest = toml_at(&p);
            let name = manifest["package"]["name"].as_str().unwrap().to_string();
            (name, manifest)
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// Whether a shell's variable is one of cargo's settings that the scratch builds must not see.
fn is_cargo_setting(name: &OsStr) -> bool {
    // Windows takes a variable's name in any case.
    let text = name.to_string_lossy().to_ascii_uppercase();
    let set = [
        "CARGO_PROFILE_",
        "CARGO_BUILD_",
        "CARGO_TERM_",
        "CARGO_TARGET_",
    ];
    text == "CARGO_INCREMENTAL" || set.iter().any(|s| text.starts_with(s))
}

/// The cargo this test was built with: the name alone means another toolchain outside the checkout.
fn cargo(dir: &Path, args: &[&str]) -> std::process::Output {
    let mut command = Command::new(env!("CARGO"));
    // The profile as Cargo.toml writes it: CI's compile cache turns incremental builds off. And the
    // target folder, the compiler and the lines the tests read, whatever the shell asks for.
    for (name, _) in std::env::vars_os() {
        if is_cargo_setting(&name) {
            command.env_remove(&name);
        }
    }
    command
        .env_remove("RUSTC_WRAPPER")
        .env_remove("RUSTC_WORKSPACE_WRAPPER")
        .env_remove("RUSTC")
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_ENCODED_RUSTFLAGS");
    // A scratch workspace gets no cargo home of the person's: a profile set there beats the manifest.
    if dir != root() {
        command.env("CARGO_HOME", dir.join("cargo-home"));
    }
    let out = command
        .args(args)
        .current_dir(dir)
        .env("CARGO_TERM_COLOR", "never")
        .output()
        .expect("run cargo");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "cargo {args:?}: {err}");
    out
}

/// Crates that link as a `cdylib` and that another crate depends on. Cargo writes a `cdylib` crate's
/// files with no hash in their names, so two builds that differ in one feature overwrite each other
/// and everything above the crate is compiled again on each switch.
fn linked_cdylibs(crates: &[(String, toml::Table)]) -> Vec<String> {
    let depends_on = |manifest: &toml::Table, name: &str| {
        let has = |t: &toml::Table| {
            ["dependencies", "dev-dependencies", "build-dependencies"]
                .iter()
                .filter_map(|k| t.get(*k)?.as_table())
                .flatten()
                .any(|(key, d)| d.get("package").and_then(|p| p.as_str()).unwrap_or(key) == name)
        };
        has(manifest)
            || manifest
                .get("target")
                .and_then(|t| t.as_table())
                .is_some_and(|t| t.values().any(|t| t.as_table().is_some_and(has)))
    };
    crates
        .iter()
        .filter(|(_, m)| {
            let kinds = m.get("lib").and_then(|l| l.get("crate-type"));
            kinds.is_some_and(|k| {
                k.as_array()
                    .unwrap()
                    .iter()
                    .any(|k| k.as_str() == Some("cdylib"))
            })
        })
        .filter(|(name, _)| crates.iter().any(|(n, m)| n != name && depends_on(m, name)))
        .map(|(name, _)| name.clone())
        .collect()
}

#[test]
fn no_crate_another_links_is_a_cdylib() {
    assert_eq!(
        linked_cdylibs(&crates()),
        Vec::<String>::new(),
        "put the crate's Worker shell in a crate of its own"
    );
}

#[test]
fn a_cdylib_another_crate_links_is_found() {
    let made = |name: &str, text: &str| (name.to_string(), text.parse::<toml::Table>().unwrap());
    let cdylib = "[lib]\ncrate-type = [\"cdylib\", \"rlib\"]\n";
    for user in [
        "[dependencies]\nlow = { path = \"../low\" }\n",
        "[dev-dependencies]\nlow = { path = \"../low\" }\n",
        "[build-dependencies]\nlow = { path = \"../low\" }\n",
        "[target.'cfg(unix)'.dependencies]\nlow = { path = \"../low\" }\n",
        "[dependencies]\nalias = { package = \"low\", path = \"../low\" }\n",
    ] {
        assert_eq!(
            linked_cdylibs(&[made("low", cdylib), made("top", user)]),
            ["low"],
            "{user}"
        );
    }
    assert!(linked_cdylibs(&[made("low", cdylib), made("top", "")]).is_empty());
    // The name a manifest gives a dependency is not always the crate's.
    let renamed = "[dependencies]\nlow = { package = \"other\", version = \"1\" }\n";
    assert!(linked_cdylibs(&[made("low", cdylib), made("top", renamed)]).is_empty());
}

/// Each costly crate in the graph `selection` builds over `edges`, with its features and everything
/// its build script is made of. cargo compiles it again when one of those lines differs.
fn costly_builds(edges: &str, selection: &[&str]) -> BTreeSet<Vec<String>> {
    let mut args = vec!["tree", "--locked", "--no-dedupe", "--charset", "ascii"];
    args.extend(["-e", edges, "-f", "{p} [{f}]"]);
    args.extend(selection);
    let text = String::from_utf8(cargo(&root(), &args).stdout).unwrap();
    blocks(&text)
}

/// Each costly crate's line in a `cargo tree --charset ascii`, and what is under its own
/// `[build-dependencies]`, a heading in the crate's own column.
fn blocks(tree: &str) -> BTreeSet<Vec<String>> {
    let lines: Vec<(usize, &str)> = tree
        .lines()
        .map(|l| l.trim_start_matches(['|', '`', '-', ' ']))
        .zip(tree.lines())
        .map(|(text, l)| (l.len() - text.len(), text))
        .collect();
    let mut out = BTreeSet::new();
    for (i, (column, line)) in lines.iter().enumerate() {
        if !COSTLY.contains(&line.split(' ').next().unwrap()) {
            continue;
        }
        let mut block = vec![line.to_string()];
        let mut builds = false;
        for (c, l) in &lines[i + 1..] {
            if c == column && l.starts_with('[') {
                builds = *l == "[build-dependencies]";
            } else if c <= column {
                break;
            } else if builds {
                block.push(format!("{} {l}", c - column));
            }
        }
        out.insert(block);
    }
    out
}

/// The one build that may differ. `brain-whatsapp` is a program of its own, and built alone it
/// links a plain SQLite, so as not to take the system's: its manifest says so. That is a small
/// build beside OpenSSL. SQLCipher there would change what the program links and ships.
fn may_differ(selection: &[&str], build: &[String]) -> bool {
    selection == ["-p", "brain-whatsapp"]
        && build[0].starts_with("libsqlite3-sys ")
        && !build[0].contains("sqlcipher")
}

#[test]
fn only_the_whatsapp_programs_plain_sqlite_may_differ() {
    let alone = ["-p", "brain-whatsapp"];
    let build = |line: &str| vec![line.to_string()];
    let plain = build("libsqlite3-sys v1 [bundled]");
    assert!(may_differ(&alone, &plain));
    assert!(!may_differ(&["-p", "brain-chats"], &plain));
    for line in [
        "libsqlite3-sys v1 [bundled,bundled-sqlcipher]",
        "openssl-sys v1 [vendored]",
        "rusqlite v1 [bundled]",
    ] {
        assert!(!may_differ(&alone, &build(line)), "{line}");
    }
}

/// `-p brain-index` finds the OpenSSL a whole-workspace build compiled, and the other way round.
/// So does `brain` with team sync, which CI tests after the workspace without it. `cargo build`
/// leaves out what only the tests ask for, so it is held to the workspace's own `cargo build`.
#[test]
fn testing_one_crate_compiles_no_c_library_again() {
    let mut selections: Vec<Vec<String>> = crates()
        .into_iter()
        .map(|(name, _)| vec!["-p".to_string(), name])
        .collect();
    selections.push(
        ["-p", "brain", "--features", "team-sync"]
            .map(String::from)
            .to_vec(),
    );
    for (command, edges) in [("build", "normal,build"), ("test", "normal,build,dev")] {
        let whole = costly_builds(edges, &["--workspace"]);
        for name in COSTLY {
            let found = whole.iter().any(|b| b[0].split(' ').next() == Some(name));
            assert!(found, "cargo {command} of the workspace builds no {name}");
        }
        for selection in &selections {
            let args: Vec<&str> = selection.iter().map(String::as_str).collect();
            let alone = costly_builds(edges, &args);
            let again: Vec<_> = alone
                .difference(&whole)
                .filter(|b| !may_differ(&args, b))
                .collect();
            assert!(
                again.is_empty(),
                "cargo {command} {selection:?} compiles these again, with features the workspace's \
                 does not have or without some it has: {again:#?}\nthe workspace's: {whole:#?}"
            );
        }
    }
}

#[test]
fn a_c_library_built_with_another_feature_is_found() {
    let tree = "\
a v1 []
|-- openssl-sys v1 [vendored]
|   `-- libc v1 [std]
|   [build-dependencies]
|   `-- cc v1 [parallel]
`-- other v1 []
";
    let found = blocks(tree);
    let want = vec![
        "openssl-sys v1 [vendored]".to_string(),
        "4 cc v1 [parallel]".into(),
    ];
    assert_eq!(found, BTreeSet::from([want]));
    for change in ["parallel", "vendored"] {
        assert_ne!(found, blocks(&tree.replace(change, "")), "{change}");
    }
    // What the C library's Rust side links does not compile the C again.
    assert_eq!(found, blocks(&tree.replace("std", "extra")));
}

/// A workspace the shape of this one, under its profile: `low` is linked by `top`, whose own build
/// asks for one feature fewer of it than the workspace's does, and takes `low`'s `[lib]` from
/// `brain-relay`.
fn small_workspace(dir: &Path) {
    let real = toml_at(&root().join("Cargo.toml"));
    let mut whole: toml::Table =
        "[workspace]\nresolver = \"3\"\nmembers = [\"low\", \"top\", \"side\"]\n"
            .parse()
            .unwrap();
    let mut profile = real["profile"].clone();
    // The crates it names are not in this workspace, and cargo warns of each on every build.
    profile["dev"].as_table_mut().unwrap().remove("package");
    whole.insert("profile".into(), profile);
    let relay = toml_at(&root().join("crates/brain-relay/Cargo.toml"));
    let mut low: toml::Table =
        "[package]\nname = \"low\"\nedition = \"2024\"\n[features]\nextra = []\n"
            .parse()
            .unwrap();
    if let Some(lib) = relay.get("lib") {
        low.insert("lib".into(), lib.clone());
    }
    let user = |name: &str, features: &str| {
        format!(
            "[package]\nname = \"{name}\"\nedition = \"2024\"\n[dependencies]\nlow = {{ path = \"../low\", features = [{features}] }}\n"
        )
    };
    let put = |path: &str, text: &str| {
        let path = dir.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    };
    put("Cargo.toml", &whole.to_string());
    // cargo asks rustup for `rustc` by name, and outside the checkout that is another toolchain's.
    let toolchain = "rust-toolchain.toml";
    fs::copy(root().join(toolchain), dir.join(toolchain)).unwrap();
    put("low/Cargo.toml", &low.to_string());
    put(
        "low/src/lib.rs",
        "pub fn said() -> &'static str { \"first\" }\n",
    );
    put("top/Cargo.toml", &user("top", ""));
    put(
        "top/src/main.rs",
        "fn main() { println!(\"{}\", low::said()) }\n",
    );
    put("side/Cargo.toml", &user("side", "\"extra\""));
    put(
        "side/src/lib.rs",
        "pub fn said() -> &'static str { low::said() }\n",
    );
}

/// The crates `cargo build` compiled for `selection`.
fn compiled(dir: &Path, selection: &[&str]) -> Vec<String> {
    let mut args = vec!["build", "--offline", "--target-dir", "target"];
    args.extend(selection);
    let err = String::from_utf8(cargo(dir, &args).stderr).unwrap();
    assert!(!err.contains("did not match any packages"), "{err}");
    let mut names: Vec<String> = err
        .lines()
        .filter_map(|l| l.trim().strip_prefix("Compiling "))
        .map(|l| l.split(' ').next().unwrap().to_string())
        .collect();
    names.sort();
    names
}

/// What the `top` built last says.
fn said(dir: &Path) -> String {
    let exe = format!("target/debug/top{}", std::env::consts::EXE_SUFFIX);
    let out = Command::new(dir.join(exe)).output().unwrap();
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

/// Going back and forth between one crate and the workspace compiles nothing twice, but for the
/// program on Windows, and a changed file is seen by both.
#[test]
fn a_switch_of_selection_compiles_nothing_and_a_change_is_seen() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    small_workspace(dir);
    let (one, all): (&[&str], &[&str]) = (&["-p", "top"], &["--workspace"]);
    for selection in [one, all] {
        compiled(dir, selection);
        assert_eq!(said(dir), "first");
        // Asked again with no switch between, nothing is built, on Windows too.
        let twice = compiled(dir, selection);
        assert_eq!(twice, Vec::<String>::new(), "{selection:?} again");
    }
    // `all` was built last, so this is a switch each way.
    // MSVC cargo gives a program's files no hash in their names, so each selection overwrites the
    // other's `top`, which links another build of `low`.
    let again: &[&str] = if cfg!(target_env = "msvc") {
        &["top"]
    } else {
        &[]
    };
    for selection in [one, all] {
        assert_eq!(compiled(dir, selection), again, "{selection:?}");
    }

    let source = dir.join("low/src/lib.rs");
    let text = fs::read_to_string(&source).unwrap();
    // The last is the first again: the text that is there now is what counts, not one seen before.
    for word in ["second", "third", "first"] {
        fs::write(&source, text.replace("first", word)).unwrap();
        assert_eq!(compiled(dir, one), ["low", "top"], "{word}");
        assert_eq!(said(dir), word);
        compiled(dir, all);
        assert_eq!(said(dir), word);
    }
}

#[test]
fn a_cargo_setting_is_one_in_any_case() {
    // Windows takes a variable's name in any case, and cargo reads some of them that way.
    for name in ["Cargo_Incremental", "cargo_target_dir"] {
        assert!(is_cargo_setting(name.as_ref()), "{name}");
    }
    assert!(!is_cargo_setting("CARGO_HOME".as_ref()));
}

/// A shell that names another cargo, target, target folder, profile or wrapper, or a quiet cargo,
/// changes nothing the tests here read. The test runs itself again under such a shell, and there
/// one cold build shows each of them.
#[test]
fn the_shells_own_cargo_settings_reach_no_test_build() {
    const UNDER: &str = "BRAIN_TEST_CARGO_SHELL";
    let elsewhere = tempfile::tempdir().unwrap();
    let elsewhere = elsewhere.path();
    if std::env::var_os(UNDER).is_some() {
        small_workspace(elsewhere);
        // cargo hands a build script the shell's variables and the compiler it uses.
        fs::write(
            elsewhere.join("top/build.rs"),
            r#"fn main() {
    for key in ["RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "CARGO_TARGET_DIR"] {
        assert!(std::env::var_os(key).is_none(), "{key} reached the build");
    }
    let rustc = std::env::var_os("RUSTC").unwrap();
    let out = std::process::Command::new(rustc).arg("--version").output().unwrap();
    std::fs::write("../rustc", out.stdout).unwrap();
}
"#,
        )
        .unwrap();
        assert_eq!(compiled(elsewhere, &["-p", "top"]), ["low", "top"]);
        assert_eq!(said(elsewhere), "first");
        let state = fs::read_dir(elsewhere.join("target/debug/incremental")).unwrap();
        assert_eq!(state.count(), 0, "an incremental build");
        let checkout = Command::new("rustc")
            .arg("--version")
            .current_dir(root())
            .output()
            .unwrap();
        assert_eq!(
            fs::read_to_string(elsewhere.join("rustc")).unwrap(),
            String::from_utf8(checkout.stdout).unwrap(),
            "the scratch build has another compiler than the checkout"
        );
        return;
    }

    let missing = elsewhere.join("missing");
    let out = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "the_shells_own_cargo_settings_reach_no_test_build",
        ])
        .env(UNDER, "1")
        .env("CARGO", &missing)
        .env("RUSTC_WRAPPER", &missing)
        .env("RUSTC_WORKSPACE_WRAPPER", &missing)
        .env("CARGO_TARGET_DIR", &missing)
        .env("RUSTC", &missing)
        .env("RUSTFLAGS", "--no-such-flag")
        .env("CARGO_ENCODED_RUSTFLAGS", "--no-such-flag")
        .env("CARGO_TARGET_AARCH64_APPLE_DARWIN_LINKER", &missing)
        .env("CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER", &missing)
        .env("CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER", &missing)
        .env("CARGO_BUILD_TARGET", "no-such-target")
        .env("CARGO_INCREMENTAL", "1")
        .env("CARGO_PROFILE_DEV_OPT_LEVEL", "no-such-level")
        .env("CARGO_TERM_QUIET", "true")
        // cargo run through rustup sets it, and a shard's tests are run by no cargo.
        .env_remove("RUSTUP_TOOLCHAIN")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{said}");
    assert!(said.contains("1 passed"), "{said}");
}

/// What a build script links is built one way whichever crate is named, so it is not run again, and
/// the C it compiles with it, on a switch between one crate and the workspace.
#[test]
fn a_build_script_runs_once_for_one_crate_and_the_workspace() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    small_workspace(dir);
    // `top` now links `low` in its build script as well as in its program, and `side` still asks
    // the workspace's `low` for one feature more.
    let manifest = dir.join("top/Cargo.toml");
    let mut text = fs::read_to_string(&manifest).unwrap();
    text.push_str("[build-dependencies]\nlow = { path = \"../low\" }\n");
    fs::write(&manifest, text).unwrap();
    fs::write(
        dir.join("top/build.rs"),
        "use std::io::Write;\n\
         fn main() {\n\
         println!(\"cargo::rerun-if-changed=build.rs\");\n\
         let _ = low::said();\n\
         let mut runs = std::fs::File::options().create(true).append(true).open(\"../runs\").unwrap();\n\
         runs.write_all(b\"x\").unwrap();\n\
         }\n",
    )
    .unwrap();
    compiled(dir, &["--workspace"]);
    compiled(dir, &["-p", "top"]);
    assert_eq!(fs::read_to_string(dir.join("runs")).unwrap(), "x");
}

/// The dev profile of a build here and in CI is one setting, so neither differs from what the other
/// measured, and a build typed by hand is not the slower one.
#[test]
fn the_dev_profile_is_set_in_one_place() {
    let dev = &toml_at(&root().join("Cargo.toml"))["profile"]["dev"];
    assert_eq!(dev["debug"].as_str(), Some("line-tables-only"));
    // Its state costs disk in every worktree and keeps sccache from caching workspace crates.
    let incremental = dev.get("incremental").and_then(|i| i.as_bool());
    assert_eq!(incremental, Some(false));
    let scripts = dev.get("build-override").and_then(|b| b.get("debug"));
    assert_eq!(scripts.and_then(|d| d.as_bool()), Some(false));
    let sha2 = dev.get("package").and_then(|p| p.get("sha2"));
    let fast: toml::Table = "opt-level = 2".parse().unwrap();
    // The level alone: a debug assertion or an overflow check turned off would test less.
    assert_eq!(sha2.and_then(|s| s.as_table()), Some(&fast));
    let ci = fs::read_to_string(root().join(".github/workflows/ci.yml")).unwrap();
    for set in ["CARGO_PROFILE_", "CARGO_INCREMENTAL"] {
        assert!(!ci.contains(set), "ci.yml sets the profile again: {set}");
    }
}
