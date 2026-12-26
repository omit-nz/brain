use std::fs;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use yaml_rust2::{Yaml, YamlLoader};

/// SHA-256 of the Apache License 2.0 text with LF line ends, as published in
/// serde 1.0.219's LICENSE-APACHE.
const APACHE_2_SHA256: &str = "62c7a1e35f56406896d7aa7ca52d0cc0d272ac022b5d2796e7d6905db8a3636a";

const CRATES_IO: &str = "registry+https://github.com/rust-lang/crates.io-index";

/// GitHub-hosted runner labels a public repo may use. A self-hosted runner would let a
/// public pull request run code on omit's own machines.
const HOSTED: &[&str] = &["macos-15", "macos-26", "ubuntu-24.04", "windows-2025"];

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

fn crate_manifests() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = fs::read_dir(root().join("crates"))
        .unwrap()
        .map(|e| e.unwrap().path().join("Cargo.toml"))
        .filter(|p| p.exists())
        .collect();
    out.sort();
    out
}

fn manifests_with_workspace(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        if path.is_dir() {
            if name == ".git" || name == "target" {
                continue;
            }
            manifests_with_workspace(&path, found);
        } else if name == "Cargo.toml" && toml_at(&path).contains_key("workspace") {
            found.push(path);
        }
    }
}

#[test]
fn every_crate_is_apache_2() {
    let root = root();
    let ws = toml_at(&root.join("Cargo.toml"));
    let license = ws["workspace"]["package"]["license"].as_str();
    assert_eq!(license, Some("Apache-2.0"), "workspace licence");

    for manifest in crate_manifests() {
        let pkg = &toml_at(&manifest)["package"];
        let inherits = pkg
            .get("license")
            .and_then(|l| l.get("workspace"))
            .and_then(|w| w.as_bool());
        assert_eq!(
            inherits,
            Some(true),
            "{} must set license.workspace = true",
            manifest.display()
        );
    }

    let text = fs::read_to_string(root.join("LICENSE")).expect("LICENSE");
    let lf = text.replace("\r\n", "\n");
    let digest: String = Sha256::digest(lf.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(
        digest, APACHE_2_SHA256,
        "LICENSE is not the Apache-2.0 text"
    );
}

/// A crate's manifest takes its version from the workspace, so one release is one version.
fn takes_workspace_version(manifest: &toml::Table) -> Result<(), String> {
    let inherits = manifest
        .get("package")
        .and_then(|p| p.get("version"))
        .and_then(|v| v.get("workspace"))
        .and_then(|w| w.as_bool());
    match inherits {
        Some(true) => Ok(()),
        _ => Err("must set version.workspace = true".into()),
    }
}

#[test]
fn every_crate_takes_the_workspace_version() {
    let ws = toml_at(&root().join("Cargo.toml"));
    assert!(
        ws["workspace"]["package"]["version"].as_str().is_some(),
        "the workspace sets the one version"
    );
    for manifest in crate_manifests() {
        if let Err(e) = takes_workspace_version(&toml_at(&manifest)) {
            panic!("{}: {e}", manifest.display());
        }
    }
    for own in [
        "[package]\nname = \"x\"\nversion = \"0.1.0\"\n",
        "[package]\nname = \"x\"\nversion.workspace = false\n",
        "[package]\nname = \"x\"\n",
    ] {
        assert!(
            takes_workspace_version(&own.parse().unwrap()).is_err(),
            "{own} passed"
        );
    }
}

/// Exactly one `[workspace]`, at the root, whose members cover `crates/*` and which excludes
/// nothing.
fn one_workspace_at(root: &Path) -> Result<(), String> {
    let mut found = Vec::new();
    manifests_with_workspace(root, &mut found);
    if found != vec![root.join("Cargo.toml")] {
        return Err(format!(
            "exactly one [workspace], at the root; found {found:?}"
        ));
    }
    let ws = &toml_at(&root.join("Cargo.toml"))["workspace"];
    let members: Vec<&str> = ws["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m.as_str().unwrap())
        .collect();
    if !members.contains(&"crates/*") {
        return Err(format!("members must cover crates/*, got {members:?}"));
    }
    if let Some(ex) = ws.get("exclude") {
        return Err(format!("the workspace excludes {ex}"));
    }
    Ok(())
}

#[test]
fn one_workspace() {
    assert_eq!(one_workspace_at(&root()), Ok(()));
}

#[test]
fn a_second_or_narrowed_workspace_is_caught() {
    let ws = "[workspace]\nmembers = [\"crates/*\"]\n";
    let fixture = |files: &[(&str, &str)]| {
        let dir = tempfile::tempdir().unwrap();
        for (rel, text) in files {
            let p = dir.path().join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        }
        let root = dir.path().canonicalize().unwrap();
        (dir, root)
    };
    let (_d, ok) = fixture(&[("Cargo.toml", ws)]);
    assert_eq!(one_workspace_at(&ok), Ok(()));
    let (_d, hidden) = fixture(&[("Cargo.toml", ws), (".hidden/x/Cargo.toml", ws)]);
    assert!(
        one_workspace_at(&hidden).is_err(),
        "a workspace in a hidden folder"
    );
    let narrowed = "[workspace]\nmembers = [\"crates/*\"]\nexclude = [\"crates/brain-note\"]\n";
    let (_d, excluded) = fixture(&[("Cargo.toml", narrowed)]);
    assert!(one_workspace_at(&excluded).is_err(), "a workspace exclude");
}

#[test]
fn every_dependency_is_from_crates_io() {
    let root = root();
    let ours: Vec<String> = crate_manifests()
        .iter()
        .map(|m| toml_at(m)["package"]["name"].as_str().unwrap().to_string())
        .collect();
    let lock = toml_at(&root.join("Cargo.lock"));
    for pkg in lock["package"].as_array().unwrap() {
        let name = pkg["name"].as_str().unwrap();
        let source = pkg.get("source").and_then(|s| s.as_str());
        if ours.iter().any(|o| o == name) && source.is_none() {
            continue;
        }
        assert_eq!(source, Some(CRATES_IO), "{name} must come from crates.io");
    }
}

/// Every `runs-on` in one workflow, checked against `HOSTED`. A `${{ matrix.<key> }}` is
/// expanded from that job's `strategy.matrix`; a list or any other expression is refused.
fn hosted_only(workflow: &str) -> Result<(), String> {
    let docs = YamlLoader::load_from_str(workflow).map_err(|e| e.to_string())?;
    let jobs = docs[0]["jobs"].as_hash().ok_or("no jobs")?;
    for (name, job) in jobs {
        let name = name.as_str().unwrap_or("?");
        let label = match &job["runs-on"] {
            Yaml::String(s) => s.clone(),
            other => return Err(format!("{name}: runs-on must be one label, got {other:?}")),
        };
        let labels = match label
            .strip_prefix("${{ matrix.")
            .and_then(|k| k.strip_suffix(" }}"))
        {
            Some(key) => job["strategy"]["matrix"][key]
                .as_vec()
                .ok_or(format!("{name}: matrix.{key} is not a list"))?
                .iter()
                .map(|v| {
                    v.as_str()
                        .map(str::to_string)
                        .ok_or(format!("{name}: matrix.{key} holds a non-string"))
                })
                .collect::<Result<Vec<_>, _>>()?,
            None if label.contains("${{") => {
                return Err(format!("{name}: runs-on expression {label}"));
            }
            None => vec![label],
        };
        for l in labels {
            if !HOSTED.contains(&l.as_str()) {
                return Err(format!("{name}: {l} is not a GitHub-hosted runner"));
            }
        }
    }
    Ok(())
}

#[test]
fn ci_uses_hosted_runners_only() {
    let dir = root().join(".github/workflows");
    let mut seen = 0;
    for entry in fs::read_dir(&dir).expect(".github/workflows") {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "yml" || e == "yaml") {
            hosted_only(&fs::read_to_string(&path).unwrap())
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            seen += 1;
        }
    }
    assert!(seen > 0, "no workflows found");
}

#[test]
fn self_hosted_labels_are_refused() {
    let list = "jobs:\n  a:\n    runs-on: [self-hosted, macos-pr]\n";
    let release = "jobs:\n  a:\n    runs-on: macos-release\n";
    let matrix = "jobs:\n  a:\n    strategy:\n      matrix:\n        os: [ubuntu-24.04, macos-pr]\n    runs-on: ${{ matrix.os }}\n";
    let ok = "jobs:\n  a:\n    strategy:\n      matrix:\n        os: [ubuntu-24.04, windows-2025]\n    runs-on: ${{ matrix.os }}\n";
    assert!(hosted_only(list).is_err());
    assert!(hosted_only(release).is_err());
    assert!(hosted_only(matrix).is_err());
    assert_eq!(hosted_only(ok), Ok(()));
}

/// Whether any value under `node` reads the `secrets` context.
fn reads_a_secret(node: &Yaml) -> bool {
    match node {
        Yaml::String(s) => ["secrets.", "secrets[", "(secrets)"]
            .iter()
            .any(|shape| s.contains(shape)),
        Yaml::Array(items) => items.iter().any(reads_a_secret),
        Yaml::Hash(map) => map.values().any(reads_a_secret),
        _ => false,
    }
}

/// The signing secrets live in the `release` environment, which only `v*` tags may enter, so a
/// job reads one only from there, and nothing outside a job reads one.
fn secrets_stay_in_release(workflow: &str) -> Result<(), String> {
    let docs = YamlLoader::load_from_str(workflow).map_err(|e| e.to_string())?;
    for (key, value) in docs[0].as_hash().ok_or("not a mapping")? {
        if key.as_str() != Some("jobs") && reads_a_secret(value) {
            return Err(format!("{key:?} reads a secret outside a job"));
        }
    }
    for (name, job) in docs[0]["jobs"].as_hash().ok_or("no jobs")? {
        if reads_a_secret(job) && job["environment"].as_str() != Some("release") {
            let name = name.as_str().unwrap_or("?");
            return Err(format!(
                "{name} reads a secret outside the release environment"
            ));
        }
    }
    Ok(())
}

#[test]
fn signing_secrets_are_read_only_in_the_release_environment() {
    let dir = root().join(".github/workflows");
    for entry in fs::read_dir(&dir).expect(".github/workflows") {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "yml" || e == "yaml") {
            secrets_stay_in_release(&fs::read_to_string(&path).unwrap())
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        }
    }
}

#[test]
fn a_secret_outside_the_release_environment_is_found() {
    let job = |environment: &str| {
        format!(
            "jobs:\n  a:\n{environment}    steps:\n      - env:\n          K: ${{{{ secrets.KEY }}}}\n"
        )
    };
    assert!(secrets_stay_in_release(&job("")).is_err());
    assert!(secrets_stay_in_release(&job("    environment: preview\n")).is_err());
    assert_eq!(
        secrets_stay_in_release(&job("    environment: release\n")),
        Ok(())
    );
    let top = "env:\n  K: ${{ secrets.KEY }}\njobs:\n  a:\n    steps: []\n";
    assert!(secrets_stay_in_release(top).is_err());
}

/// Every `.rs` file under `dir`, as (path, text).
fn rust_files(dir: &Path, out: &mut Vec<(PathBuf, String)>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            let text = fs::read_to_string(&path).unwrap();
            out.push((path, text));
        }
    }
}

/// The files that name `CLAUDE.md`, exactly as written: brain reaches an AI tool through its MCP
/// door and its own `claude mcp` command, never by writing the person's instructions file. Naming
/// the file is the proxy for writing it; a path built from pieces would slip past, and review
/// catches that.
fn naming_claude_md(files: &[(PathBuf, String)]) -> Vec<String> {
    files
        .iter()
        .filter(|(_, text)| text.contains("CLAUDE.md"))
        .map(|(path, _)| path.display().to_string())
        .collect()
}

#[test]
fn nothing_writes_claude_md() {
    let mut files = Vec::new();
    for krate in fs::read_dir(root().join("crates")).unwrap() {
        let src = krate.unwrap().path().join("src");
        if src.is_dir() {
            rust_files(&src, &mut files);
        }
    }
    assert!(!files.is_empty());
    files.extend(plugin_files());
    assert_eq!(naming_claude_md(&files), Vec::<String>::new());
}

/// Every file of the Claude Code plugin, with its text.
fn plugin_files() -> Vec<(PathBuf, String)> {
    let files: Vec<_> = fs::read_dir(root().join("plugin"))
        .expect("plugin/")
        .map(|e| e.unwrap().path())
        .map(|p| {
            (
                p.clone(),
                fs::read_to_string(&p).expect("plugin/ holds text files only"),
            )
        })
        .collect();
    assert!(!files.is_empty());
    files
}

/// Why the plugin is more than a door to `brain hook`, if it is.
fn thick_door(files: &[(PathBuf, String)]) -> Vec<String> {
    let mut out = Vec::new();
    for (path, text) in files {
        let name = path.file_name().unwrap().to_string_lossy();
        if [".js", ".mjs", ".ts", ".py", ".sh"]
            .iter()
            .any(|x| name.ends_with(x))
        {
            out.push(format!("{name}: a script"));
        }
        if name != "hooks.json" {
            continue;
        }
        let hooks: serde_json::Value = serde_json::from_str(text).expect("hooks.json is JSON");
        let expected = [
            ("SessionStart", "session-start", None),
            ("UserPromptSubmit", "prompt", None),
            ("Stop", "stop", None),
            ("SessionEnd", "session-end", None),
            ("PostToolUse", "post-write", Some("Write|Edit")),
        ];
        let events = hooks["hooks"].as_object().expect("hooks");
        if events.len() != expected.len() {
            out.push("the five events, and no other".to_string());
        }
        for (event, point, matcher) in expected {
            // `|| true`: a hook that exits 2 blocks the prompt, whatever binary answers it.
            let command = format!("'{{{{brain}}}}' hook {point} || true");
            let mut all = serde_json::json!([{ "hooks": [
                { "type": "command", "command": command, "timeout": 5 }
            ] }]);
            if let Some(matcher) = matcher {
                all[0]["matcher"] = matcher.into();
            }
            if events.get(event) != Some(&all) {
                out.push(format!("{event} is not the one call `{command}`"));
            }
        }
    }
    out
}

#[test]
fn the_plugin_is_a_thin_door() {
    let files = plugin_files();
    assert!(files.iter().any(|(p, _)| p.ends_with("hooks.json")));
    assert_eq!(thick_door(&files), Vec::<String>::new());
    let thick = [
        (PathBuf::from("plugin/inject.mjs"), String::new()),
        (
            PathBuf::from("plugin/hooks.json"),
            r#"{"hooks":{"SessionStart":[]}}"#.to_string(),
        ),
    ];
    assert_eq!(thick_door(&thick).len(), 7);
}

#[test]
fn a_file_naming_claude_md_is_caught() {
    let files = [
        (
            PathBuf::from("crates/brain/src/connect.rs"),
            "fs::write(home.join(\"CLAUDE.md\"), rules)".to_string(),
        ),
        (
            PathBuf::from("crates/brain/src/ok.rs"),
            "fn ok() {}".to_string(),
        ),
    ];
    assert_eq!(naming_claude_md(&files), ["crates/brain/src/connect.rs"]);
}

/// Why a package distribution file could install beyond the person's own home, if it could.
fn user_only(distribution: &str) -> Result<(), String> {
    for needed in [
        "enable_currentUserHome=\"true\"",
        "enable_localSystem=\"false\"",
        "enable_anywhere=\"false\"",
        "auth=\"none\"",
    ] {
        if !distribution.contains(needed) {
            return Err(format!("pkg/distribution.xml lacks {needed}"));
        }
    }
    Ok(())
}

#[test]
fn the_pkg_installs_for_the_user_only() {
    let text = fs::read_to_string(root().join("pkg/distribution.xml")).unwrap();
    assert_eq!(user_only(&text), Ok(()));
}

#[test]
fn a_pkg_that_asks_for_an_admin_is_caught() {
    let admin = r#"<domains enable_currentUserHome="true" enable_localSystem="true" enable_anywhere="false"/><pkg-ref id="x" auth="root"/>"#;
    assert!(user_only(admin).is_err());
}

/// The `src` files with `install.sh` inside a string literal. How to install differs by platform
/// (brain.pkg on macOS, the script elsewhere), so the words live in brain-platform alone.
fn naming_install_sh(files: &[(PathBuf, String)]) -> Vec<String> {
    // Between a line's quotes: the odd pieces of a split on `"`.
    let in_literal = |text: &str| {
        text.lines().any(|line| {
            line.split('"')
                .skip(1)
                .step_by(2)
                .any(|s| s.contains("install.sh"))
        })
    };
    files
        .iter()
        .filter(|(_, text)| in_literal(text))
        .map(|(path, _)| path.display().to_string())
        .collect()
}

#[test]
fn no_message_names_install_sh() {
    let mut files = Vec::new();
    for krate in fs::read_dir(root().join("crates")).unwrap() {
        let krate = krate.unwrap().path();
        if krate.ends_with("brain-platform") {
            continue;
        }
        let src = krate.join("src");
        if src.is_dir() {
            rust_files(&src, &mut files);
        }
    }
    assert_eq!(naming_install_sh(&files), Vec::<String>::new());
}

#[test]
fn a_message_naming_install_sh_is_caught() {
    let files = [
        (
            PathBuf::from("crates/brain/src/cli.rs"),
            "bail!(\"install brain with scripts/install.sh first\")".to_string(),
        ),
        (
            PathBuf::from("crates/brain/src/ok.rs"),
            "// install.sh lays the install out this way".to_string(),
        ),
    ];
    assert_eq!(naming_install_sh(&files), ["crates/brain/src/cli.rs"]);
}

/// The files holding a character `bad` picks out.
fn holding(files: &[(PathBuf, String)], bad: impl Fn(char) -> bool) -> Vec<String> {
    files
        .iter()
        .filter(|(_, text)| text.chars().any(&bad))
        .map(|(path, _)| path.display().to_string())
        .collect()
}

/// Every `.sql` file under `dir`, as (path, text).
fn sql_files(dir: &Path, out: &mut Vec<(PathBuf, String)>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sql_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "sql") {
            let text = fs::read_to_string(&path).unwrap();
            out.push((path, text));
        }
    }
}

/// Files that name who is shared outside the one module that decides it.
fn naming_shared(files: &[(PathBuf, String)]) -> Vec<String> {
    files
        .iter()
        .filter(|(path, text)| {
            let allowed = path.ends_with("crates/brain-index/src/sharing.rs")
                || path.ends_with("migrations/index2/0001_index.sql");
            !allowed
                && ["disclosure = 'shared'", "effective_disclosure"]
                    .iter()
                    .any(|n| text.contains(n))
        })
        .map(|(path, _)| path.display().to_string())
        .collect()
}

/// The files that could grant a share outside the two that may: the store writes it, and only the
/// daemon asks the store to, after a person's yes.
fn granting(files: &[(PathBuf, String)]) -> Vec<String> {
    let mut found = Vec::new();
    for (path, text) in files {
        let name = path.to_string_lossy().replace('\\', "/");
        let store = name.ends_with("brain-index/src/store.rs");
        let daemon = name.ends_with("brain/src/daemon.rs");
        let calls = !store && !daemon && text.contains("grant_share(");
        let writes = !store
            && (text.contains("shared_folder =")
                || text.contains("SET shared_folder")
                || text.split("INSERT INTO").skip(1).any(|rest| {
                    rest.split(')')
                        .next()
                        .unwrap_or_default()
                        .contains("shared_folder")
                }));
        if calls || writes {
            found.push(name);
        }
    }
    found
}

#[test]
fn only_the_daemon_grants_a_share() {
    let mut files = Vec::new();
    for entry in fs::read_dir(root().join("crates")).unwrap() {
        let src = entry.unwrap().path().join("src");
        if src.is_dir() {
            rust_files(&src, &mut files);
        }
    }
    assert!(files.len() > 20);
    assert_eq!(granting(&files), Vec::<String>::new());
    let planted = [
        (
            "crates/brain/src/mcp.rs",
            "store.grant_share(&id, folder)?;",
        ),
        (
            "crates/brain/src/cli.rs",
            "UPDATE vaults SET shared_folder = 'x'",
        ),
        (
            "crates/brain/src/setup.rs",
            "INSERT INTO vaults(id, shared_folder) VALUES (?1, ?2)",
        ),
        ("crates/brain/src/daemon.rs", "let shared_folder = 1;"),
    ]
    .map(|(p, t)| (PathBuf::from(p), t.to_string()));
    assert_eq!(granting(&planted).len(), 4);
}

#[test]
fn only_the_scoped_view_names_shared() {
    let mut files = Vec::new();
    let crates = fs::read_dir(root().join("crates")).unwrap();
    for entry in crates {
        let path = entry.unwrap().path();
        let src = path.join("src");
        if src.is_dir() {
            rust_files(&src, &mut files);
        }
        let migrations = path.join("migrations");
        if migrations.is_dir() {
            sql_files(&migrations, &mut files);
        }
    }
    assert!(files.len() > 20);
    assert_eq!(naming_shared(&files), Vec::<String>::new());
    let planted = [
        (
            PathBuf::from("crates/brain-index/src/search.rs"),
            "WHERE n.disclosure = 'shared'".to_string(),
        ),
        (
            PathBuf::from("crates/brain-index/migrations/index2/0003_x.sql"),
            "SELECT effective_disclosure(a, b, c, d)".to_string(),
        ),
    ];
    assert_eq!(naming_shared(&planted).len(), 2);
}

/// Every test starts brain through one helper, which gives it a home folder and a launchd of its
/// own: no test can change anything of whoever runs it.
#[test]
fn only_main_rs_names_cargo_bin() {
    let names = |files: &[(PathBuf, String)]| -> Vec<String> {
        files
            .iter()
            .filter(|(path, text)| !path.ends_with("it/main.rs") && text.contains("cargo_bin"))
            .map(|(path, _)| path.display().to_string())
            .collect()
    };
    let mut files = Vec::new();
    rust_files(&root().join("crates/brain/tests"), &mut files);
    assert!(!files.is_empty());
    assert_eq!(names(&files), Vec::<String>::new());
    let stray = [(
        PathBuf::from("crates/brain/tests/it/x.rs"),
        "Command::cargo_bin(\"brain\")".to_string(),
    )];
    assert_eq!(names(&stray), ["crates/brain/tests/it/x.rs"]);
}

/// The pages under `root` beyond the crates' sources: every Markdown file under `docs` at any
/// depth (specs and plans are read on review), and every file under a crate's test fixtures.
fn deep_pages(root: &Path) -> Vec<(PathBuf, String)> {
    fn walk(dir: &Path, md_only: bool, out: &mut Vec<(PathBuf, String)>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, md_only, out);
            } else if !md_only || path.extension().is_some_and(|e| e == "md") {
                let text = String::from_utf8_lossy(&fs::read(&path).unwrap()).into_owned();
                out.push((path, text));
            }
        }
    }
    let mut out = Vec::new();
    walk(&root.join("docs"), true, &mut out);
    for krate in fs::read_dir(root.join("crates")).into_iter().flatten() {
        walk(
            &krate.unwrap().path().join("tests/fixtures"),
            false,
            &mut out,
        );
    }
    out
}

#[test]
fn the_dash_scan_reaches_nested_docs_and_fixtures() {
    let dir = tempfile::tempdir().unwrap();
    let put = |rel: &str, text: &str| {
        let p = dir.path().join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    };
    put("docs/omit/plans/a.md", "a \u{2014} b");
    put("docs/omit/plans/b.txt", "not read \u{2014}");
    put("crates/x/tests/fixtures/s/c.jsonl", "{\"t\": \"\u{2013}\"}");
    let mut found: Vec<String> = deep_pages(dir.path())
        .into_iter()
        .filter(|(_, t)| t.contains(['\u{2013}', '\u{2014}']))
        .map(|(p, _)| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    found.sort();
    assert_eq!(found, ["a.md", "c.jsonl"]);
}

#[test]
fn nothing_a_person_reads_holds_a_dash_or_an_emoji() {
    let bad = |c: char| {
        matches!(c, '\u{2013}' | '\u{2014}' | '\u{2600}'..='\u{27BF}'
            | '\u{2B00}'..='\u{2BFF}' | '\u{1F000}'..='\u{1FAFF}')
    };
    let mut files = Vec::new();
    for krate in fs::read_dir(root().join("crates")).unwrap() {
        let src = krate.unwrap().path().join("src");
        if src.is_dir() {
            rust_files(&src, &mut files);
        }
    }
    files.extend(plugin_files());
    files.extend(meet_sources());
    let mut pages: Vec<PathBuf> = [
        "plugins/meet/Info.plist",
        "README.md",
        "SECURITY.md",
        "ARCHITECTURE.md",
        "mcpb/manifest.json",
    ]
    .iter()
    .map(|page| root().join(page))
    .collect();
    for (dir, ending) in [("pkg/scripts", ""), ("scripts", "sh")] {
        for entry in fs::read_dir(root().join(dir)).unwrap() {
            let path = entry.unwrap().path();
            if ending.is_empty() || path.extension().is_some_and(|e| e == ending) {
                pages.push(path);
            }
        }
    }
    files.extend(pages.into_iter().map(|path| {
        let text = fs::read_to_string(&path).unwrap();
        (path, text)
    }));
    files.extend(deep_pages(&root()));
    assert_eq!(holding(&files, bad), Vec::<String>::new());
    let strays = [
        (PathBuf::from("a"), "a \u{2014} b".to_string()),
        (PathBuf::from("b"), "done \u{2705}".to_string()),
    ];
    assert_eq!(holding(&strays, bad), ["a", "b"]);
}

/// A command file that pre-allows a tool would skip the person's own say-so before it runs.
#[test]
fn no_command_file_pre_allows_a_tool() {
    let allowing = |files: &[(PathBuf, String)]| -> Vec<String> {
        files
            .iter()
            .filter(|(path, text)| {
                path.extension().is_some_and(|e| e == "md") && text.contains("allowed-tools")
            })
            .map(|(path, _)| path.display().to_string())
            .collect()
    };
    let files = plugin_files();
    assert!(files.iter().any(|(path, _)| path.ends_with("setup.md")));
    assert_eq!(allowing(&files), Vec::<String>::new());
    let strays = [
        (
            PathBuf::from("a.md"),
            "---\nallowed-tools: Bash\n---\n".to_string(),
        ),
        (
            PathBuf::from("b.md"),
            "---\n\"allowed-tools\": Bash\n---\n".to_string(),
        ),
    ];
    assert_eq!(allowing(&strays), ["a.md", "b.md"]);
}

/// The spec's one plain line (spec:353), in every page a person reads about what brain sends.
#[test]
fn the_privacy_line_is_on_every_page_about_what_brain_sends() {
    let missing: Vec<&str> = ["README.md", "SECURITY.md", "docs/usage.md"]
        .into_iter()
        .filter(|page| {
            !fs::read_to_string(root().join(page))
                .unwrap()
                .contains("omit looks at usage, never at notes.")
        })
        .collect();
    assert_eq!(missing, Vec::<&str>::new());
}

/// macOS shows a person the signer's own name, so every page that tells them a release is signed
/// names the one they will see, with the team an update is checked against.
#[test]
fn the_signer_a_person_sees_is_named() {
    let team = fs::read_to_string(root().join("crates/brain/src/keys/team_id")).unwrap();
    let signer = format!("Robin Lange (team {})", team.trim());
    let missing: Vec<&str> = ["README.md", "SECURITY.md", "docs/release.md"]
        .into_iter()
        .filter(|page| {
            !fs::read_to_string(root().join(page))
                .unwrap()
                .contains(&signer)
        })
        .collect();
    assert_eq!(missing, Vec::<&str>::new());
}

/// The README is read as what brain does. What is not built is named only under its own heading,
/// until the part that builds it moves it out.
#[test]
fn the_readme_names_unbuilt_parts_only_as_planned() {
    let readme = fs::read_to_string(root().join("README.md")).unwrap();
    let (before, rest) = readme.split_once("\n## Planned, not built\n").unwrap();
    let after = rest.split_once("\n## ").map_or("", |(_, after)| after);
    let now = format!("{before}{after}").to_lowercase();
    let claimed: Vec<&str> = [
        "email",
        "screen",
        "sync",
        "colleague",
        "team shares",
        "relay",
    ]
    .into_iter()
    .filter(|word| now.contains(word))
    .collect();
    assert_eq!(claimed, Vec::<&str>::new());
}

/// A version in the README's "What works today" heading is the workspace's, so the page never
/// says an older release is the current one. With no version there is nothing to keep in step.
fn stale_heading(readme: &str, version: &str) -> Option<String> {
    let heading = readme
        .lines()
        .find(|l| l.starts_with("## What works today"))?;
    let rest = heading.trim_start_matches("## What works today").trim();
    (!rest.is_empty() && rest != format!("({version})")).then(|| heading.to_string())
}

#[test]
fn the_readme_heading_names_no_older_release() {
    let readme = fs::read_to_string(root().join("README.md")).unwrap();
    let ws = toml_at(&root().join("Cargo.toml"));
    let version = ws["workspace"]["package"]["version"].as_str().unwrap();
    assert!(readme.contains("\n## What works today"), "no such heading");
    assert_eq!(stale_heading(&readme, version), None);
}

#[test]
fn a_stale_readme_heading_is_found() {
    assert!(stale_heading("## What works today (0.2.10)\n", "0.4.0").is_some());
    assert!(stale_heading("## What works today (0.4.0)\n", "0.4.0").is_none());
    assert!(stale_heading("## What works today\n", "0.4.0").is_none());
}

/// brain is pre-1.0, and its releases are not flagged as GitHub pre-releases once checked, so
/// the README says the first and not the second.
#[test]
fn the_readme_says_what_stage_brain_is_at() {
    let readme = fs::read_to_string(root().join("README.md")).unwrap();
    let version = toml_at(&root().join("Cargo.toml"))["workspace"]["package"]["version"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(!readme.contains("marked pre-release"));
    assert_eq!(
        version.starts_with("0."),
        readme.contains("brain is pre-1.0 and early."),
        "the README's stage does not match version {version}"
    );
}

/// A release's notes are written from its pull requests, a step that cannot be passed over sees
/// its body hold them, and no job publishes it: that waits for the signed package to be checked.
fn drafted_with_notes(workflow: &str) -> Result<(), String> {
    let docs = YamlLoader::load_from_str(workflow).map_err(|e| e.to_string())?;
    let steps = |job: &str| {
        docs[0]["jobs"][job]["steps"]
            .as_vec()
            .ok_or(format!("{job}: no steps"))
    };
    let lines = |step: &Yaml| -> Vec<String> {
        let run = step["run"].as_str().unwrap_or("");
        let joined = run.replace("\\\n", " ");
        joined.lines().map(|l| l.trim().to_string()).collect()
    };
    let drafted: Vec<String> = steps("draft")?.iter().flat_map(&lines).collect();
    if !drafted
        .iter()
        .any(|l| l.starts_with("notes=$(scripts/release-notes.sh write "))
    {
        return Err("the notes are not written from the pull requests".into());
    }
    if !drafted.iter().any(|l| {
        l.starts_with("gh release create ") && l.contains(" --draft ") && l.contains("$notes\"")
    }) {
        return Err("the draft is not given the notes".into());
    }
    let verify = steps("verify")?;
    let check = verify.iter().position(|s| {
        lines(s) == [r#"scripts/release-notes.sh check "$GITHUB_REF_NAME""#]
            && s["if"].is_badvalue()
            && s["continue-on-error"].is_badvalue()
    });
    if check.is_none() {
        return Err("the draft's body is not checked".into());
    }
    let jobs = docs[0]["jobs"].as_hash().ok_or("no jobs")?;
    let publishes = jobs
        .values()
        .filter_map(|job| job["steps"].as_vec())
        .flatten()
        .flat_map(&lines)
        .any(|l| l.contains("--draft=false"));
    if publishes {
        return Err("the workflow publishes the release".into());
    }
    Ok(())
}

/// The draft waits for a job that starts the build on the last release's data folder, in a step
/// that cannot be passed over.
fn starts_on_the_last_releases_data(workflow: &str) -> Result<(), String> {
    let docs = YamlLoader::load_from_str(workflow).map_err(|e| e.to_string())?;
    let needs = &docs[0]["jobs"]["draft"]["needs"];
    if !needs
        .as_vec()
        .is_some_and(|n| n.iter().any(|j| j.as_str() == Some("upgrade")))
    {
        return Err("the draft does not wait for the upgrade check".into());
    }
    let job = &docs[0]["jobs"]["upgrade"];
    let checks = job["if"].is_badvalue()
        && job["steps"].as_vec().into_iter().flatten().any(|s| {
            s["run"].as_str().is_some_and(|run| {
                run.lines().any(|l| {
                    l.trim() == "bash scripts/upgrade-check.sh a/brain-*/brain b/brain-*/brain"
                })
            }) && s["if"].is_badvalue()
                && s["continue-on-error"].is_badvalue()
        });
    if checks {
        Ok(())
    } else {
        Err("no step starts the build on the last release's data folder".into())
    }
}

#[test]
fn a_release_starts_on_the_last_releases_data() {
    let workflow = fs::read_to_string(root().join(".github/workflows/release.yml")).unwrap();
    assert_eq!(starts_on_the_last_releases_data(&workflow), Ok(()));
}

#[test]
fn a_release_that_skips_the_upgrade_check_is_found() {
    let workflow = fs::read_to_string(root().join(".github/workflows/release.yml")).unwrap();
    let check = "bash scripts/upgrade-check.sh a/brain-*/brain b/brain-*/brain";
    let ignored = format!("{check} || true");
    for (from, to) in [
        ("needs: [attest, upgrade]", "needs: attest"),
        (check, ignored.as_str()),
        ("  upgrade:\n", "  upgrade:\n    if: false\n"),
    ] {
        assert!(workflow.contains(from), "nothing to plant on: {from}");
        let planted = workflow.replace(from, to);
        assert!(
            starts_on_the_last_releases_data(&planted).is_err(),
            "{to} passed"
        );
    }
}

/// A release is verified only when every crate built in and every asset a person gets has passed
/// the notice check, and the Windows archive the check of what it loads, in a step that cannot be
/// passed over.
fn ships_what_it_may(workflow: &str) -> Result<(), String> {
    let docs = YamlLoader::load_from_str(workflow).map_err(|e| e.to_string())?;
    let job = &docs[0]["jobs"]["verify"];
    let runs: Vec<&str> = job["steps"]
        .as_vec()
        .into_iter()
        .flatten()
        .filter(|s| s["if"].is_badvalue() && s["continue-on-error"].is_badvalue())
        .filter_map(|s| s["run"].as_str())
        .collect();
    if !job["if"].is_badvalue() {
        return Err("the verify job can be passed over".into());
    }
    for check in [
        "python3 -I ../scripts/check-notices.py crates\n",
        "python3 -I ../scripts/check-notices.py files ./*.tar.gz ./*.mcpb \\\n  \"pkg/brain-component.pkg/Payload/Library/Application Support/nz.omit.brain/bin/brain-current\"\n",
        "tar -xzf \"brain-$version-x86_64-pc-windows-msvc.tar.gz\" -C windows\npython3 -I ../scripts/windows-runtime.py \"windows/brain-$version\"\n",
    ] {
        if !runs.iter().any(|run| run.contains(check)) {
            return Err(format!("verify does not run {check}"));
        }
    }
    Ok(())
}

#[test]
fn a_release_ships_what_it_may() {
    let workflow = fs::read_to_string(root().join(".github/workflows/release.yml")).unwrap();
    assert_eq!(ships_what_it_may(&workflow), Ok(()));
}

#[test]
fn a_release_that_skips_a_check_of_what_ships_is_found() {
    let workflow = fs::read_to_string(root().join(".github/workflows/release.yml")).unwrap();
    for (from, to) in [
        (
            "check-notices.py crates\n",
            "check-notices.py crates || true\n",
        ),
        ("files ./*.tar.gz ./*.mcpb", "files ./*.tar.gz"),
        ("bin/brain-current\"\n", "bin/brain-current\" || true\n"),
        (
            "windows-runtime.py \"windows/brain-$version\"\n",
            "windows-runtime.py \"windows/brain-$version\" || true\n",
        ),
        ("brain-$version-x86_64-pc-windows-msvc.tar.gz", "old.tar.gz"),
        ("  verify:\n", "  verify:\n    if: false\n"),
    ] {
        assert!(workflow.contains(from), "nothing to plant on: {from}");
        let planted = workflow.replace(from, to);
        assert!(ships_what_it_may(&planted).is_err(), "{to} passed");
    }
}

/// A release signs the ONNX Runtime it built itself: nothing checks what a cache holds, so the
/// models, which the build checks by hash, are the only thing release.yml takes from one.
fn builds_its_own_runtime(workflow: &str) -> Result<(), String> {
    if workflow.contains("ORT_BUILT") {
        return Err("a kept ONNX Runtime can be packed".into());
    }
    let docs = YamlLoader::load_from_str(workflow).map_err(|e| e.to_string())?;
    let jobs = docs[0]["jobs"].as_hash().ok_or("no jobs")?;
    for step in jobs
        .values()
        .filter_map(|job| job["steps"].as_vec())
        .flatten()
    {
        let uses = step["uses"].as_str().unwrap_or("");
        if uses.contains("cache") && step["with"]["path"].as_str() != Some(".model-cache") {
            return Err(format!("{uses} keeps more than the models"));
        }
    }
    Ok(())
}

#[test]
fn a_release_builds_its_own_runtime() {
    let workflow = fs::read_to_string(root().join(".github/workflows/release.yml")).unwrap();
    assert_eq!(builds_its_own_runtime(&workflow), Ok(()));
}

#[test]
fn a_release_that_takes_its_runtime_from_a_cache_is_found() {
    let workflow = fs::read_to_string(root().join(".github/workflows/release.yml")).unwrap();
    let models = "path: .model-cache\n";
    for (from, to) in [
        (models, "path: .ort-built\n"),
        (
            models,
            "path: |\n            .model-cache\n            .ort-built\n",
        ),
        ("    env:\n", "    env:\n      ORT_BUILT: kept\n"),
    ] {
        assert!(workflow.contains(from), "nothing to plant on: {from}");
        let planted = workflow.replacen(from, to, 1);
        assert!(builds_its_own_runtime(&planted).is_err(), "{to} passed");
    }
}

// ll-core reads the 33 MB bge-small model from LL_MODELS_DIR at run time and curls it when it is
// missing, so a test job that does not restore that folder fetches it again on every run.
fn caches_the_models_folder(workflow: &str) -> Result<(), String> {
    let docs = YamlLoader::load_from_str(workflow).map_err(|e| e.to_string())?;
    let job = &docs[0]["jobs"]["test"];
    let dir = job["env"]["LL_MODELS_DIR"]
        .as_str()
        .ok_or("the test job does not set LL_MODELS_DIR")?;
    let cached = job["steps"]
        .as_vec()
        .into_iter()
        .flatten()
        .filter(|s| {
            s["uses"]
                .as_str()
                .is_some_and(|u| u.starts_with("actions/cache@"))
        })
        .filter_map(|s| s["with"]["path"].as_str())
        .any(|path| dir.contains(path));
    if cached {
        Ok(())
    } else {
        Err(format!("no cache step restores {dir}"))
    }
}

#[test]
fn the_test_job_restores_the_models_folder() {
    let workflow = fs::read_to_string(root().join(".github/workflows/ci.yml")).unwrap();
    assert_eq!(caches_the_models_folder(&workflow), Ok(()));
}

#[test]
fn a_test_job_that_refetches_the_model_is_found() {
    let workflow = fs::read_to_string(root().join(".github/workflows/ci.yml")).unwrap();
    let dir = "LL_MODELS_DIR: ${{ github.workspace }}/.model-cache/models";
    assert!(workflow.contains(dir), "nothing to plant on");
    let unset = workflow.replace(dir, "LL_UNRELATED: 1");
    assert!(caches_the_models_folder(&unset).is_err());
    let elsewhere = workflow.replace(dir, "LL_MODELS_DIR: ${{ github.workspace }}/.elsewhere");
    assert!(caches_the_models_folder(&elsewhere).is_err());
}

/// The test job's model cache falls back to the one main saved under the key before, and does so
/// before cargo runs, in a step that cannot be passed over. ll-core's build fetches the reranker when it is not there and fails on a bad
/// answer, so a new key alone starts every system with that download.
fn falls_back_to_the_saved_models(workflow: &str) -> Result<(), String> {
    let docs = YamlLoader::load_from_str(workflow).map_err(|e| e.to_string())?;
    let steps = docs[0]["jobs"]["test"]["steps"]
        .as_vec()
        .ok_or("test: no steps")?;
    let falls_back = steps
        .iter()
        .take_while(|s| !s["run"].as_str().is_some_and(|r| r.contains("cargo ")))
        .filter(|s| {
            s["uses"]
                .as_str()
                .is_some_and(|u| u.starts_with("actions/cache@"))
                && s["if"].is_badvalue()
                && s["continue-on-error"].is_badvalue()
        })
        .map(|s| &s["with"])
        .filter(|with| with["path"].as_str() == Some(".model-cache"))
        // A step that only looks says whether a cache is there and restores none of it.
        .filter(|with| with["lookup-only"].is_badvalue())
        .filter_map(|with| with["restore-keys"].as_str())
        .any(|keys| keys.lines().any(|k| k.trim() == SAVED_MODELS));
    if falls_back {
        Ok(())
    } else {
        Err(format!(
            "the model cache does not fall back to {SAVED_MODELS}"
        ))
    }
}

const SAVED_MODELS: &str = "ll-core-models-0.2.3-bge-small";

#[test]
fn the_test_job_falls_back_to_the_models_main_saved() {
    let workflow = fs::read_to_string(root().join(".github/workflows/ci.yml")).unwrap();
    assert_eq!(falls_back_to_the_saved_models(&workflow), Ok(()));
    let line = format!("          restore-keys: {SAVED_MODELS}\n");
    assert!(workflow.contains(&line), "nothing to plant on");
    for planted in ["", "          restore-keys: ll-core-models-0.2.2\n"] {
        let planted = workflow.replace(&line, planted);
        assert!(falls_back_to_the_saved_models(&planted).is_err());
    }
    let end = workflow.find(&line).unwrap() + line.len();
    let start = workflow[..end]
        .rfind("      - uses: actions/cache@")
        .unwrap();
    let step = &workflow[start..end];
    for passed_over in [
        "if: false",
        "continue-on-error: true",
        "  lookup-only: true",
    ] {
        let planted = workflow.replace(step, &format!("{step}        {passed_over}\n"));
        assert!(
            falls_back_to_the_saved_models(&planted).is_err(),
            "{passed_over} passed"
        );
    }
    let clippy = "      - run: cargo clippy --workspace --all-targets --locked -- -D warnings\n";
    assert!(workflow.contains(clippy), "nothing to plant on");
    let late = workflow
        .replace(step, "")
        .replace(clippy, &format!("{clippy}{step}"));
    assert!(late.contains(step), "nothing to plant on");
    assert!(falls_back_to_the_saved_models(&late).is_err());
}

const FETCH_MODELS: &str = r#"scripts/fetch-models.sh "$LL_MODELS_DIR""#;

/// The test job stages bge-small after the cache is restored and before the first test runs, in a
/// step that cannot be passed over. A restored cache is no proof it is there: one saved without it
/// hits on every run, and then each test home downloads its own, where one reset fails the test.
fn stages_the_model_before_the_tests(workflow: &str) -> Result<(), String> {
    let docs = YamlLoader::load_from_str(workflow).map_err(|e| e.to_string())?;
    let steps = docs[0]["jobs"]["test"]["steps"]
        .as_vec()
        .ok_or("test: no steps")?;
    let staged = steps
        .iter()
        .position(|s| {
            s["run"].as_str().map(str::trim) == Some(FETCH_MODELS)
                && s["if"].is_badvalue()
                && s["continue-on-error"].is_badvalue()
        })
        .ok_or("the test job does not stage the model")?;
    let restored = steps
        .iter()
        .position(|s| s["with"]["path"].as_str() == Some(".model-cache"))
        .ok_or("the test job restores no model cache")?;
    let tested = steps
        .iter()
        .position(|s| {
            s["run"]
                .as_str()
                .is_some_and(|r| r.contains("cargo nextest run"))
        })
        .ok_or("the test job runs no tests")?;
    if restored < staged && staged < tested {
        Ok(())
    } else {
        Err("the model is not staged between the cache and the tests".into())
    }
}

#[test]
fn the_test_job_stages_the_model_before_the_tests() {
    let workflow = fs::read_to_string(root().join(".github/workflows/ci.yml")).unwrap();
    assert_eq!(stages_the_model_before_the_tests(&workflow), Ok(()));
    let step = format!("        run: {FETCH_MODELS}\n");
    assert!(workflow.contains(&step), "nothing to plant on");
    let skipped = format!("        if: false\n{step}");
    for planted in ["        run: true\n", skipped.as_str()] {
        let planted = workflow.replace(&step, planted);
        assert!(stages_the_model_before_the_tests(&planted).is_err());
    }
    let late = workflow.replace(&step, "        run: true\n").replace(
        "      - run: cargo test --doc --workspace --locked\n",
        &format!("      - run: {FETCH_MODELS}\n"),
    );
    assert!(late.contains(FETCH_MODELS), "nothing to plant on");
    assert!(stages_the_model_before_the_tests(&late).is_err());
    let toolchain = "      - name: Toolchain\n";
    let early = workflow.replace(&step, "        run: true\n").replacen(
        toolchain,
        &format!("      - run: {FETCH_MODELS}\n{toolchain}"),
        1,
    );
    assert!(early.contains(FETCH_MODELS), "nothing to plant on");
    assert!(stages_the_model_before_the_tests(&early).is_err());
}

#[test]
fn a_release_is_drafted_with_notes() {
    let workflow = fs::read_to_string(root().join(".github/workflows/release.yml")).unwrap();
    assert_eq!(drafted_with_notes(&workflow), Ok(()));
}

#[test]
fn a_release_published_without_notes_is_found() {
    let workflow = fs::read_to_string(root().join(".github/workflows/release.yml")).unwrap();
    let check = r#"run: scripts/release-notes.sh check "$GITHUB_REF_NAME""#;
    let passed_over = format!("continue-on-error: true\n        {check}");
    let ignored = format!("{check} || true");
    for (from, to) in [
        ("notes=$(scripts/release-notes.sh write ", "notes=$(echo "),
        ("$notes\" dist/*", "\" dist/*"),
        (" --draft --verify-tag", " --verify-tag"),
        (check, "run: 'true'"),
        (check, ignored.as_str()),
        (check, passed_over.as_str()),
    ] {
        assert!(workflow.contains(from), "nothing to plant on: {from}");
        let planted = workflow.replace(from, to);
        assert!(drafted_with_notes(&planted).is_err(), "{to} passed");
    }
    let publishing = format!(
        "{workflow}      - run: gh release edit \"$GITHUB_REF_NAME\" --draft=false --prerelease\n"
    );
    assert!(
        drafted_with_notes(&publishing).is_err(),
        "a publish step passed"
    );
}

/// The limits in `page` that no test pins: a bullet naming none in its closing brackets, and a
/// name there that is no `#[test]` in `sources`.
fn unpinned(page: &str, sources: &[String]) -> Vec<String> {
    let is_test = |name: &str| {
        let head = format!("fn {name}(");
        sources.iter().any(|text| {
            text.match_indices(&head).any(|(at, _)| {
                let above = text[..at].rsplit("\n\n").next().unwrap_or_default();
                above.contains("#[test]")
            })
        })
    };
    let mut out = Vec::new();
    for bullet in page.lines().filter(|l| l.starts_with("- ")) {
        let names: Vec<&str> = bullet
            .trim_end()
            .strip_suffix(')')
            .and_then(|b| b.rsplit_once("(`"))
            .map(|(_, names)| names.trim_end_matches('`').split("`, `").collect())
            .unwrap_or_default();
        if names.is_empty() {
            out.push(format!("names no test: {bullet}"));
        }
        out.extend(
            names
                .iter()
                .filter(|name| !is_test(name))
                .map(|name| format!("no such test: {name}")),
        );
    }
    out
}

#[test]
fn a_limit_without_its_test_is_found() {
    let sources = ["#[test]\nfn kept() {}\n\nfn not_a_test() {}\n".to_string()];
    let page = "# Limits\n\nA line.\n\n- One. (`kept`)\n- Two.\n- Three. (`gone`, `not_a_test`)\n";
    assert_eq!(
        unpinned(page, &sources),
        [
            "names no test: - Two.",
            "no such test: gone",
            "no such test: not_a_test"
        ]
    );
}

#[test]
fn every_limit_names_a_test_that_exists() {
    let limits = fs::read_to_string(root().join("docs/limits.md")).unwrap();
    assert!(limits.lines().any(|l| l.starts_with("- ")), "no limits");
    let mut files = Vec::new();
    let mut dirs = vec![root().join("crates")];
    while let Some(dir) = dirs.pop() {
        for path in fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()) {
            if path.is_dir() && !path.ends_with("target") {
                dirs.push(path);
            } else if path.extension().is_some_and(|e| e == "rs") {
                files.push(fs::read_to_string(path).unwrap());
            }
        }
    }
    assert_eq!(unpinned(&limits, &files), Vec::<String>::new());
}

/// The release job checks the macOS build against what an installed brain asks of an update
/// (brain_platform::codesign::developer_id, with brain's own identifier for brain), so a build the
/// release passes is a build every Mac takes. Both scripts write the team as `\"$team\"`.
#[test]
fn the_release_checks_what_an_update_checks() {
    let developer_id = brain_platform::codesign::developer_id("$team").replace('"', "\\\"");
    for file in ["scripts/sign-macos.sh", ".github/workflows/release.yml"] {
        let text = fs::read_to_string(root().join(file)).unwrap();
        assert!(
            text.contains(&format!("developer_id=\"{developer_id}\"")),
            "{file} does not ask for {developer_id}"
        );
        assert!(
            text.contains(r#"-R=identifier \"nz.omit.brain\" and $developer_id"#),
            "{file} does not ask for brain's identifier"
        );
    }
}

/// A command file has the assistant put a person's answers on a command line, where a shell
/// still runs `$(...)` and backticks inside double quotes.
#[test]
fn no_command_file_puts_an_answer_in_double_quotes() {
    let doubling = |files: &[(PathBuf, String)]| -> Vec<String> {
        files
            .iter()
            .filter(|(path, text)| {
                path.extension().is_some_and(|e| e == "md") && text.contains("\"<")
            })
            .map(|(path, _)| path.display().to_string())
            .collect()
    };
    assert_eq!(doubling(&plugin_files()), Vec::<String>::new());
    let stray = [(PathBuf::from("a.md"), "`--me \"<name>\"`".to_string())];
    assert_eq!(doubling(&stray), ["a.md"]);
}

/// Every Swift source of brain-meet, with its text.
fn meet_sources() -> Vec<(PathBuf, String)> {
    let mut files = Vec::new();
    for target in fs::read_dir(root().join("plugins/meet/Sources")).expect("plugins/meet") {
        for entry in fs::read_dir(target.unwrap().path()).unwrap() {
            let path = entry.unwrap().path();
            let text = fs::read_to_string(&path).unwrap();
            files.push((path, text));
        }
    }
    files
}

/// Each source of brain-meet that could reach the network, or start another program anywhere but
/// where it plays the sound `check` listens for.
fn reaching_out(files: &[(PathBuf, String)]) -> Vec<String> {
    const NETWORK: [&str; 9] = [
        "URLSession",
        "NSURLConnection",
        "import Network",
        "NWConnection",
        "NWListener",
        "CFSocket",
        "CFStream",
        "http://",
        "https://",
    ];
    let mut found = Vec::new();
    for (path, text) in files {
        let name = path.file_name().unwrap().to_string_lossy();
        for word in NETWORK {
            if text.contains(word) {
                found.push(format!("{name}: {word}"));
            }
        }
        for word in [
            "Process.run",
            "Process.launchedProcess",
            "NSTask",
            "popen(",
            "posix_spawn",
            "system(",
        ] {
            if text.contains(word) {
                found.push(format!("{name}: {word}"));
            }
        }
        // One program is started, by `main.swift`, to play the sound `check` listens for.
        let started = text.matches("Process()").count();
        let allowed = usize::from(name == "main.swift" && text.contains("\"/usr/bin/afplay\""));
        if started > allowed {
            found.push(format!("{name}: starts a program"));
        }
    }
    found
}

/// What brain-meet fetches is the speaker models and Apple's speech assets, both through the
/// libraries; its own code sends no audio and no text anywhere.
#[test]
fn brain_meet_names_no_network_client() {
    assert_eq!(reaching_out(&meet_sources()), Vec::<String>::new());
    let strays = [
        ("A.swift", "URLSession.shared.data(from: u)"),
        ("B.swift", "import Network"),
        ("C.swift", "let p = Process()"),
        ("main.swift", "\"/usr/bin/afplay\" let p = Process()"),
        ("main.swift", "\"/usr/bin/afplay\" Process() Process()"),
        ("main.swift", "let p = Process()"),
        ("D.swift", "try Process.run(u, arguments: [])"),
        ("E.swift", "system(\"curl x\") posix_spawn"),
    ]
    .map(|(name, text)| (PathBuf::from(name), text.to_string()));
    assert_eq!(
        reaching_out(&strays),
        [
            "A.swift: URLSession",
            "B.swift: import Network",
            "C.swift: starts a program",
            "main.swift: starts a program",
            "main.swift: starts a program",
            "D.swift: Process.run",
            "E.swift: posix_spawn",
            "E.swift: system(",
        ]
    );
}

/// Help answers what the person is doing, and is not a list of commands.
#[test]
fn the_help_command_text_names_at_most_one_command() {
    let named = |text: &str| -> std::collections::BTreeSet<String> {
        ["/brain:", "{{brain}}"]
            .iter()
            .flat_map(|mark| {
                text.match_indices(mark).map(|(at, _)| {
                    text[at..]
                        .split(['`', ' ', '\n', ',', '.'])
                        .next()
                        .unwrap_or_default()
                        .to_string()
                })
            })
            .collect()
    };
    let help = plugin_files()
        .into_iter()
        .find(|(path, _)| path.ends_with("help.md"))
        .expect("plugin/help.md")
        .1;
    assert!(named(&help).len() <= 1, "{:?}", named(&help));
    assert_eq!(
        named("/brain:setup, then /brain:tutorial or /brain:setup.").len(),
        2
    );
}

/// The key rule as of `RULES`: what `rule_pin` read when the two were last looked at together.
const RULE_PIN: (u32, &str) = (
    14,
    "0fd5c27308e2680db1ed68523962877043b3bf70215647c396b903766cc76ec8",
);

/// `RULES` as `disclosure.rs` declares it, and the SHA-256 of its key rule: the shapes through
/// the code that reads them, comments included, with LF line ends.
fn rule_pin(source: &str) -> (u32, String) {
    let source = source.replace("\r\n", "\n");
    let from = source
        .find("/// The credential shapes brain knows")
        .expect("where the key rule starts");
    let to = source
        .find("/// The frontmatter of a note brain wrote")
        .expect("where the key rule ends");
    let rules = source
        .split_once("pub const RULES: u32 = ")
        .and_then(|(_, rest)| rest.split_once(';'))
        .and_then(|(n, _)| n.parse().ok())
        .expect("RULES");
    let hash = Sha256::digest(&source.as_bytes()[from..to]);
    (rules, hash.iter().map(|b| format!("{b:02x}")).collect())
}

#[test]
fn a_change_to_the_key_rule_comes_with_rules() {
    let source = fs::read_to_string(root().join("crates/brain-note/src/disclosure.rs")).unwrap();
    let (rules, hash) = rule_pin(&source);
    assert_eq!(
        (rules, hash.as_str()),
        RULE_PIN,
        "the key rule or RULES changed. If any text can now be judged differently, raise RULES in \
         disclosure.rs, so an index built before rereads every note. Then set RULE_PIN to \
         ({rules}, \"{hash}\"), with the new RULES"
    );
}

#[test]
fn the_pin_moves_with_the_rule_and_with_rules() {
    let source = "/// The credential shapes brain knows\nr\"a\"\n\
                  /// The frontmatter of a note brain wrote\npub const RULES: u32 = 3;\n";
    let pin = rule_pin(source);
    assert_ne!(rule_pin(&source.replace("r\"a\"", "r\"b\"")).1, pin.1);
    assert_ne!(rule_pin(&source.replace("= 3", "= 4")).0, pin.0);
    assert_eq!(rule_pin(&source.replace('\n', "\r\n")), pin);
}

/// Specs dated on or after this day say how they serve VISION.md. Earlier ones predate it.
const VISION_FROM: &str = "2026-12-02";

/// The specs in `dir` whose file name starts with a date on or after `VISION_FROM` and that have
/// no `## Vision` heading with a line of text under it before the next heading.
fn specs_without_vision(dir: &Path) -> Vec<String> {
    let mut missing = Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let dated = name.len() > 11
            && name.is_char_boundary(10)
            && name.as_bytes()[10] == b'-'
            && name[..10].bytes().enumerate().all(|(i, b)| {
                if i == 4 || i == 7 {
                    b == b'-'
                } else {
                    b.is_ascii_digit()
                }
            });
        if !dated || !name.ends_with(".md") || &name[..10] < VISION_FROM {
            continue;
        }
        let text = fs::read_to_string(&path).unwrap();
        let mut in_vision = false;
        let mut said_something = false;
        for line in text.lines() {
            if line.starts_with('#') {
                in_vision = line.trim_end() == "## Vision";
            } else if in_vision && !line.trim().is_empty() {
                said_something = true;
            }
        }
        if !said_something {
            missing.push(name);
        }
    }
    missing.sort();
    missing
}

#[test]
fn a_dated_spec_without_a_vision_section_is_caught() {
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, text: &str| fs::write(dir.path().join(name), text).unwrap();
    write("2026-12-02-none.md", "# A\n\n## Intent\n\nx\n");
    write("2026-12-03-empty.md", "# A\n\n## Vision\n\n## Next\n\nx\n");
    write("2027-01-04-blank-at-end.md", "# A\n\n## Vision\n\n\n");
    write(
        "2026-12-05-ok.md",
        "# A\n\n## Vision\n\nServes: no commands.\n\n## Next\n",
    );
    write(
        "2026-12-06-ok-at-end.md",
        "# A\n\n## Vision\nServes: local first.",
    );
    write(
        "2026-12-07-crlf.md",
        "# A\r\n\r\n## Vision\r\n\r\nServes it.\r\n",
    );
    write("2026-11-30-old.md", "# A\n");
    write("undated.md", "# A\n");
    write("2026-12-09-notes.txt", "not a spec\n");
    assert_eq!(
        specs_without_vision(dir.path()),
        [
            "2026-12-02-none.md",
            "2026-12-03-empty.md",
            "2027-01-04-blank-at-end.md"
        ]
    );
}

#[test]
fn every_spec_from_the_vision_date_says_how_it_serves_the_vision() {
    let missing: Vec<String> = ["docs/specs", "docs/omit/specs"]
        .iter()
        .flat_map(|dir| specs_without_vision(&root().join(dir)))
        .collect();
    assert_eq!(
        missing,
        Vec::<String>::new(),
        "each spec dated {VISION_FROM} or later needs a `## Vision` section: the VISION.md \
         principles it serves, and any it bends with why"
    );
}

#[test]
fn every_store_schema_has_a_fixture() {
    let source = fs::read_to_string(root().join("crates/brain-index/src/store.rs")).unwrap();
    let schemas = source
        .matches("include_str!(\"../migrations/store/")
        .count();
    let dir = root().join("crates/brain-index/tests/fixtures/store");
    let numbers: Vec<usize> = fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| {
            let name = e.unwrap().file_name().to_string_lossy().into_owned();
            name.strip_suffix(".sql")?.parse().ok()
        })
        .collect();
    assert_eq!(numbers.iter().max().copied(), Some(schemas), "{numbers:?}");
    for n in 1..=schemas {
        assert!(numbers.contains(&n), "no fixture store/{n}.sql");
    }
}

/// What a person told brain lives in these tables and columns of the store; no pass reads it again.
const TOLD: &[&str] = &[
    "owner",
    "confirmed",
    "confirmed_hash",
    "confirmed_for",
    "review",
    "kept",
    "status",
    "status_at",
    "ids",
    "history",
    "confirmed_words",
    "supersessions",
    "people",
    "person_names",
    "person_facts",
];

/// Whether a store migration does anything but add: a statement may only create, add a column,
/// insert a row that replaces none, or update columns no person told. A trigger is refused: what
/// it does later is not a migration's to decide.
fn removes_told(sql: &str) -> bool {
    let sql: String = sql
        .lines()
        .map(|l| l.split_once("--").map_or(l, |(code, _)| code))
        .collect::<Vec<_>>()
        .join("\n")
        .to_lowercase();
    sql.split(';').any(|statement| {
        let words: Vec<&str> = statement
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .filter(|w| !w.is_empty())
            .collect();
        let adds = match words.first() {
            None | Some(&"create") => true,
            // `alter table [schema.]name add`.
            Some(&"alter") => words.get(3..5).is_some_and(|w| w.contains(&"add")),
            Some(&"insert") => {
                matches!(words.get(1..3), Some(["into", _] | ["or", "ignore"]))
                    && !words.contains(&"update")
            }
            Some(&"update") => {
                !matches!(words.get(1..3), Some(["or", w]) if *w != "ignore")
                    && !words.iter().any(|w| TOLD.contains(w))
            }
            Some(_) => false,
        };
        !adds
    })
}

#[test]
fn store_migrations_only_add() {
    let dir = root().join("crates/brain-index/migrations/store");
    let mut seen = 0;
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let sql = fs::read_to_string(&path).unwrap();
        assert!(
            !removes_told(&sql),
            "{} removes what was told",
            path.display()
        );
        seen += 1;
    }
    assert!(seen > 0);
}

/// The two partial indexes `brain-index` builds when a writer starts, outside the migrations so
/// a release that has the store at its schema version keeps reading it.
fn names_a_due_index(sql: &str) -> bool {
    ["notes_review", "notes_said"]
        .iter()
        .any(|n| sql.contains(n))
}

#[test]
fn due_index_names_are_reserved_outside_migration_files() {
    fn walk(dir: &Path, seen: &mut usize) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, seen);
            } else {
                *seen += 1;
                let sql = fs::read_to_string(&path).unwrap();
                assert!(
                    !names_a_due_index(&sql),
                    "{} names an index the store builds at a writer's start",
                    path.display()
                );
            }
        }
    }
    let mut seen = 0;
    for krate in fs::read_dir(root().join("crates")).unwrap() {
        let dir = krate.unwrap().path().join("migrations");
        if dir.is_dir() {
            walk(&dir, &mut seen);
        }
    }
    assert!(seen > 0, "no migration was read");
    assert!(names_a_due_index("CREATE INDEX notes_said ON notes(said);"));
}

#[test]
fn a_migration_that_loses_what_was_told_is_caught() {
    for planted in [
        "ALTER TABLE notes DROP COLUMN owner;",
        "alter table notes rename column review to r;",
        "UPDATE notes SET owner = NULL;",
        "DELETE FROM history WHERE 1;",
        "DELETE FROM notes;",
        "CREATE TABLE x (a TEXT);\nDROP TABLE supersessions;",
        "DELETE FROM main.notes;",
        "DELETE FROM vaults;",
        "REPLACE INTO notes(id) VALUES ('x');",
        "INSERT OR REPLACE INTO notes(id) VALUES ('x');",
        "WITH x AS (SELECT 1) UPDATE notes SET owner = NULL;",
        "INSERT INTO notes(id) VALUES ('x') ON CONFLICT(id) DO UPDATE SET owner = NULL;",
        "INSERT INTO confirmed_words(note, title, body) VALUES ('x', '', '')
         ON CONFLICT(note) DO UPDATE SET body = '';",
        "CREATE TRIGGER t AFTER INSERT ON notes BEGIN DELETE FROM history; END;",
        "UPDATE OR REPLACE notes SET path = 'a.md', here = 1, missed = 0;",
        "ALTER TABLE notes RENAME COLUMN owner TO add;",
        "UPDATE person_facts SET state = 'granted';",
        "UPDATE people SET kind = 'self';",
        "UPDATE person_names SET folded = '';",
    ] {
        assert!(removes_told(planted), "{planted}");
    }
    for fine in [
        "ALTER TABLE notes ADD COLUMN x TEXT;",
        "UPDATE notes SET size = 0;",
        "INSERT INTO meta(key, value) VALUES ('a', 'b');",
        "INSERT OR IGNORE INTO meta(key, value) VALUES ('a', 'b');",
        "ALTER TABLE main.notes ADD COLUMN y TEXT;",
        "UPDATE OR IGNORE notes SET size = 0;",
        "INSERT INTO meta(key, value) VALUES ('a', 'b') ON CONFLICT DO NOTHING;",
        "-- drop nothing\nCREATE INDEX a ON notes(path);",
    ] {
        assert!(!removes_told(fine), "{fine}");
    }
}

#[test]
fn visibility_doc_names_the_shared_folder() {
    let doc = fs::read_to_string(root().join("docs/visibility.md")).unwrap();
    assert!(doc.contains("shared folder"), "no shared folder named");
    assert!(!doc.contains("shared by default"));
}

const REACHES_OUT: [&str; 15] = [
    "std::net",
    "std::os::unix::net",
    "UnixStream",
    "UnixListener",
    "TcpStream",
    "TcpListener",
    "UdpSocket",
    "reqwest",
    "ureq",
    "hyper",
    "self_update",
    "Command::",
    "embed",
    "rerank",
    "ll_core",
];

/// What answers whether brain may record is a local read: no file of it names a way to the
/// network, to a model or to another program.
fn reaches_out(code: &str) -> Option<&'static str> {
    REACHES_OUT.into_iter().find(|word| code.contains(word))
}

/// Joins by meaning are held until a join check passes the opposites gate in brain-index's
/// `profiles_measure` tests. So no other source file reaches the profile module, `pub mod
/// profiles;` aside, and the module (`profiles.rs` and its children) holds no float literal, no
/// constant but the spec's two floors and text, and no call of `cluster`. The change that brings a check lifts this rule.
fn holds_a_join(path: &Path, code: &str) -> Option<String> {
    let module = in_profiles(path);
    let declares_a_constant = |line: &str| {
        let words: Vec<&str> = line.split_whitespace().collect();
        let declared = words
            .windows(2)
            .find(|w| ["const", "static"].contains(&w[0]))
            .map(|w| w[1].trim_end_matches(':'));
        let typed = line.split('=').next().unwrap_or(line);
        let ty = typed
            .split_once(':')
            .map_or("", |t| t.1)
            .replace("static", "");
        let text: String = ty
            .chars()
            .filter(|c| !"&'[](),; ".contains(*c) && !c.is_ascii_digit())
            .collect();
        !words.contains(&"fn")
            && (text.is_empty() || !text.replace("str", "").is_empty())
            && declared.is_some_and(|name| !["MIN_WORDS", "MIN_CHARS_UNSPACED"].contains(&name))
    };
    let calls_cluster = |line: &str| names(line, "cluster").any(|i| !line[..i].ends_with("fn "));
    code.lines()
        .map(str::trim)
        .filter(|line| !line.starts_with("//"))
        .find(|line| {
            if module {
                calls_cluster(line) || float_literal(line) || declares_a_constant(line)
            } else {
                names(line, "profiles").next().is_some() && *line != "pub mod profiles;"
            }
        })
        .map(String::from)
}

/// The profile module: `profiles.rs` and any child module under `profiles/`.
fn in_profiles(path: &Path) -> bool {
    let src = Path::new("crates/brain-index/src");
    path.ends_with(src.join("profiles.rs"))
        || path.ancestors().any(|a| a.ends_with(src.join("profiles")))
}

/// Where `word` stands in `line` as a whole identifier.
fn names<'a>(line: &'a str, word: &'a str) -> impl Iterator<Item = usize> + 'a {
    let ident = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    line.match_indices(word).map(|(i, _)| i).filter(move |&i| {
        !ident(line[..i].chars().next_back()) && !ident(line[i + word.len()..].chars().next())
    })
}

/// A number written as a float: `0.74`, `3.`, `74e-2`, `7f32`. A tuple index (`pair.1.0`), a range
/// (`0..n`), a hex number and an integer suffix (`4usize`) are not.
fn float_literal(line: &str) -> bool {
    let b = line.as_bytes();
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
    (0..b.len()).any(|i| {
        let tuple_index = i > 0 && b[i - 1] == b'.' && !(i > 1 && b[i - 2] == b'.');
        if !b[i].is_ascii_digit() || (i > 0 && word(b[i - 1])) || tuple_index {
            return false;
        }
        let end = (i..b.len()).find(|&j| !word(b[j])).unwrap_or(b.len());
        let digits = (i..end)
            .find(|&j| !(b[j].is_ascii_digit() || b[j] == b'_'))
            .unwrap_or(end);
        let suffix = &line[digits..end];
        let after = b.get(end).copied();
        let point = after == Some(b'.')
            && !b
                .get(end + 1)
                .is_some_and(|&c| c == b'.' || c == b'_' || c.is_ascii_alphabetic());
        let exponent = suffix.starts_with(['e', 'E'])
            && (suffix.len() > 1 || matches!(after, Some(b'-' | b'+')));
        point || exponent || ["f32", "f64"].contains(&suffix)
    })
}

#[test]
fn profiles_hold_no_join() {
    let mut files = Vec::new();
    for krate in fs::read_dir(root().join("crates")).unwrap() {
        let src = krate.unwrap().path().join("src");
        if src.is_dir() {
            rust_files(&src, &mut files);
        }
    }
    let module = root().join("crates/brain-index/src/profiles.rs");
    assert!(files.iter().any(|(p, _)| *p == module));
    for (path, code) in &files {
        assert_eq!(holds_a_join(path, code), None, "{}", path.display());
    }
    for planted in [
        "pub const JOIN_BOUND: f32 = 0.74;",
        "const SHARE: f64 = 0.4;",
        "static B: f32 = 0.7;",
        "let b = 74f32 / 100f32;",
        "pub const JOIN_BOUND_PERMILLE: u16 = 740;",
        "static mut SHARE_PERCENT: u8 = 40;",
        "const B: &str = \"0.74\";",
        "const BOUNDS: &[(&str, u16)] = &[(\"text-voice\", 740)];",
        "if (..0.74).contains(&c) {",
        "match c { ..0.74 => false, _ => true }",
        "const B: (f32, f64) = (BOUND, SHARE);",
        "fn bound() -> f32 { 0.74 }",
        "let b = 74e-2;",
        "let b = PERMILLE as f32 / 1e3;",
        "pub fn patterns(l: &[(Line, Vec<f32>)]) -> Vec<Cluster> { cluster(l, b, s) }",
        "pub fn bound() -> f32 { 37. / 50. }",
        "let j = cluster;",
        "let mut cluster = found.pop();",
        "for cluster in &mut found {",
        "std::mem::take(&mut cluster(l, b, s))",
    ] {
        assert!(holds_a_join(&module, planted).is_some(), "{planted}");
    }
    let child = root().join("crates/brain-index/src/profiles/pass.rs");
    for planted in [
        "pub const JOIN_BOUND: f32 = 0.74;",
        "let found = super::cluster(&lines, JOIN_BOUND, s);",
    ] {
        assert!(holds_a_join(&child, planted).is_some(), "{planted}");
    }
    assert!(!in_profiles(
        &root().join("crates/brain-index/src/people/mod.rs")
    ));
    let other = root().join("crates/brain/src/daemon.rs");
    for planted in [
        "let c = profiles::cluster(&l, b, s);",
        "use brain_index::profiles::{cluster, Line};",
        "pub use profiles::cluster as patterns_of;",
        "use crate::profiles::{\n    Line,\n    cluster,\n};",
        "pub use profiles::*;",
        "pub use profiles as patterns;",
        "pub use self::profiles::{self as p};",
    ] {
        assert!(holds_a_join(&other, planted).is_some(), "{planted}");
    }
    for fine in [
        "bail!(\"a cluster of notes is gone\");",
        "let cluster = pick();",
        "pub mod profiles;",
    ] {
        assert_eq!(holds_a_join(&other, fine), None, "{fine}");
    }
    for fine in [
        "pub const MIN_WORDS: usize = 4;",
        "pub fn cluster(lines: &[(Line, Vec<f32>)], bound: f32) {",
        "/// joins the cluster holding its nearest line, 0.5 apart",
        "pub struct Cluster {",
        "let clusters = found.len();",
        "0x0E00..=0x0EFF",
        "let order: Vec<usize> = (0..lines.len()).collect();",
        "let n = 4usize + 1_000;",
        "let x = pair.1.0;",
        "fn lines() -> &'static [f32] {",
        "const fn f(x: f32) -> f32 {",
        "pub const MIN_CHARS_UNSPACED: usize = 12;",
        "const VOICE: &str = \"[voice, \";",
        "const KINDS: [&str; 3] = [\"a\", \"b\", \"c\"];",
        "pub const UNREAD: (&str, &str) = (\"unread\", \"[could not read]\");",
        "pub(crate) const EVIDENCE: &'static str = \"SELECT chat, sender FROM lines\";",
        "pub const unsafe fn f(x: f32) -> f32 {",
        "let n = 1.max(2);",
    ] {
        assert_eq!(holds_a_join(&module, fine), None, "{fine}");
    }
}

/// The profile pass embeds through the provider it is given, as the daemon's notes do: its module
/// names no way out of the computer, no model but that provider, and nothing that loads one.
fn profiles_reach_out(code: &str) -> Option<&'static str> {
    let code = code.replace("pub(crate)", "").replace("pub(super)", "");
    let named = ["crate", "super", "brain_index", "ort", "Command"]
        .into_iter()
        .find(|word| code.lines().any(|line| names(line, word).next().is_some()));
    named.or_else(|| {
        REACHES_OUT
            .into_iter()
            .filter(|word| !["embed", "ll_core", "Command::"].contains(word))
            .chain([
                "embed::load",
                "ensure_model",
                "BgeSmallProvider",
                "models::",
                "bge_small",
                "dylib",
            ])
            .find(|word| code.contains(word))
    })
}

#[test]
fn profiles_reach_no_network_or_other_model() {
    let path = root().join("crates/brain-index/src/profiles.rs");
    let mut files = vec![(path.clone(), fs::read_to_string(&path).unwrap())];
    let children = root().join("crates/brain-index/src/profiles");
    if children.is_dir() {
        rust_files(&children, &mut files);
    }
    for (path, code) in &files {
        assert!(in_profiles(path), "{}", path.display());
        assert_eq!(profiles_reach_out(code), None, "{}", path.display());
    }
    for planted in [
        "use crate::rerank;",
        "let c = std::process::Command::new(\"x\");",
        "use std::net::TcpStream;",
        "let a = ureq::get(u);",
        "let p = embed::load()?;",
        "use crate::embed::{load};",
        "let (m, t) = ensure_model()?;",
        "let p = BgeSmallProvider::from_files(m, t)?;",
        "use ll_core::models::bge_small;",
        "use ll_core::{embed::EmbeddingProvider, models::bge_small};",
        "let p = bge_small::load()?;",
        "crate::answers(&a.text, \"\", &b.text)",
        "use crate::search::answers;",
        "let r = super::sessions::search(q);",
        "use crate as c;",
        "use ort as o;",
        "use std::process::Command as Run;",
        "use super::embed;",
        "use crate::{Index, embed};",
        "use crate::{embed as e};",
        "ort::init();",
    ] {
        assert!(profiles_reach_out(planted).is_some(), "{planted}");
    }
    assert_eq!(
        profiles_reach_out("let v = provider.embed_batch(&texts)?;"),
        None
    );
    for fine in [
        "use ll_core::embed::EmbeddingProvider;",
        "/// Lines are embedded with the bundled model.",
        "let v = provider.embed(text)?;",
        "pub(crate) fn evidence() {}",
        "pub(super) fn f() {}",
        "let sorted = lines.sort();",
    ] {
        assert_eq!(profiles_reach_out(fine), None, "{fine}");
    }
}

#[test]
fn people_reach_no_model_or_network() {
    let mut files = Vec::new();
    rust_files(&root().join("crates/brain-index/src/people"), &mut files);
    assert!(!files.is_empty());
    let binary = root().join("crates/brain/src/people.rs");
    files.push((binary.clone(), fs::read_to_string(&binary).unwrap()));
    for (path, code) in files {
        assert_eq!(reaches_out(&code), None, "{}", path.display());
    }
    for planted in [
        "let c = std::process::Command::new(\"x\");",
        "use std::net::{TcpStream};",
        "use std::os::unix::net::UnixStream;",
        "let s = UdpSocket::bind(a);",
        "let l = UnixListener::bind(a);",
        "let a = ureq::get(u);",
        "let c = hyper::Client::new();",
        "self_update::backends::github::Update::configure();",
        "let v = embedder.embed(text);",
        "let r = reranker.rerank(q);",
        "reqwest::blocking::get(u);",
        "use ll_core::{models::bge_small};",
    ] {
        assert!(reaches_out(planted).is_some(), "{planted}");
    }
    assert_eq!(reaches_out("fn may_record() {}"), None);
}

/// The recorder's questions about people are taken in `main` before `runtime::prepare`, which
/// loads ONNX Runtime and can fail: a question must never wait on a model or die for one.
fn people_before_prepare(main: &str) -> bool {
    matches!(
        (main.find("people::main"), main.find("runtime::prepare")),
        (Some(people), Some(prepare)) if people < prepare
    )
}

#[test]
fn people_are_asked_before_a_model_loads() {
    let main = fs::read_to_string(root().join("crates/brain/src/main.rs")).unwrap();
    assert!(people_before_prepare(&main));
    assert!(!people_before_prepare(
        "runtime::prepare(&dirs)?; people::main(a)"
    ));
    assert!(!people_before_prepare("runtime::prepare(&dirs)?;"));
}

/// Each line of a page that runs the tunnel, `\` continued lines joined.
fn tunnel_commands(page: &str) -> Vec<String> {
    page.replace("\\\n", " ")
        .lines()
        .map(str::trim)
        .filter(|line| line.contains("tunnel-client run"))
        .map(str::to_string)
        .collect()
}

/// `tunnel-client` serves a status page with no sign in: on a port unless it is given a socket,
/// and on a socket whose mode is the shell's umask.
fn closed(command: &str) -> bool {
    command.starts_with("(umask 077; tunnel-client run ")
        && command.ends_with(r#" --health.unix-socket "$HOME/.openai-tunnel.sock")"#)
        && !command.contains('#')
}

#[test]
fn a_documented_tunnel_opens_nothing_to_others() {
    let page = fs::read_to_string(root().join("docs/other-tools.md")).unwrap();
    let commands = tunnel_commands(&page);
    assert!(!commands.is_empty(), "the page gives no tunnel command");
    for command in commands {
        assert!(closed(&command), "{command}");
    }
}

#[test]
fn an_open_tunnel_command_is_caught() {
    let socket = r#"--health.unix-socket "$HOME/.openai-tunnel.sock")"#;
    let good = format!("(umask 077; tunnel-client run \\\n  --a b \\\n  {socket}");
    assert!(tunnel_commands(&good).iter().all(|c| closed(c)));
    for bad in [
        good.replace("(umask 077; ", ""),
        good.replace("--a b \\", "--a b"),
        good.replace(socket, &format!("# {socket}")),
        good.replace(socket, r#"--health.unix-socket "")"#),
        good.replace(socket, "--health.listen-addr 127.0.0.1:0)"),
        "tunnel-client run --profile brain".to_string(),
        format!("{good}\nnohup tunnel-client run --profile brain &"),
    ] {
        let commands = tunnel_commands(&bad);
        assert!(commands.iter().any(|c| !closed(c)), "{bad}");
    }
}

/// `word` as a version's first two numbers, where it has at least those.
fn version(word: &str) -> Option<(u64, u64)> {
    let parts: Vec<u64> = word
        .trim_matches('.')
        .split('.')
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    match parts[..] {
        [major, minor, ..] => Some((major, minor)),
        _ => None,
    }
}

/// The lines of `text` that can pin or install anything, lowercased: comments cannot, and a line a
/// `\` or a PowerShell backtick continues is one with the next.
fn commands(text: &str) -> Vec<String> {
    let code: String = text
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .map(|line| format!("{line}\n"))
        .collect();
    code.replace("\\\n", " ")
        .replace("`\n", " ")
        .lines()
        .map(|line| {
            line.split(" #")
                .next()
                .unwrap_or_default()
                .trim()
                .to_lowercase()
        })
        .collect()
}

/// Every version that pins ONNX Runtime in `text`: each on a line that names the runtime, and in
/// a fetch-ort script, which is about nothing else, on every line. DirectML's own version, the first
/// after its package's name, is not the runtime's.
fn runtime_pins(path: &str, text: &str) -> Vec<(u64, u64)> {
    let fetch = path.contains("fetch-ort");
    commands(text)
        .iter()
        .filter(|line| {
            fetch
                || ["onnxruntime", "onnx runtime", "ort_ver", "ort-version"]
                    .iter()
                    .any(|name| line.contains(name))
        })
        .flat_map(|line| {
            line.split("microsoft.ai.directml")
                .enumerate()
                .flat_map(|(after, part)| {
                    part.split(|c: char| !c.is_ascii_alphanumeric() && c != '.')
                        // `python3.12` is a name; `v1.29` and `1.29.0.nupkg` are versions.
                        .filter_map(|word| {
                            let word = word.trim_start_matches('v');
                            let digits = |s: &&str| s.bytes().all(|b| b.is_ascii_digit());
                            let named = word.split('.').take_while(|s| !digits(s));
                            let word = word.get(named.map(|s| s.len() + 1).sum()..)?;
                            let end = word.find(|c: char| c.is_ascii_alphabetic());
                            version(&word[..end.unwrap_or(word.len())])
                        })
                        .skip(usize::from(after > 0))
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Whether a command on `line` installs ONNX Runtime and names no exact version: none after `==`
/// or `@` on the package, and none after a `-version` flag.
fn installs_any_runtime(line: &str) -> bool {
    line.split(['&', '|', ';']).any(|command| {
        let quotes = ['"', '\''];
        let mut words = command.split_whitespace().map(|w| w.trim_matches(quotes));
        let installs = words
            .any(|w| ["install", "reinstall", "add", "upgrade", "install-package"].contains(&w));
        let flagged = command
            .split_once("-version ")
            .and_then(|(_, after)| after.split_whitespace().next())
            .is_some_and(|word| version(word.trim_matches(quotes)).is_some());
        // A download of whatever is newest.
        if command.contains("onnxruntime/releases/latest") {
            return true;
        }
        installs
            && !flagged
            && words
                .filter(|word| {
                    ["onnxruntime", "libonnxruntime", "microsoft.ml.onnxruntime"]
                        .iter()
                        .any(|package| word.starts_with(package))
                })
                .any(|package| {
                    package
                        .split_once("==")
                        .or_else(|| package.split_once('@'))
                        .and_then(|(_, pinned)| version(pinned))
                        .is_none()
                })
    })
}

/// Each ONNX Runtime pinned above 1.28, or installed at no exact version, which brain may not ship
/// as it stands.
fn runtime_too_new(path: &str, text: &str) -> Vec<String> {
    let pinned = runtime_pins(path, text)
        .into_iter()
        .filter(|pin| *pin > (1, 28))
        .map(|(major, minor)| format!("pins ONNX Runtime {major}.{minor}"));
    let unpinned = commands(text)
        .into_iter()
        .filter(|line| installs_any_runtime(line))
        .map(|line| format!("installs ONNX Runtime at no exact version (`{line}`)"));
    pinned
        .chain(unpinned)
        .map(|found| {
            format!(
                "{path} {found}: from 1.29 it sends telemetry over HTTPS itself on macOS and \
                 Linux, through a newer SDK; handle ORT_DISABLE_TELEMETRY or build it ourselves \
                 first"
            )
        })
        .collect()
}

/// The CI, packaging and script files, where ONNX Runtime is fetched or pinned, with their paths
/// from `root`.
fn pin_files(root: &Path) -> Vec<(String, String)> {
    let mut pending: Vec<PathBuf> = [".github", "pkg", "scripts"]
        .map(|dir| root.join(dir))
        .into();
    let mut out = Vec::new();
    while let Some(path) = pending.pop() {
        if path.is_dir() {
            if !path.ends_with("__pycache__") {
                pending.extend(fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
            }
        } else {
            let text = String::from_utf8_lossy(&fs::read(&path).unwrap()).into_owned();
            let from_root = path.strip_prefix(root).unwrap().display().to_string();
            out.push((from_root.replace('\\', "/"), text));
        }
    }
    out
}

#[test]
fn an_onnx_runtime_pin_is_read_wherever_it_can_sit() {
    let dir = tempfile::tempdir().unwrap();
    let held = [
        ".github/actions/ort/action.yml",
        ".github/workflows/ci.yml",
        "pkg/scripts/postinstall",
        "scripts/fetch-ort.sh",
    ];
    for path in held.iter().chain(&["scripts/__pycache__/a.pyc"]) {
        let path = dir.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "x").unwrap();
    }
    let mut read: Vec<String> = pin_files(dir.path()).into_iter().map(|f| f.0).collect();
    read.sort();
    assert_eq!(read, held);
}

#[test]
fn no_onnx_runtime_that_sends_telemetry_itself_is_pinned() {
    let pinning = pin_files(&root());
    let fetch = pinning
        .iter()
        .find(|(path, _)| path == "scripts/fetch-ort.sh")
        .expect("scripts/fetch-ort.sh");
    assert!(
        !runtime_pins(&fetch.0, &fetch.1).is_empty(),
        "no ONNX Runtime pin read in fetch-ort.sh, so this rule holds nothing"
    );
    let too_new: Vec<String> = pinning
        .iter()
        .flat_map(|(path, text)| runtime_too_new(path, text))
        .collect();
    assert_eq!(too_new, Vec::<String>::new());
}

#[test]
fn an_onnx_runtime_that_sends_telemetry_itself_is_found() {
    for (path, planted) in [
        ("scripts/fetch-ort.sh", "version=1.29.0"),
        ("scripts/fetch-ort.sh", "version=1.29"),
        ("scripts/fetch-ort.sh", "version=1.29.0.1"),
        // DirectML's own version is left out, and nothing else on its line.
        (
            "scripts/fetch-ort.sh",
            "files=(\"microsoft.ai.directml 1.15.4 ab microsoft.ml.onnxruntime 1.29.0 cd\")",
        ),
        (".github/workflows/ci.yml", "      ORT_VERSION: '1.29'"),
        ("scripts/install.sh", "pip install onnxruntime==1.29"),
        // Installs that name no exact version, which may be any.
        (
            "scripts/install.sh",
            "curl -LO https://github.com/microsoft/onnxruntime/releases/latest/download/x.tgz",
        ),
        ("scripts/install.sh", "brew reinstall onnxruntime"),
        ("scripts/install.sh", "pip install onnxruntime"),
        ("scripts/install.sh", "pip3 install 'onnxruntime>=1.24'"),
        ("scripts/install.sh", "uv add onnxruntime-directml"),
        ("scripts/install.sh", "brew install onnxruntime"),
        (
            "scripts/install.sh",
            "apt-get install -y libonnxruntime-dev",
        ),
        ("scripts/install.sh", "apt install libonnxruntime"),
        ("scripts/install.sh", "conda install onnxruntime"),
        ("scripts/install.sh", "vcpkg install onnxruntime"),
        ("scripts/install.ps1", "choco install onnxruntime"),
        (
            "scripts/install.ps1",
            "winget install Microsoft.ML.OnnxRuntime",
        ),
        (
            "scripts/install.ps1",
            "nuget install Microsoft.ML.OnnxRuntime -OutputDirectory x",
        ),
        (
            "scripts/install.ps1",
            "dotnet add package Microsoft.ML.OnnxRuntime",
        ),
        (
            ".github/workflows/ci.yml",
            "      - run: npm install onnxruntime-node",
        ),
        (
            "scripts/install.sh",
            "pip install --upgrade \\\n  onnxruntime",
        ),
        (
            "scripts/install.sh",
            "pip install --upgrade \\\r\n  onnxruntime",
        ),
        // Another command on the line neither hides the install nor lends it a version.
        (
            "scripts/install.sh",
            "brew install onnxruntime && pip install numpy",
        ),
        (
            "scripts/install.ps1",
            "nuget install Other -Version 1.2.3; nuget install Microsoft.ML.OnnxRuntime",
        ),
        (
            "scripts/install.sh",
            "apt-get -y install libonnxruntime-dev",
        ),
        (
            "scripts/install.ps1",
            "nuget.exe install Microsoft.ML.OnnxRuntime",
        ),
        (
            "scripts/install.ps1",
            "Install-Package Microsoft.ML.OnnxRuntime",
        ),
        ("scripts/install.sh", "poetry add onnxruntime"),
        ("scripts/install.sh", "brew upgrade onnxruntime"),
        ("scripts/install.ps1", "pip install `\n  onnxruntime"),
        ("scripts/fetch-ort.ps1", "$version = '1.29.0'"),
        // A version glued to a dotted name.
        (
            "scripts/fetch-ort.sh",
            "f=microsoft.ml.onnxruntime.1.29.0.nupkg",
        ),
        ("scripts/fetch-ort.sh", "lib=libonnxruntime.so.1.29.0"),
        (
            "scripts/fetch-ort.sh",
            "# staged into lib\\\nversion=1.29.0",
        ),
        (".github/workflows/ci.yml", "      ORT_VER: 1.29.0"),
        // A second pin, in the table a DirectML build adds.
        (
            "scripts/fetch-ort.sh",
            "cpu=\"microsoft.ml.onnxruntime 1.24.2 ab\"\n\
             directml_ort=\"microsoft.ml.onnxruntime.directml 1.29.0 cd\"",
        ),
        (
            ".github/workflows/release.yml",
            "  curl -O https://api.nuget.org/v3-flatcontainer/Microsoft.ML.OnnxRuntime/1.30.1/x",
        ),
        (".github/workflows/ci.yml", "      ORT_VERSION: 2.0.0"),
        ("scripts/install.ps1", "pip install onnxruntime==1.29.0"),
        (
            ".github/workflows/ci.yml",
            "      - name: ONNX Runtime 1.29.0",
        ),
        (
            ".github/workflows/ci.yml",
            "          ort-version: '1.29.0'",
        ),
    ] {
        let found = runtime_too_new(path, planted);
        assert_eq!(found.len(), 1, "{planted}: {found:?}");
        assert!(
            found[0].contains("handle ORT_DISABLE_TELEMETRY or build it ourselves first"),
            "{found:?}"
        );
    }
    for (path, fine) in [
        ("scripts/fetch-ort.sh", "version=1.28.9"),
        ("scripts/install.sh", "pip install \"onnxruntime==1.28.0\""),
        ("scripts/install.sh", "npm install onnxruntime-node@1.24.2"),
        (
            "scripts/install.ps1",
            "nuget install Microsoft.ML.OnnxRuntime -Version 1.24.2",
        ),
        (
            "scripts/install.ps1",
            "dotnet add package Microsoft.ML.OnnxRuntime --version '1.24.2'",
        ),
        ("scripts/install.sh", "pip install numpy  # not onnxruntime"),
        (
            "scripts/eval-search.py",
            "sys.exit(\"no ONNX Runtime: install brain or set ORT_DYLIB_PATH\")",
        ),
        ("scripts/fetch-ort.sh", "# 1.29.0 reports over HTTPS"),
        ("scripts/fetch-ort.sh", "python3.12 -c 'pass'"),
        (
            "scripts/install.sh",
            "gh release download v1.24.2 --repo microsoft/onnxruntime",
        ),
        (
            "scripts/install.sh",
            "install -m 755 \"$tmp/libonnxruntime.dylib\" lib/",
        ),
        (
            "scripts/fetch-ort.sh",
            "directml=\"microsoft.ai.directml 1.99.0 ab\"",
        ),
        (".github/workflows/ci.yml", "      TOOL_VERSION: 2.9.3"),
    ] {
        assert_eq!(runtime_too_new(path, fine), Vec::<String>::new(), "{fine}");
    }
}
