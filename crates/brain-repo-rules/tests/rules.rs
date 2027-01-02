use std::collections::BTreeMap;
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

/// A dependency from crates.io, or the crate the fuzz targets fuzz, one folder up.
fn is_crates_io_or_the_crate_above(dep: &toml::Value) -> bool {
    match dep {
        toml::Value::String(_) => true,
        toml::Value::Table(dep) => {
            !dep.contains_key("git")
                && !dep.contains_key("registry")
                && !dep.contains_key("registry-index")
                && dep
                    .get("path")
                    .is_none_or(|path| path.as_str() == Some(".."))
        }
        _ => false,
    }
}

/// Every dependency, in every target table too, is `is_crates_io_or_the_crate_above`, and nothing
/// patches or replaces one.
fn depends_on_crates_io_and_the_crate_above(manifest: &toml::Table) -> bool {
    let targets = manifest
        .get("target")
        .and_then(|t| t.as_table())
        .into_iter()
        .flat_map(|t| t.values())
        .filter_map(|t| t.as_table());
    !manifest.contains_key("patch")
        && !manifest.contains_key("replace")
        && std::iter::once(manifest).chain(targets).all(|scope| {
            ["dependencies", "dev-dependencies", "build-dependencies"]
                .iter()
                .all(|kind| {
                    scope.get(*kind).is_none_or(|deps| {
                        deps.as_table()
                            .is_some_and(|deps| deps.values().all(is_crates_io_or_the_crate_above))
                    })
                })
        })
}

/// A crate's fuzz targets, which cargo-fuzz builds outside the workspace: an empty `[workspace]`
/// at `crates/<crate>/fuzz/Cargo.toml` of a package that says it is cargo-fuzz's, and that takes
/// nothing but crates.io and that crate.
fn is_fuzz_targets(root: &Path, manifest: &Path) -> bool {
    let rel = manifest.strip_prefix(root).unwrap();
    let parts: Vec<_> = rel.iter().collect();
    let toml = toml_at(manifest);
    matches!(parts[..], [crates, _, fuzz, _] if crates == "crates" && fuzz == "fuzz")
        && toml["workspace"].as_table().is_some_and(|w| w.is_empty())
        && toml
            .get("package")
            .and_then(|p| p.get("metadata"))
            .and_then(|m| m.get("cargo-fuzz"))
            .and_then(|f| f.as_bool())
            == Some(true)
        && depends_on_crates_io_and_the_crate_above(&toml)
}

/// Exactly one `[workspace]`, at the root, fuzz targets aside, whose members cover `crates/*` and
/// which excludes nothing.
fn one_workspace_at(root: &Path) -> Result<(), String> {
    let mut found = Vec::new();
    manifests_with_workspace(root, &mut found);
    found.retain(|manifest| !is_fuzz_targets(root, manifest));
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

    let fuzz = "[package.metadata]\ncargo-fuzz = true\n[workspace]\n";
    let (_d, targets) = fixture(&[("Cargo.toml", ws), ("crates/x/fuzz/Cargo.toml", fuzz)]);
    assert_eq!(one_workspace_at(&targets), Ok(()));
    let own = format!(
        "{fuzz}[dependencies]\nx = {{ path = \"..\" }}\nlibfuzzer-sys = \"0.4\"\n\
         hpke = {{ version = \"0.15\", default-features = false }}\n\
         [dev-dependencies.y]\nversion = \"1\"\n"
    );
    let (_d, targets) = fixture(&[("Cargo.toml", ws), ("crates/x/fuzz/Cargo.toml", &own)]);
    assert_eq!(one_workspace_at(&targets), Ok(()));
    // The exempt manifest depends on crates.io and on the crate it fuzzes, and on nothing else.
    for deps in [
        "[dependencies]\nz = { git = \"https://example.invalid/z\" }\n",
        "[dependencies]\nz = { path = \"../../z\" }\n",
        "[dependencies]\nz = { path = \"../..\" }\n",
        "[dependencies]\nz = { path = \"\" }\n",
        "[dependencies]\nz = { version = \"1\", registry = \"mine\" }\n",
        "[dependencies]\nz = { version = \"1\", git = \"https://example.invalid/z\" }\n",
        "[dependencies]\nz = { version = \"1\", registry-index = \"https://example.invalid/index\" }\n",
        "[dependencies.z]\ngit = \"https://example.invalid/z\"\n",
        "[dev-dependencies]\nz = { path = \"../y\" }\n",
        "[build-dependencies]\nz = { git = \"https://example.invalid/z\" }\n",
        "[target.'cfg(unix)'.dependencies]\nz = { git = \"https://example.invalid/z\" }\n",
        "[patch.crates-io]\nz = { path = \"../z\" }\n",
        "[replace]\n\"z:1.0.0\" = { path = \"../z\" }\n",
    ] {
        let manifest = format!("{fuzz}{deps}");
        let (_d, bad) = fixture(&[("Cargo.toml", ws), ("crates/x/fuzz/Cargo.toml", &manifest)]);
        assert!(one_workspace_at(&bad).is_err(), "{deps}");
    }
    for (rel, text) in [
        ("crates/x/fuzz/Cargo.toml", "[workspace]\n"),
        ("crates/x/other/Cargo.toml", fuzz),
        ("fuzz/Cargo.toml", fuzz),
        ("tools/x/fuzz/Cargo.toml", fuzz),
        (
            "crates/x/fuzz/Cargo.toml",
            "[package.metadata]\ncargo-fuzz = false\n[workspace]\n",
        ),
        (
            "crates/x/fuzz/Cargo.toml",
            "[package.metadata]\ncargo-fuzz = true\n[workspace]\nmembers = [\"../y\"]\n",
        ),
    ] {
        let (_d, hidden) = fixture(&[("Cargo.toml", ws), (rel, text)]);
        assert!(one_workspace_at(&hidden).is_err(), "{rel}: {text}");
    }
}

/// The fuzz targets of each crate, which have a manifest and a lockfile of their own.
fn fuzz_manifests() -> Vec<PathBuf> {
    crate_manifests()
        .iter()
        .map(|m| m.with_file_name("fuzz").join("Cargo.toml"))
        .filter(|m| m.exists())
        .collect()
}

#[test]
fn every_dependency_is_from_crates_io() {
    let root = root();
    let ours: Vec<String> = crate_manifests()
        .iter()
        .chain(&fuzz_manifests())
        .map(|m| toml_at(m)["package"]["name"].as_str().unwrap().to_string())
        .collect();
    let locks = fuzz_manifests()
        .iter()
        .map(|m| m.with_file_name("Cargo.lock"))
        .chain([root.join("Cargo.lock")])
        .collect::<Vec<_>>();
    for lock in locks {
        let lock = toml_at(&lock);
        for pkg in lock["package"].as_array().unwrap() {
            let name = pkg["name"].as_str().unwrap();
            let source = pkg.get("source").and_then(|s| s.as_str());
            if ours.iter().any(|o| o == name) && source.is_none() {
                continue;
            }
            assert_eq!(source, Some(CRATES_IO), "{name} must come from crates.io");
        }
    }
}

/// A published test vector is somebody else's file, so NOTICE names it and says whose it is.
#[test]
fn every_copied_test_vector_is_named_in_notice() {
    let root = root();
    let notice = fs::read_to_string(root.join("NOTICE")).unwrap();
    for manifest in crate_manifests() {
        let vectors = manifest.with_file_name("tests/it/vectors");
        for file in fs::read_dir(&vectors).into_iter().flatten() {
            let rel = file.unwrap().path();
            let rel = rel
                .strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            assert!(notice.contains(&rel), "NOTICE does not name {rel}");
        }
    }
}

/// Fuzz targets are outside the workspace, so only a step of their own sees a change to the library
/// that breaks one.
#[test]
fn every_fuzz_crate_is_built_in_ci() {
    let ci = fs::read_to_string(root().join(".github/workflows/ci.yml")).unwrap();
    for manifest in fuzz_manifests() {
        let rel = manifest
            .strip_prefix(root())
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let step = format!("cargo check --locked --manifest-path {rel}");
        assert!(ci.contains(&step), "ci.yml has no `{step}`");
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

const SAVE_FROM_MAIN: &str = "${{ github.ref == 'refs/heads/main' }}";

/// The action a step runs, lower-cased as GitHub resolves it, and the ref it is taken at.
fn action(step: &Yaml) -> Option<(String, &str)> {
    let (name, at) = step["uses"].as_str()?.split_once('@')?;
    Some((name.to_lowercase(), at))
}

/// How often a step's script holds these words in a row, its comments left out.
fn times(step: &Yaml, wanted: &[&str]) -> usize {
    let run = step["run"].as_str().unwrap_or_default();
    run.lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .map(|line| {
            let words: Vec<&str> = line.split_whitespace().collect();
            words.windows(wanted.len()).filter(|w| *w == wanted).count()
        })
        .sum()
}

/// The words after each `<cargo> nextest` in a step's script, up to the end of that command. A command
/// goes on over a line that ends in a backslash, and comments are left out.
fn nextest_calls(step: &Yaml, cargo: &str) -> Vec<Vec<String>> {
    let script: String = step["run"]
        .as_str()
        .unwrap_or_default()
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .map(|line| match line.strip_suffix('\\') {
            Some(goes_on) => format!("{goes_on} "),
            None => format!("{line}\n"),
        })
        .collect();
    let mut calls = Vec::new();
    for command in script.split(['\n', '&', '|', ';']) {
        let words: Vec<&str> = command.split_whitespace().collect();
        for at in 0..words.len().saturating_sub(1) {
            if words[at..at + 2] == [cargo, "nextest"] {
                calls.push(words[at + 2..].iter().map(|w| w.to_string()).collect());
            }
        }
    }
    calls
}

/// A run of tests another job built compiles no crate of brain's, and reads bge-small as it runs. Its
/// flags may stand in any order and take their value after a space or an equals sign.
fn runs_an_archive(call: &[String]) -> bool {
    call.iter().any(|w| w == "run")
        && call
            .iter()
            .any(|w| w == "--archive-file" || w.starts_with("--archive-file="))
}

/// Whether a step runs an archive, whichever name it calls nextest by.
fn runs_prebuilt(step: &Yaml) -> bool {
    ["cargo-nextest", "cargo"].iter().any(|cargo| {
        nextest_calls(step, cargo)
            .iter()
            .any(|c| runs_an_archive(c))
    })
}

/// Whether a step runs a cargo command.
fn runs_cargo(step: &Yaml) -> bool {
    step["run"].as_str().is_some_and(|r| r.contains("cargo "))
}

/// Whether a step calls `cargo-nextest` by its own name for anything but a run of an archive.
fn nextest_builds(step: &Yaml) -> bool {
    nextest_calls(step, "cargo-nextest")
        .iter()
        .any(|call| !runs_an_archive(call))
}

/// The two tries of the macOS test.
const MAC_TESTS: [&str; 2] = ["mac-first", "mac-second"];

/// Each ci job that compiles Rust restores the compile cache before it does, and only a push to
/// main saves it: a branch's copy would evict main's, the one every pull request and the queue can
/// read. A cancelled job saves nothing, so a later push to main does not cancel an earlier one.
/// The test job and the two macOS jobs run the same steps and name one cache between them.
fn compiles_from_the_cache(workflow: &str) -> Result<(), String> {
    let docs = YamlLoader::load_from_str(workflow).map_err(|e| e.to_string())?;
    let ci = &docs[0];
    let pushes_main = ci["on"]["push"]["branches"]
        .as_vec()
        .is_some_and(|b| b.iter().any(|name| name.as_str() == Some("main")));
    if !pushes_main {
        return Err("nothing runs on main to save the cache".into());
    }
    if ci["concurrency"]["cancel-in-progress"].as_str()
        != Some("${{ github.event_name != 'push' }}")
    {
        return Err("a push to main cancels the run that saves the cache".into());
    }
    for (name, job) in ci["jobs"].as_hash().ok_or("no jobs")? {
        let name = name.as_str().ok_or("a job with no name")?;
        let mut cached = false;
        for step in job["steps"]
            .as_vec()
            .ok_or(format!("{name} has no steps"))?
        {
            if let Some((uses, at)) = action(step)
                && uses == "swatinem/rust-cache"
            {
                if at.len() != 40 || !at.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(format!("{name} takes the cache action at a moving ref"));
                }
                let shares = name == "test" || MAC_TESTS.contains(&name);
                let with = step["with"]
                    .as_hash()
                    .filter(|with| with.len() == 1 + usize::from(shares));
                if with.is_none() || step["with"]["save-if"].as_str() != Some(SAVE_FROM_MAIN) {
                    return Err(format!("{name} may set save-if to main and nothing else"));
                }
                if shares && step["with"]["shared-key"].as_str() != Some("test") {
                    return Err(format!("{name} does not share the test job's cache"));
                }
                // scripts/ci-queue.test.sh holds the conditions of the two macOS jobs. On main the first always runs.
                let may_wait = MAC_TESTS.contains(&name) || job["if"].is_badvalue();
                if !step["if"].is_badvalue() || !may_wait {
                    return Err(format!("{name} may skip its cache on main"));
                }
                cached = true;
            }
            let compiles = runs_cargo(step) || nextest_builds(step);
            if !cached && compiles {
                return Err(format!("{name} compiles without restoring the cache"));
            }
        }
    }
    Ok(())
}

/// The release runs these actions and no other, and the one cache holds the models.
fn release_is_uncached(workflow: &str) -> Result<(), String> {
    let docs = YamlLoader::load_from_str(workflow).map_err(|e| e.to_string())?;
    for (name, job) in docs[0]["jobs"].as_hash().ok_or("no jobs")? {
        if !job["uses"].is_badvalue() {
            return Err(format!("{name:?} calls a workflow this rule cannot read"));
        }
        for step in job["steps"]
            .as_vec()
            .ok_or(format!("{name:?} has no steps"))?
        {
            if step["uses"].is_badvalue() {
                continue;
            }
            let allowed = match action(step) {
                Some((uses, _)) => match uses.as_str() {
                    "actions/checkout" | "actions/upload-artifact" => true,
                    "actions/download-artifact" | "actions/attest" => true,
                    "actions/cache/restore" => {
                        step["with"]["path"].as_str() == Some(".model-cache")
                    }
                    _ => false,
                },
                None => false,
            };
            if !allowed {
                return Err(format!("{:?} may carry a compile cache", step["uses"]));
            }
        }
    }
    Ok(())
}

/// `from` swapped for `to` once, so each planted fault touches one place.
fn planted(workflow: &str, from: &str, to: &str) -> String {
    assert!(workflow.contains(from), "nothing to plant on: {from}");
    workflow.replacen(from, to, 1)
}

/// `planted` on the first `from` in one job.
fn planted_in(workflow: &str, job: &str, from: &str, to: &str) -> String {
    let job = format!("\n  {job}:\n");
    let (before, after) = workflow.split_once(&job).expect("no such job");
    format!("{before}{job}{}", planted(after, from, to))
}

#[test]
fn ci_compiles_from_a_cache_only_main_writes() {
    let workflow = fs::read_to_string(root().join(".github/workflows/ci.yml")).unwrap();
    assert_eq!(compiles_from_the_cache(&workflow), Ok(()));
    let save = "save-if: ${{ github.ref == 'refs/heads/main' }}\n";
    let cache = "uses: Swatinem/rust-cache@";
    let wasm_cache = "- uses: Swatinem/rust-cache@";
    let toolchain = "run: rustup show active-toolchain || rustup toolchain install\n";
    let missed: Vec<&str> = [
        ("main never runs", "branches: [main]", "branches: [trunk]"),
        ("no cache", cache, "uses: someone/else@"),
        ("a branch saves", save, "save-if: true\n"),
        ("another input", save, "save-if: ${{ github.ref == 'refs/heads/main' }}\n          lookup-only: true\n"),
        ("a cache for each macOS job", "          shared-key: test\n", ""),
        ("another job's cache", "shared-key: test\n", "shared-key: linux-build\n"),
        ("a skipped step", cache, "if: false\n        uses: Swatinem/rust-cache@"),
        ("a skipped step in wasm", wasm_cache, "- if: false\n        uses: Swatinem/rust-cache@"),
        ("a skipped job", "  wasm:\n", "  wasm:\n    if: github.event_name == 'pull_request'\n"),
        ("a second cache", "  scripts:\n    runs-on: ubuntu-24.04\n    steps:\n", "  scripts:\n    runs-on: ubuntu-24.04\n    steps:\n      - uses: swatinem/Rust-Cache@v2\n"),
        ("an uncached job", "  repo:\n", "  extra:\n    runs-on: ubuntu-24.04\n    steps:\n      - run: cargo build\n  repo:\n"),
        ("compiles first", toolchain, "run: rustup toolchain install && cargo build\n"),
        ("a moving tag", "rust-cache@d1527c8f67ef9af357290475d4af4b0fab8f12e0", "rust-cache@v2"),
        ("main runs cancelled", "cancel-in-progress: ${{ github.event_name != 'push' }}", "cancel-in-progress: true"),
    ]
    .into_iter()
    .filter(|(_, from, to)| compiles_from_the_cache(&planted(&workflow, from, to)).is_ok())
    .map(|(name, ..)| name)
    .collect();
    assert_eq!(missed, Vec::<&str>::new());
    let run = "cargo-nextest nextest run --archive-file";
    let builds_too = format!("cargo build && {run}");
    for (job, from, to) in [
        (
            "linux-build",
            "uses: Swatinem/rust-cache@",
            "uses: someone/else@",
        ),
        ("linux-shard", run, builds_too.as_str()),
        ("linux-shard", run, "cargo-nextest nextest run"),
        (
            "linux-shard",
            run,
            "cargo-nextest nextest run -p brain; true --archive-file",
        ),
    ] {
        assert_eq!(
            compiles_from_the_cache(&planted_in(&workflow, job, from, to)),
            Err(format!("{job} compiles without restoring the cache"))
        );
    }
}

/// The conditions a step of `linux-build` or a shard carries: what a push the queue passed leaves out,
/// what it leaves out only when the compile cache is an exact hit too, and what it does in place of the
/// archives when the cache is not.
const BUILD_TESTS: &str = "steps.queue.outputs.proved != 'true'";
const BUILD_COMPILES: &str =
    "steps.queue.outputs.proved != 'true' || steps.rust.outputs.cache-hit != 'true'";
const BUILD_FILLS: &str =
    "steps.queue.outputs.proved == 'true' && steps.rust.outputs.cache-hit != 'true'";
/// The build half of the two archives, which is all of them the compile cache keeps.
const FILL: &str = "cargo nextest run --workspace --locked --no-run\n\
                    cargo nextest run -p brain --locked --features team-sync --no-run\n";
const SHARD_TESTS: &str = "needs.linux-build.outputs.proved != 'true'";
/// The brain `upgrade` starts is the one linux-build packed beside its tests, taken out of the archive.
const TAKE_BRAIN: &str =
    r#"tar --zstd -xf "$RUNNER_TEMP/tests/default.tar.zst" -C "$RUNNER_TEMP" target/debug/brain"#;
const UPGRADE_CHECK: &str =
    r#"bash scripts/upgrade-check.sh v0.14.1 "$RUNNER_TEMP/target/debug/brain""#;
/// How a job gets the toolchain `rust-toolchain.toml` pins.
const TOOLCHAIN: &str = "rustup show active-toolchain || rustup toolchain install";

/// The one condition `step` of `job` must carry, if any.
fn linux_condition(job: &str, step: &Yaml) -> Option<&'static str> {
    let uses = action(step).map(|(uses, _)| uses).unwrap_or_default();
    let run = step["run"].as_str().unwrap_or_default();
    match (job, uses.as_str()) {
        ("linux-build", "taiki-e/install-action") => Some(BUILD_COMPILES),
        ("linux-build", "actions/upload-artifact") => Some(BUILD_TESTS),
        ("linux-build", _) if step["id"].as_str() == Some("queue") => {
            Some("github.event_name == 'push'")
        }
        ("linux-build", _) if run.contains("nextest archive") => Some(BUILD_TESTS),
        ("linux-build", _) if run.contains("nextest run") => Some(BUILD_FILLS),
        ("linux-shard", "taiki-e/install-action" | "actions/download-artifact") => {
            Some(SHARD_TESTS)
        }
        ("linux-shard", _)
            if ["nextest run", "fetch-ort.sh", "rustup"]
                .iter()
                .any(|word| run.contains(word)) =>
        {
            Some(SHARD_TESTS)
        }
        ("upgrade", "actions/download-artifact") => Some(SHARD_TESTS),
        ("upgrade", _)
            if ["fetch-ort.sh", "default.tar.zst", "upgrade-check.sh"]
                .iter()
                .any(|word| run.contains(word)) =>
        {
            Some(SHARD_TESTS)
        }
        _ => None,
    }
}

const LINUX_SHARD: &str =
    "--partition \"slice:$((${{ strategy.job-index }} + 1))/${{ strategy.job-total }}\"";

/// The two full test runs on Linux are built once and split over shards, `upgrade` starts the brain of
/// the same build on a data folder 0.14.1 made, and `test (ubuntu-24.04)` waits for them all. GitHub counts a skipped required check as passed, so that check always runs and
/// asks for success by name, and nothing here may be skipped, narrowed or let fail. One thing leaves
/// steps out: a push whose commit the merge queue passed on Linux (`scripts/queue-proved.sh`). It still
/// builds what the archives hold when the compile cache is no exact hit, or main would never save it, and it
/// still starts every job, so the check ends in success and not on a skipped shard.
fn linux_tests_are_split_whole(workflow: &str) -> Result<(), String> {
    let docs = YamlLoader::load_from_str(workflow).map_err(|e| e.to_string())?;
    let jobs = &docs[0]["jobs"];
    let runs = |job: &str| -> Vec<String> {
        jobs[job]["steps"]
            .as_vec()
            .into_iter()
            .flatten()
            .filter_map(|s| s["run"].as_str())
            .map(|r| r.replace("\\\n", " "))
            .map(|r| r.split_whitespace().collect::<Vec<_>>().join(" "))
            .collect()
    };
    for (name, job) in ["linux-build", "linux-shard", "upgrade", "linux"].map(|n| (n, &jobs[n])) {
        let steps = job["steps"].as_vec().ok_or(format!("no job {name}"))?;
        if job["runs-on"].as_str() != Some("ubuntu-24.04") {
            return Err(format!("{name} does not run on Linux"));
        }
        let runs_always = match name {
            "linux" => job["if"].as_str() == Some("${{ always() }}"),
            _ => job["if"].is_badvalue(),
        };
        if !runs_always {
            return Err(format!("{name} may be skipped"));
        }
        if [job]
            .into_iter()
            .chain(steps)
            .any(|at| !at["continue-on-error"].is_badvalue())
        {
            return Err(format!("{name} may pass without its work"));
        }
        for step in steps {
            let carried = &step["if"];
            if carried.as_str() != linux_condition(name, step)
                || (carried.as_str().is_none() && !carried.is_badvalue())
            {
                return Err(format!("a step of {name} has the condition {carried:?}"));
            }
        }
    }
    // The answer the shards read is the queue step's own, and the cache's is the compile cache's.
    // GitHub takes `steps.queue` for a step called `Queue` too, so case tells no two ids apart.
    let build = &jobs["linux-build"];
    let mut ids = Vec::new();
    for step in build["steps"].as_vec().into_iter().flatten() {
        match &step["id"] {
            Yaml::BadValue => {}
            Yaml::String(id) => ids.push((id.to_ascii_lowercase(), step)),
            other => {
                return Err(format!(
                    "linux-build has a step id that is no text: {other:?}"
                ));
            }
        }
    }
    let with_id = |id: &str| -> Vec<&Yaml> {
        ids.iter()
            .filter(|(name, _)| name == id)
            .map(|(_, step)| *step)
            .collect()
    };
    let (queue, rust) = (with_id("queue"), with_id("rust"));
    if build["outputs"]["proved"].as_str() != Some("${{ steps.queue.outputs.proved }}")
        || queue.len() != 1
        || !queue[0]["run"]
            .as_str()
            .is_some_and(|r| r.contains(r#"queue-proved.sh "$GITHUB_SHA" "test (ubuntu-24.04)""#))
        || rust.len() != 1
        || action(rust[0]).is_none_or(|(uses, _)| uses != "swatinem/rust-cache")
    {
        return Err("linux-build does not pass on what the queue and the cache said".into());
    }
    for (lot, build) in [
        ("default", "--workspace --locked"),
        ("team-sync", "-p brain --locked --features team-sync"),
    ] {
        let file = format!("--archive-file \"$RUNNER_TEMP/tests/{lot}.tar.zst\"");
        let archive = format!("cargo nextest archive {build} {file}");
        let run = format!(
            "cargo-nextest nextest run {file} --extract-to . --extract-overwrite {LINUX_SHARD}"
        );
        for (job, command) in [("linux-build", archive), ("linux-shard", run)] {
            if !runs(job).contains(&command) {
                return Err(format!("{job} does not run `{command}`"));
            }
        }
    }
    if !build["steps"]
        .as_vec()
        .into_iter()
        .flatten()
        .any(|s| s["run"].as_str() == Some(FILL))
    {
        return Err("linux-build does not build what its compile cache lacks".into());
    }
    // The build scripts read the reranker from this folder, and fetch it when it is not there.
    let build = &jobs["linux-build"];
    if build["env"]["LL_MODEL_CACHE_DIR"].as_str() != Some("${{ github.workspace }}/.model-cache")
        || !build["steps"]
            .as_vec()
            .into_iter()
            .flatten()
            .any(|s| s["with"]["path"].as_str() == Some(".model-cache"))
    {
        return Err("linux-build does not build with the cached models".into());
    }
    // A test may run cargo, by the path it was built with too, so a shard has linux-build's toolchain
    // before its first test. A step with more to it, a folder or a variable, may install another.
    let installs = |step: &Yaml| {
        step["run"].as_str() == Some(TOOLCHAIN)
            && step.as_hash().is_some_and(|keys| {
                keys.keys()
                    .all(|key| matches!(key.as_str(), Some("name" | "if" | "run")))
            })
    };
    for (job, uses) in [
        ("linux-build", runs_cargo as fn(&Yaml) -> bool),
        ("linux-shard", runs_prebuilt),
    ] {
        let steps = jobs[job]["steps"].as_vec().ok_or("no steps")?;
        let installed = steps.iter().position(installs);
        if installed.is_none() || installed > steps.iter().position(uses) {
            return Err(format!("{job} has no pinned toolchain before it needs one"));
        }
    }
    let shard = &jobs["linux-shard"];
    let matrix = shard["strategy"]["matrix"].as_hash().ok_or("no shards")?;
    let shards = shard["strategy"]["matrix"]["shard"].as_vec();
    if matrix.len() != 1 || shards.is_none_or(|s| s.len() < 2) {
        return Err("the shards are not one plain list".into());
    }
    if jobs["upgrade"]["needs"].as_str() != Some("linux-build") {
        return Err("upgrade does not wait for the build it starts".into());
    }
    let order = [
        r#"lib=$(scripts/fetch-ort.sh x86_64-unknown-linux-gnu "$RUNNER_TEMP/ort") echo "ORT_DYLIB_PATH=$lib" >>"$GITHUB_ENV""#,
        TAKE_BRAIN,
        UPGRADE_CHECK,
    ]
    .map(|command| runs("upgrade").iter().position(|run| run == command));
    if order.contains(&None) || !order.is_sorted() {
        return Err("upgrade does not start the brain linux-build built".into());
    }
    let verdict = &jobs["linux"];
    let needs: Vec<&str> = verdict["needs"]
        .as_vec()
        .into_iter()
        .flatten()
        .filter_map(Yaml::as_str)
        .collect();
    if shard["needs"].as_str() != Some("linux-build")
        || needs != ["linux-build", "linux-shard", "upgrade"]
        || verdict["name"].as_str() != Some("test (ubuntu-24.04)")
        || runs("linux")
            != [
                r#"test "${{ needs.linux-build.result }} ${{ needs.linux-shard.result }} ${{ needs.upgrade.result }}" = "success success success""#,
            ]
    {
        return Err(
            "test (ubuntu-24.04) does not wait for every shard and the upgrade to pass".into(),
        );
    }
    // The matrix entry that keeps the rest of Linux's checks takes another name, or two checks would
    // report under the required one. Every other system still runs both lots itself, team sync's cut on a
    // pull request to the tests the feature adds, which `every_team_sync_test_is_named_sync` holds.
    let test = &jobs["test"];
    if test["name"].as_str()
        != Some(
            "${{ matrix.os == 'ubuntu-24.04' && 'lint (ubuntu-24.04)' || format('test ({0})', matrix.os) }}",
        )
    {
        return Err("the Linux matrix entry reports under the required name".into());
    }
    for run in [
        "cargo nextest run --workspace --locked",
        r#"cargo nextest run -p brain --locked --features team-sync ${{ github.event_name == 'pull_request' && '-E "test(#sync*)"' || '' }}"#,
    ] {
        let whole = test["steps"].as_vec().into_iter().flatten().any(|s| {
            s["run"].as_str() == Some(run)
                && s["if"].as_str()
                    == Some("matrix.os != 'ubuntu-24.04' && steps.queue.outputs.proved != 'true'")
        });
        if !whole {
            return Err(format!("macOS and Windows do not run `{run}`"));
        }
    }
    Ok(())
}

#[test]
fn ci_splits_the_linux_tests_and_loses_none() {
    let workflow = fs::read_to_string(root().join(".github/workflows/ci.yml")).unwrap();
    assert_eq!(linux_tests_are_split_whole(&workflow), Ok(()));
    let missed: Vec<&str> = [
        ("the check may be skipped", "    if: ${{ always() }}\n", ""),
        (
            "cancelled shards",
            "    if: ${{ always() }}\n",
            "    if: ${{ !cancelled() }}\n",
        ),
        (
            "a skipped shard passes",
            "= \"success success success\"",
            "!= \"success failure success\"",
        ),
        (
            "a build not asked about",
            "needs: [linux-build, linux-shard, upgrade]",
            "needs: [linux-shard, upgrade]",
        ),
        (
            "an upgrade not waited for",
            "needs: [linux-build, linux-shard, upgrade]",
            "needs: [linux-build, linux-shard]",
        ),
        (
            "an upgrade not asked about",
            " ${{ needs.upgrade.result }}\" = \"success success success\"",
            "\" = \"success success\"",
        ),
        (
            "a shard of its own count",
            "/${{ strategy.job-total }}",
            "/4",
        ),
        (
            "the same shard each time",
            "${{ strategy.job-index }} + 1",
            "1",
        ),
        (
            "a shard left out",
            "        shard: [1, 2, 3]\n",
            "        shard: [1, 2, 3]\n        exclude: [{shard: 2}]\n",
        ),
        (
            "a filtered archive",
            "nextest archive --workspace --locked",
            "nextest archive --workspace --locked -E 'not test(slow)'",
        ),
        (
            "a team sync archive cut on a pull request",
            "nextest archive -p brain --locked --features team-sync",
            "nextest archive -p brain --locked --features team-sync ${{ github.event_name == 'pull_request' && '-E \"test(#sync*)\"' || '' }}",
        ),
        (
            "a filtered default shard",
            "tests/default.tar.zst\" --extract-to",
            "tests/default.tar.zst\" -E \"test(#sync*)\" --extract-to",
        ),
        (
            "a filtered team sync shard",
            "tests/team-sync.tar.zst\" --extract-to",
            "tests/team-sync.tar.zst\" -E \"test(#sync*)\" --extract-to",
        ),
        (
            "shards on drafts alone",
            "    needs: linux-build\n",
            "    needs: linux-build\n    if: github.event.pull_request.draft\n",
        ),
        (
            "no shard ever",
            "    needs: linux-build\n",
            "    needs: linux-build\n    if: false\n",
        ),
        (
            "no build ever",
            "  linux-build:\n",
            "  linux-build:\n    if: false\n",
        ),
        (
            "a shard let fail",
            "    needs: linux-build\n",
            "    needs: linux-build\n    continue-on-error: true\n",
        ),
        (
            "a skipped verdict",
            "      - name: Every Linux shard passed\n",
            "      - name: Every Linux shard passed\n        if: false\n",
        ),
        (
            "a verdict let fail",
            "      - name: Every Linux shard passed\n",
            "      - name: Every Linux shard passed\n        continue-on-error: true\n",
        ),
        (
            "a verdict on another runner",
            "    if: ${{ always() }}\n    runs-on: ubuntu-24.04\n",
            "    if: ${{ always() }}\n    runs-on: macos-15\n",
        ),
        (
            "a second required name",
            "'lint (ubuntu-24.04)'",
            "'test (ubuntu-24.04)'",
        ),
        (
            "Windows runs less",
            "- if: matrix.os != 'ubuntu-24.04'",
            "- if: matrix.os == 'macos-15'",
        ),
        (
            "macOS and Windows run nothing on main",
            "- if: matrix.os != 'ubuntu-24.04' && steps.queue.outputs.proved != 'true'",
            "- if: matrix.os != 'ubuntu-24.04' && github.event_name != 'push'",
        ),
        (
            "an answer of its own",
            "proved: ${{ steps.queue.outputs.proved }}",
            "proved: true",
        ),
    ]
    .into_iter()
    .filter(|(_, from, to)| linux_tests_are_split_whole(&planted(&workflow, from, to)).is_ok())
    .map(|(name, ..)| name)
    .collect();
    assert_eq!(missed, Vec::<&str>::new());
}

#[test]
fn a_pull_request_that_skips_the_upgrade_is_found() {
    let workflow = fs::read_to_string(root().join(".github/workflows/ci.yml")).unwrap();
    assert_eq!(linux_tests_are_split_whole(&workflow), Ok(()));
    let needs = "    needs: linux-build\n";
    let check = format!("if: {SHARD_TESTS}\n        run: {UPGRADE_CHECK}\n");
    let missed: Vec<&str> = [
        ("no job", "\n  upgrade:\n", "\n  another:\n".to_string()),
        ("skipped", needs, format!("{needs}    if: false\n")),
        (
            "let fail",
            needs,
            format!("{needs}    continue-on-error: true\n"),
        ),
        ("no build", needs, String::new()),
        (
            "on a reused push, with nothing to start",
            check.as_str(),
            format!("run: {UPGRADE_CHECK}\n"),
        ),
        (
            "on no pull request",
            check.as_str(),
            format!("if: github.event_name == 'push'\n        run: {UPGRADE_CHECK}\n"),
        ),
        (
            "its failure passed over",
            UPGRADE_CHECK,
            format!("{UPGRADE_CHECK} || true"),
        ),
        (
            "its step let fail",
            check.as_str(),
            format!("continue-on-error: true\n        {check}"),
        ),
        ("another release", "v0.14.1", "v0.14.0".to_string()),
        (
            "another build",
            "tests/default.tar.zst",
            "tests/team-sync.tar.zst".to_string(),
        ),
        (
            "no runtime",
            "scripts/fetch-ort.sh x86_64-unknown-linux-gnu",
            "scripts/fetch-ort.sh aarch64-apple-darwin".to_string(),
        ),
    ]
    .into_iter()
    .filter(|(name, from, to)| {
        let planted = match *name {
            "no job" => planted(&workflow, from, to),
            _ => planted_in(&workflow, "upgrade", from, to),
        };
        linux_tests_are_split_whole(&planted).is_ok()
    })
    .map(|(name, ..)| name)
    .collect();
    assert_eq!(missed, Vec::<&str>::new());
}

/// A test may run cargo (`env!("CARGO")`), which is there only where the toolchain is.
#[test]
fn a_shard_without_the_toolchain_is_refused() {
    let workflow = fs::read_to_string(root().join(".github/workflows/ci.yml")).unwrap();
    assert_eq!(linux_tests_are_split_whole(&workflow), Ok(()));
    let step =
        format!("      - name: Toolchain\n        if: {SHARD_TESTS}\n        run: {TOOLCHAIN}\n");
    let without = planted_in(&workflow, "linux-shard", &step, "");
    let with = |to: &str| planted_in(&workflow, "linux-shard", &step, to);
    let command = format!("run: {TOOLCHAIN}\n");
    let refused = Err("linux-shard has no pinned toolchain before it needs one".to_string());
    for (name, planted) in [
        ("no step", without.clone()),
        (
            "after the tests",
            planted(&without, "\n  upgrade:\n", &format!("\n{step}  upgrade:\n")),
        ),
        (
            "another toolchain",
            with(&step.replace(&command, "run: rustup toolchain install stable\n")),
        ),
        (
            "another toolchain by a variable",
            with(&format!(
                "{step}        env:\n          RUSTUP_TOOLCHAIN: stable\n"
            )),
        ),
        (
            "another folder's toolchain",
            with(&format!("{step}        working-directory: /tmp\n")),
        ),
        (
            "a comment that names it",
            with(&step.replace(&command, &format!("run: \"true # {TOOLCHAIN}\"\n"))),
        ),
    ] {
        assert_eq!(linux_tests_are_split_whole(&planted), refused, "{name}");
    }
    for (name, planted) in [
        ("may be skipped", with(&step.replace(SHARD_TESTS, "false"))),
        (
            "may fail",
            with(&format!("{step}        continue-on-error: true\n")),
        ),
        (
            "is fetched for a reused push",
            with(&step.replace(&format!("        if: {SHARD_TESTS}\n"), "")),
        ),
    ] {
        assert!(linux_tests_are_split_whole(&planted).is_err(), "{name}");
    }
}

#[test]
fn a_push_the_queue_passed_leaves_out_only_the_linux_tests() {
    let workflow = fs::read_to_string(root().join(".github/workflows/ci.yml")).unwrap();
    let archives = format!("if: {BUILD_TESTS}\n        run: cargo nextest archive");
    let fills = format!("if: {BUILD_FILLS}\n        run: |\n");
    let shard = format!("if: {SHARD_TESTS}\n        run: |\n          cargo-nextest");
    let upload = format!("- if: {BUILD_TESTS}\n        uses: actions/upload-artifact@");
    let missed: Vec<&str> = [
        (
            "a lock file that changes saves no cache",
            "linux-build",
            fills.as_str(),
            format!("if: {BUILD_TESTS}\n        run: |\n"),
        ),
        (
            "the cache is filled for one pass alone",
            "linux-build",
            "          cargo nextest run -p brain --locked --features team-sync --no-run\n",
            String::new(),
        ),
        (
            "the cache is filled with another build",
            "linux-build",
            "cargo nextest run --workspace --locked --no-run",
            "cargo nextest run --workspace --locked --release --no-run".into(),
        ),
        (
            "a reused push makes an archive nobody takes",
            "linux-build",
            archives.as_str(),
            format!("if: {BUILD_COMPILES}\n        run: cargo nextest archive"),
        ),
        (
            "a push the queue did not pass builds nothing",
            "linux-build",
            archives.as_str(),
            "if: steps.rust.outputs.cache-hit != 'true'\n        run: cargo nextest archive".into(),
        ),
        (
            "a reused push builds again",
            "linux-build",
            archives.as_str(),
            "run: cargo nextest archive".into(),
        ),
        (
            "the archives are kept from the shards",
            "linux-build",
            upload.as_str(),
            "- if: github.event_name != 'push'\n        uses: actions/upload-artifact@".into(),
        ),
        (
            "the queue asks itself",
            "linux-build",
            "if: github.event_name == 'push'",
            "if: github.event_name != 'pull_request'".into(),
        ),
        (
            "another job answers",
            "linux-build",
            "\"test (ubuntu-24.04)\"",
            "\"linux-build\"".into(),
        ),
        (
            "the toolchain answers for the cache",
            "linux-build",
            "- id: rust\n        uses",
            "- uses".into(),
        ),
        (
            "a second step answers for the queue in capitals",
            "linux-build",
            "      - run: mkdir",
            "      - id: Queue\n        run: true\n      - run: mkdir".into(),
        ),
        (
            "a second step answers for the cache in capitals",
            "linux-build",
            "      - run: mkdir",
            "      - id: RUST\n        run: true\n      - run: mkdir".into(),
        ),
        (
            "a step id that is no text",
            "linux-build",
            "      - run: mkdir",
            "      - id: [queue]\n        run: true\n      - run: mkdir".into(),
        ),
        (
            "a step id that is empty",
            "linux-build",
            "      - run: mkdir",
            "      - id:\n        run: true\n      - run: mkdir".into(),
        ),
        (
            "no shard tests a push",
            "linux-shard",
            shard.as_str(),
            "if: github.event_name != 'push'\n        run: |\n          cargo-nextest".into(),
        ),
        (
            "the shards test a reused push",
            "linux-shard",
            shard.as_str(),
            "run: |\n          cargo-nextest".into(),
        ),
        (
            "a condition that is no text",
            "linux-shard",
            "- name: Models\n",
            "- name: Models\n        if: false\n".into(),
        ),
        (
            "a reused push skips its shards",
            "linux-shard",
            "    needs: linux-build\n",
            format!("    needs: linux-build\n    if: {SHARD_TESTS}\n"),
        ),
    ]
    .into_iter()
    .filter(|(_, job, from, to)| {
        linux_tests_are_split_whole(&planted_in(&workflow, job, from, to)).is_ok()
    })
    .map(|(name, ..)| name)
    .collect();
    assert_eq!(missed, Vec::<&str>::new());
}

/// A shard rerun days later reads an archive another job's cargo-nextest wrote, and `test` runs the same
/// tests on the other systems, so every job that calls nextest installs the one version, in full: a
/// range or no version at all would take whatever is newest on the day.
fn nextest_is_one_version(workflow: &str) -> Result<(), String> {
    let docs = YamlLoader::load_from_str(workflow).map_err(|e| e.to_string())?;
    let mut pins: Vec<(&str, &str)> = Vec::new();
    for (name, job) in docs[0]["jobs"].as_hash().ok_or("no jobs")? {
        let name = name.as_str().ok_or("a job with no name")?;
        let steps = || job["steps"].as_vec().into_iter().flatten();
        let tools: Vec<&str> = steps()
            .filter_map(|s| s["with"]["tool"].as_str())
            .filter(|tool| tool.contains("nextest"))
            .collect();
        let calls = steps().any(|s| s["run"].as_str().is_some_and(|r| r.contains("nextest")));
        match tools[..] {
            [] if !calls => {}
            [tool] => pins.push((name, tool)),
            _ => {
                return Err(format!(
                    "{name} does not install one cargo-nextest: {tools:?}"
                ));
            }
        }
    }
    for (name, tool) in &pins {
        let whole = tool.strip_prefix("cargo-nextest@").is_some_and(|version| {
            let parts: Vec<&str> = version.split('.').collect();
            parts.len() == 3
                && parts
                    .iter()
                    .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        });
        if !whole {
            return Err(format!("{name} installs {tool}, which is no full version"));
        }
        if *tool != pins[0].1 {
            return Err(format!(
                "{name} installs {tool}, {} {}",
                pins[0].0, pins[0].1
            ));
        }
    }
    for job in ["test", "linux-build", "linux-shard"] {
        if !pins.iter().any(|(name, _)| *name == job) {
            return Err(format!("{job} installs no cargo-nextest"));
        }
    }
    Ok(())
}

#[test]
fn every_job_that_runs_nextest_installs_the_same_version() {
    let workflow = fs::read_to_string(root().join(".github/workflows/ci.yml")).unwrap();
    assert_eq!(nextest_is_one_version(&workflow), Ok(()));
    let at = workflow.find("tool: cargo-nextest@").expect("no pin");
    let pin = workflow[at..].lines().next().unwrap();
    let mut missed = Vec::new();
    for job in ["test", "linux-build", "linux-shard"] {
        for to in [
            "tool: cargo-nextest@0.0.1",
            "tool: cargo-nextest",
            "tool: cargo-nextest@0.9",
            "tool: cargo-nextest@latest",
            "tool: just",
        ] {
            if nextest_is_one_version(&planted_in(&workflow, job, pin, to)).is_ok() {
                missed.push(format!("{job}: {to}"));
            }
        }
    }
    // The same wrong pin in all three is still no pin.
    for to in ["tool: cargo-nextest", "tool: cargo-nextest@0.9"] {
        if nextest_is_one_version(&workflow.replace(pin, to)).is_ok() {
            missed.push(format!("everywhere: {to}"));
        }
    }
    let extra = format!("{workflow}\n  another:\n    steps:\n      - run: cargo nextest run\n");
    if nextest_is_one_version(&extra).is_ok() {
        missed.push("a job that installs none".into());
    }
    assert_eq!(missed, Vec::<String>::new());
}

/// `test (ubuntu-24.04)` only waits, so `queue-proved.sh` asks about the jobs behind it, by the names
/// GitHub gives them: the Linux entry of the test matrix, the build, each shard there is and the upgrade. One it
/// did not ask about could fail in the queue and still be left out on main.
fn the_queue_answers_for_all_of_linux(workflow: &str, script: &str) -> Result<(), String> {
    let docs = YamlLoader::load_from_str(workflow).map_err(|e| e.to_string())?;
    let jobs = &docs[0]["jobs"];
    let mut ran = Vec::new();
    let named = jobs["test"]["name"].as_str().unwrap_or_default();
    let lint = named.split('\'').nth(3).ok_or("no Linux entry")?;
    ran.push(lint.to_string());
    for job in ["linux-build", "linux-shard", "upgrade"] {
        if !jobs[job]["name"].is_badvalue() {
            return Err(format!("{job} reports under another name"));
        }
    }
    ran.push("linux-build".to_string());
    for shard in jobs["linux-shard"]["strategy"]["matrix"]["shard"]
        .as_vec()
        .ok_or("no shards")?
    {
        let shard = shard.as_i64().ok_or("a shard is no number")?;
        ran.push(format!("linux-shard ({shard})"));
    }
    ran.push("upgrade".to_string());
    let asked: Vec<&str> = script
        .split_once("[ \"$JOB\" != 'test (ubuntu-24.04)' ] || JOB='")
        .and_then(|(_, rest)| rest.split_once("'\n"))
        .map(|(list, _)| list.lines().collect())
        .ok_or("the script does not name the Linux jobs")?;
    if asked != ran {
        return Err(format!("the queue is asked about {asked:?}, not {ran:?}"));
    }
    Ok(())
}

#[test]
fn a_reused_linux_run_is_proved_by_every_linux_job() {
    let read = |file: &str| fs::read_to_string(root().join(file)).unwrap();
    let workflow = read(".github/workflows/ci.yml");
    let script = read("scripts/queue-proved.sh").replace("\r\n", "\n");
    assert_eq!(
        the_queue_answers_for_all_of_linux(&workflow, &script),
        Ok(())
    );
    for (from, to) in [
        ("shard: [1, 2, 3]", "shard: [1, 2, 3, 4]"),
        ("'lint (ubuntu-24.04)'", "'lint'"),
        ("  linux-build:\n", "  linux-build:\n    name: build\n"),
        (
            "    needs: linux-build\n",
            "    needs: linux-build\n    name: shard\n",
        ),
    ] {
        let planted = planted(&workflow, from, to);
        assert!(
            the_queue_answers_for_all_of_linux(&planted, &script).is_err(),
            "{to}"
        );
    }
    for left_out in [
        "lint (ubuntu-24.04)\n",
        "linux-build\n",
        "linux-shard (2)\n",
        "linux-shard (3)\n",
        "\nupgrade",
    ] {
        let planted = planted(&script, left_out, "");
        assert!(
            the_queue_answers_for_all_of_linux(&workflow, &planted).is_err(),
            "{left_out}"
        );
    }
}

/// Both scripts leave the checks that wait for the shards and for the macOS test out by their names and their
/// last steps'. With another name on either, that check counts as a real failure, and a lost job is never
/// rerun or put back.
fn reruns_know_the_waiting_checks(workflow: &str, script: &str) -> Result<(), String> {
    let docs = YamlLoader::load_from_str(workflow).map_err(|e| e.to_string())?;
    for (job, required) in [("linux", "test (ubuntu-24.04)"), ("mac", "test (macos-15)")] {
        let check = &docs[0]["jobs"][job];
        // The macOS check takes another name on a draft, and the required one otherwise.
        let named = check["name"].as_str().is_some_and(|name| {
            name == required || name.ends_with(&format!(" || '{required}' }}}}"))
        });
        if !named {
            return Err(format!("{job} does not report {required}"));
        }
        let step = check["steps"]
            .as_vec()
            .and_then(|steps| steps.last())
            .and_then(|step| step["name"].as_str())
            .ok_or(format!("{job}'s last step has no name"))?;
        for wanted in [format!("\"{required}\""), format!("index(\"{step}\")")] {
            if !script.contains(&wanted) {
                return Err(format!("the script does not look for `{wanted}`"));
            }
        }
    }
    Ok(())
}

#[test]
fn reruns_find_the_waiting_checks_by_their_steps() {
    let workflow = fs::read_to_string(root().join(".github/workflows/ci.yml")).unwrap();
    for file in ["rerun-unacquired.sh", "requeue-unacquired.sh"] {
        let script = fs::read_to_string(root().join("scripts").join(file)).unwrap();
        assert_eq!(
            reruns_know_the_waiting_checks(&workflow, &script),
            Ok(()),
            "{file}"
        );
        for (in_ci, in_script, to) in [
            (
                "Every Linux shard passed",
                "Every Linux shard passed",
                "All Linux shards passed",
            ),
            (
                "    name: test (ubuntu-24.04)",
                "\"test (ubuntu-24.04)\"",
                "    name: tests",
            ),
            (
                "The macOS test passed",
                "The macOS test passed",
                "macOS passed",
            ),
            ("|| 'test (macos-15)'", "\"test (macos-15)\"", "|| 'mac'"),
        ] {
            let in_ci = planted(&workflow, in_ci, to);
            let in_script = planted(&script, in_script, to);
            assert!(
                reruns_know_the_waiting_checks(&in_ci, &script).is_err(),
                "{file}: {to}"
            );
            assert!(
                reruns_know_the_waiting_checks(&workflow, &in_script).is_err(),
                "{file}: {to}"
            );
        }
    }
}

/// The scripts that hold the two macOS tests' names, each with what stands before and after its copy of the
/// rule that says mac-first never got a runner, if it holds one. queue-proved.sh asks of any job whether it
/// had a runner, in words of its own.
const MAC_NAME_COPIES: [(&str, Option<(&str, &str)>); 5] = [
    (
        "rerun-unacquired.sh",
        Some((
            "mac_first and .status == \"completed\" and ",
            "))] | length",
        )),
    ),
    (
        "keep-macs.sh",
        Some((
            "mac_first and .status == \"completed\" and ",
            ")) as $again",
        )),
    ),
    (
        "mac-second-try.sh",
        Some((
            "or .[0].status != \"completed\" then \"unsure\" else .[0] | ",
            " end'",
        )),
    ),
    ("requeue-unacquired.sh", None),
    ("queue-proved.sh", None),
];

/// What stands between the one `before` in `text` and the next `after`.
fn between<'a>(text: &'a str, before: &str, after: &str) -> Result<&'a str, String> {
    let mut parts = text.split(before).skip(1);
    match (parts.next(), parts.next()) {
        (Some(rest), None) => rest
            .split_once(after)
            .map(|(copy, _)| copy)
            .ok_or(format!("no `{after}` after `{before}`")),
        _ => Err(format!("not one `{before}`")),
    }
}

/// Each script asks GitHub by itself, so each holds its own copy of the names GitHub gives the two macOS tests
/// and of the rule for a first one that got no runner. A copy that differs has two scripts disagree about one
/// run. `scripts` is every script that is no test, by its file name.
fn the_mac_copies_agree(scripts: &BTreeMap<String, String>) -> Result<(), String> {
    let mut names: BTreeMap<(&str, String), &str> = BTreeMap::new();
    let mut rules: BTreeMap<String, &str> = BTreeMap::new();
    for (file, script) in scripts {
        // A copy may break its lines where it likes.
        let code: Vec<&str> = script
            .lines()
            .filter(|line| !line.trim_start().starts_with('#'))
            .flat_map(str::split_whitespace)
            .collect();
        let code = code.join(" ");
        let known = MAC_NAME_COPIES.iter().find(|(name, _)| name == file);
        let mut held = false;
        for job in MAC_TESTS {
            // A filter's list, IN("mac-first (macos-15)", "mac-first"), or queue-proved.sh's, a|b.
            let lists = code
                .split("IN(\"")
                .skip(1)
                .filter_map(|rest| rest.split_once("\")"))
                .map(|(list, _)| list.replace("\", \"", "|"));
            let lines = code
                .split('\'')
                .filter(|quoted| quoted.contains('|') && quoted.starts_with("mac-"))
                .map(str::to_owned);
            for list in lists.chain(lines) {
                let of_job: Vec<&str> = list.split('|').filter(|n| n.starts_with(job)).collect();
                if !of_job.is_empty() {
                    held = true;
                    names.insert((job, of_job.join("|")), file);
                }
            }
        }
        match known {
            None if held || code.contains("mac_first") => {
                return Err(format!("{file} holds a copy and is not in the list"));
            }
            Some(_) if !held => return Err(format!("{file} holds no copy of the names")),
            Some((_, Some((before, after)))) => {
                let rule = between(&code, before, after).map_err(|e| format!("{file}: {e}"))?;
                rules.insert(rule.to_owned(), file);
            }
            _ => {}
        }
    }
    if let Some((gone, _)) = MAC_NAME_COPIES
        .iter()
        .find(|(name, _)| !scripts.contains_key(*name))
    {
        return Err(format!("no {gone}"));
    }
    if names.len() != MAC_TESTS.len() {
        return Err(format!("the copies of the names differ: {names:?}"));
    }
    if rules.len() != 1 {
        return Err(format!("the copies of the rule differ: {rules:?}"));
    }
    Ok(())
}

#[test]
fn the_copies_of_the_mac_names_and_of_the_lost_first_try_agree() {
    let scripts: BTreeMap<String, String> = fs::read_dir(root().join("scripts"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter_map(|path| {
            let name = path.file_name()?.to_str()?.to_owned();
            (name.ends_with(".sh") && !name.ends_with(".test.sh"))
                .then(|| (name, fs::read_to_string(&path).unwrap()))
        })
        .collect();
    assert_eq!(the_mac_copies_agree(&scripts), Ok(()));
    let differs = |file: &str, from: &str, to: &str| {
        let mut changed = scripts.clone();
        changed.insert(file.into(), planted(&scripts[file], from, to));
        assert!(
            the_mac_copies_agree(&changed).is_err(),
            "{file}: {from} to {to}"
        );
    };
    for (file, rule) in MAC_NAME_COPIES {
        for job in MAC_TESTS {
            // mac-second-try.sh asks about the first alone.
            if scripts[file].contains(&format!("{job} (macos-15)")) {
                differs(
                    file,
                    &format!("{job} (macos-15)"),
                    &format!("{job} (macos-26)"),
                );
            }
        }
        if rule.is_some() {
            for (from, to) in [
                (
                    ".conclusion == \"failure\")",
                    ".conclusion == \"timed_out\")",
                ),
                (" and (.steps // []) == []", ""),
                ("(.runner_name // \"\") == \"\" and (.steps", "(.steps"),
            ] {
                differs(file, from, to);
            }
        }
    }
    let mut one_more = scripts.clone();
    one_more.insert("new.sh".into(), scripts["requeue-unacquired.sh"].clone());
    assert!(the_mac_copies_agree(&one_more).is_err());
}

/// The step that gives every later step of its job six tests at once.
const SIX_AT_ONCE: &str = r#"echo "NEXTEST_TEST_THREADS=6" >>"$GITHUB_ENV""#;

/// Whether a step runs on `os` whatever else is so: it has no condition, or one that asks about
/// `matrix.os` alone. A condition that asks anything else may not hold, so it does not count.
fn always_on(step: &Yaml, os: &str) -> bool {
    let Some(condition) = step["if"].as_str() else {
        return step["if"].is_badvalue();
    };
    condition.split("&&").all(|term| {
        let words: Vec<&str> = term.split_whitespace().collect();
        match words[..] {
            ["matrix.os", "==", named] => named == format!("'{os}'"),
            ["matrix.os", "!=", named] => named != format!("'{os}'"),
            _ => false,
        }
    })
}

/// Whether a step runs tests with nextest, and not only builds them.
fn runs_tests(step: &Yaml) -> bool {
    nextest_calls(step, "cargo")
        .iter()
        .any(|call| call.iter().any(|w| w == "run") && !call.iter().any(|w| w == "--no-run"))
}

/// Both Mac jobs run every test pass six tests at once: a step that always runs on the job's own
/// system says so ahead of the first pass, and no pass says a number of its own.
fn the_mac_runs_six_at_once(workflow: &str) -> Result<(), String> {
    let docs = YamlLoader::load_from_str(workflow).map_err(|e| e.to_string())?;
    for name in MAC_TESTS {
        let job = &docs[0]["jobs"][name];
        let systems = job["strategy"]["matrix"]["os"]
            .as_vec()
            .filter(|systems| !systems.is_empty())
            .ok_or(format!("{name} names no system"))?;
        let steps = job["steps"]
            .as_vec()
            .ok_or(format!("{name} has no steps"))?;
        let first = steps
            .iter()
            .position(runs_tests)
            .ok_or(format!("{name} runs no tests"))?;
        for os in systems {
            let os = os
                .as_str()
                .ok_or(format!("{name} has a system with no name"))?;
            let set = steps
                .iter()
                .position(|s| {
                    s["run"].as_str().map(str::trim) == Some(SIX_AT_ONCE) && always_on(s, os)
                })
                .ok_or(format!("{name} has no step that sets six at once on {os}"))?;
            if set > first {
                return Err(format!("{name} sets six at once after its first tests"));
            }
        }
        for step in steps.iter().filter(|step| runs_tests(step)) {
            // Every word of the script, because a `&&` in an expression ends what `nextest_calls` reads.
            let flagged = step["run"]
                .as_str()
                .unwrap_or_default()
                .split_whitespace()
                .map(|word| word.trim_start_matches(['"', '\'']))
                .any(|word| {
                    word.starts_with("-j")
                        || word.starts_with("--jobs")
                        || word.starts_with("--test-threads")
                });
            if flagged {
                return Err(format!("{name} passes a test step its own number at once"));
            }
            if !step["env"]["NEXTEST_TEST_THREADS"].is_badvalue() {
                return Err(format!("{name} gives a test step its own number in env"));
            }
        }
    }
    Ok(())
}

#[test]
fn the_mac_tests_run_six_at_once() {
    let workflow = fs::read_to_string(root().join(".github/workflows/ci.yml")).unwrap();
    assert_eq!(the_mac_runs_six_at_once(&workflow), Ok(()));
    let step = format!(
        "      - name: Six tests at once\n        if: matrix.os == 'macos-15'\n        run: {SIX_AT_ONCE}\n"
    );
    let pass = "        run: cargo nextest run --workspace --locked\n";
    let sync = "run: cargo nextest run -p brain --locked --features team-sync ${{ github.event_name == 'pull_request' && '-E \"test(#sync*)\"' || '' }}";
    let none_on = |job: &str, os: &str| format!("{job} has no step that sets six at once on {os}");
    let flag = "mac-first passes a test step its own number at once";
    let removed = planted(&workflow, &step, "");
    for (fault, broken, said) in [
        (
            "the step removed",
            removed.clone(),
            none_on("mac-first", "macos-15"),
        ),
        (
            "the step after the first test pass",
            planted(&removed, pass, &format!("{pass}{step}")),
            "mac-first sets six at once after its first tests".into(),
        ),
        (
            "three at once",
            planted(
                &workflow,
                "NEXTEST_TEST_THREADS=6",
                "NEXTEST_TEST_THREADS=3",
            ),
            none_on("mac-first", "macos-15"),
        ),
        (
            "a condition that may not hold",
            planted(
                &workflow,
                "if: matrix.os == 'macos-15'\n        run: echo \"NEXTEST",
                "if: matrix.os == 'macos-15' && github.event_name == 'push'\n        run: echo \"NEXTEST",
            ),
            none_on("mac-first", "macos-15"),
        ),
        (
            "the first job on another system",
            planted_in(&workflow, "mac-first", "os: [macos-15]", "os: [macos-26]"),
            none_on("mac-first", "macos-26"),
        ),
        (
            "the second job on another system",
            planted_in(&workflow, "mac-second", "os: [macos-15]", "os: [macos-26]"),
            none_on("mac-second", "macos-26"),
        ),
        (
            "the second job with steps of its own",
            planted_in(
                &workflow,
                "mac-second",
                "    steps: *test_steps\n",
                "    steps:\n      - run: cargo nextest run --workspace --locked\n",
            ),
            none_on("mac-second", "macos-15"),
        ),
        (
            "--test-threads on the team sync pass",
            planted(&workflow, sync, &format!("{sync} --test-threads 3")),
            flag.into(),
        ),
        (
            "-j on the first pass",
            planted(&workflow, pass, &pass.replace("--locked", "--locked -j3")),
            flag.into(),
        ),
        (
            "a number in a pass's env",
            planted(
                &workflow,
                pass,
                &format!("{pass}        env:\n          NEXTEST_TEST_THREADS: 3\n"),
            ),
            "mac-first gives a test step its own number in env".into(),
        ),
    ] {
        assert_eq!(the_mac_runs_six_at_once(&broken), Err(said), "{fault}");
    }
}

/// A release is built from nothing: no cache a branch or an earlier run wrote reaches what ships.
#[test]
fn release_builds_without_a_compile_cache() {
    let workflow = fs::read_to_string(root().join(".github/workflows/release.yml")).unwrap();
    assert_eq!(release_is_uncached(&workflow), Ok(()));
    let step = "      - name: Toolchain\n";
    let add = |uses: &str| format!("      - uses: {uses}\n{step}");
    let missed: Vec<String> = [
        (step, add("Swatinem/rust-cache@v2")),
        (step, add("swatinem/Rust-Cache@v2")),
        (step, add("actions-rust-lang/setup-rust-toolchain@v1")),
        (step, add("mozilla-actions/sccache-action@v0.0.9")),
        (
            step,
            add("actions/cache@v4\n        with:\n          path: .model-cache"),
        ),
        ("path: .model-cache\n", "path: target\n".to_string()),
    ]
    .into_iter()
    .filter(|(from, to)| release_is_uncached(&planted(&workflow, from, to)).is_ok())
    .map(|(_, to)| to)
    .collect();
    assert_eq!(missed, Vec::<String>::new());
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

/// `registry.yml` as it is held, without the checkout's commit, which a version bump moves.
const REGISTRY_WORKFLOW: &str = r#"
name: registry
on:
  release:
    types: [released]
  workflow_dispatch:
    inputs:
      tag:
        description: The latest release, such as v0.8.0
        required: true
permissions:
  contents: read
jobs:
  list:
    if: github.repository == 'omit-nz/brain' && (github.event_name == 'release' || github.ref == 'refs/heads/main')
    concurrency:
      group: registry-${{ github.event.release.tag_name || inputs.tag }}-${{ github.event_name == 'release' || github.ref == 'refs/heads/main' }}
      cancel-in-progress: false
    runs-on: ubuntu-24.04
    permissions:
      contents: read
      actions: read
      attestations: read
      id-token: write
    env:
      TAG: ${{ github.event.release.tag_name || inputs.tag }}
    steps:
      - uses: actions/checkout@PIN
        with:
          persist-credentials: false
      - name: The entry, from the release
        env:
          GH_TOKEN: ${{ github.token }}
        run: bash scripts/registry-entry.sh "$TAG" "$RUNNER_TEMP/server.json"
      - name: The publisher
        run: |
          set -euo pipefail
          cd "$RUNNER_TEMP"
          curl --retry 5 --retry-all-errors --proto '=https' --proto-redir '=https' -fsSL -o publisher.tgz \
            https://github.com/modelcontextprotocol/registry/releases/download/v1.8.41/mcp-publisher_linux_amd64.tar.gz
          echo "19c312e8ca959461cdcd66dd64439a0cbfba0ba0ad546faf9ab2b69d66955821  publisher.tgz" | sha256sum -c -
          tar -xzf publisher.tgz mcp-publisher
      - name: Publish
        run: |
          set -euo pipefail
          "$RUNNER_TEMP/mcp-publisher" login github-oidc
          "$RUNNER_TEMP/mcp-publisher" publish --skip-existing "$RUNNER_TEMP/server.json"
"#;

/// A registry listing is permanent, so the whole workflow that writes one is held: a change to it
/// is a change here too. Comments are free.
fn is_the_held_registry_workflow(workflow: &str) -> Result<(), String> {
    let checkout = "uses: actions/checkout@";
    let pin: String = workflow
        .split_once(checkout)
        .ok_or("no checkout")?
        .1
        .chars()
        .take_while(|c| !c.is_whitespace())
        .collect();
    if pin.len() != 40 || !pin.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("the checkout is not pinned to a commit: {pin}"));
    }
    let found = workflow.replacen(&format!("{checkout}{pin}"), &format!("{checkout}PIN"), 1);
    let load = |text: &str| YamlLoader::load_from_str(text).map_err(|e| e.to_string());
    if load(&found)? != load(REGISTRY_WORKFLOW)? {
        return Err("registry.yml is not the workflow held here".into());
    }
    Ok(())
}

#[test]
fn the_registry_workflow_is_held_whole() {
    let workflow = fs::read_to_string(root().join(".github/workflows/registry.yml"))
        .unwrap()
        .replace("\r\n", "\n");
    assert_eq!(is_the_held_registry_workflow(&workflow), Ok(()));
    let commented = workflow.replacen("jobs:\n", "# a note\njobs:\n", 1);
    assert_eq!(is_the_held_registry_workflow(&commented), Ok(()));
    let publish = "      - name: Publish\n";
    for (from, to) in [
        ("github.repository == 'omit-nz/brain' && ", ""),
        ("[released]", "[published]"),
        ("cancel-in-progress: false", "cancel-in-progress: true"),
        (
            publish,
            "      - name: Publish\n        continue-on-error: true\n",
        ),
        (publish, "      - run: true\n      - name: Publish\n"),
        ("jobs:\n", "env:\n  BASH_ENV: x\njobs:\n"),
        ("sha256sum -c -", "true"),
        ("actions/checkout@", "actions/checkout@v5 # "),
    ] {
        let planted = workflow.replacen(from, to, 1);
        assert_ne!(planted, workflow, "{from:?} is not in registry.yml");
        assert!(is_the_held_registry_workflow(&planted).is_err(), "{to:?}");
    }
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
    files.extend(agy_plugin_files());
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

/// Every file of the Antigravity plugin's templates, with its text.
fn agy_plugin_files() -> Vec<(PathBuf, String)> {
    let files: Vec<_> = fs::read_dir(root().join("plugin-agy"))
        .expect("plugin-agy/")
        .map(|e| e.unwrap().path())
        .map(|p| {
            let text = fs::read_to_string(&p).expect("plugin-agy/ holds text files only");
            (p, text)
        })
        .collect();
    assert!(!files.is_empty());
    files
}

/// Why the Antigravity plugin is more than a door to `brain hook --door antigravity`, if it is.
fn thick_agy_door(files: &[(PathBuf, String)]) -> Vec<String> {
    let mut out = Vec::new();
    for (path, text) in files {
        let name = path.file_name().unwrap().to_string_lossy();
        if [".js", ".mjs", ".ts", ".py", ".sh"]
            .iter()
            .any(|x| name.ends_with(x))
        {
            out.push(format!("{name}: a script"));
        }
        if name == "SKILL.md" && !(text.contains("Conversation ID") && text.contains("session")) {
            out.push(
                "SKILL.md: does not tell the agent to pass its Conversation ID as session".into(),
            );
        }
        if name != "hooks.json" {
            continue;
        }
        let hooks: serde_json::Value = serde_json::from_str(text).expect("hooks.json is JSON");
        let events = hooks["brain"].as_object().expect("brain");
        // A PreToolUse hook that answers allow would skip the person's own say-so.
        if events.len() != 4 || events.contains_key("PreToolUse") {
            out.push("the four events, and no PreToolUse".to_string());
        }
        for (event, point, matcher) in [
            ("SessionStart", "session-start", None),
            ("PreInvocation", "prompt", None),
            ("Stop", "stop", None),
            (
                "PostToolUse",
                "post-write",
                Some(
                    "write_file|edit_file|write_to_file|replace_file_content|multi_replace_file_content",
                ),
            ),
        ] {
            // `{{caller}}` is where the staged copy of a connected tool names its caller.
            let command = format!("'{{{{brain}}}}' hook --door antigravity{{{{caller}}}} {point}");
            let timeout = |v: &serde_json::Value| v["timeout"].as_u64().is_some_and(|t| t <= 10);
            let found = &events.get(event).and_then(|e| e.get(0));
            let hook = match (matcher, found) {
                (Some(m), Some(g)) if g["matcher"] == m => g["hooks"].get(0),
                (None, g) => *g,
                _ => None,
            };
            let ok = hook.is_some_and(|h| {
                h["type"] == "command" && h["command"] == command.as_str() && timeout(h)
            });
            if !ok || events[event].as_array().is_none_or(|a| a.len() != 1) {
                out.push(format!("{event} is not the one call `{command}`"));
            }
        }
    }
    out
}

#[test]
fn the_antigravity_plugin_is_a_thin_door() {
    let files = agy_plugin_files();
    assert!(files.iter().any(|(p, _)| p.ends_with("hooks.json")));
    assert_eq!(thick_agy_door(&files), Vec::<String>::new());
    let thick = [
        (PathBuf::from("plugin-agy/inject.mjs"), String::new()),
        (
            PathBuf::from("plugin-agy/hooks.json"),
            r#"{"brain":{"PreToolUse":[]}}"#.to_string(),
        ),
        (PathBuf::from("plugin-agy/SKILL.md"), "brain".to_string()),
    ];
    assert_eq!(thick_agy_door(&thick).len(), 7);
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
            let command = format!("'{{{{brain}}}}' hook{{{{caller}}}} {point} || true");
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

/// The work tables, read from the migrations that make them.
fn work_tables() -> Vec<String> {
    let mut files = Vec::new();
    sql_files(&root().join("crates/brain-work/migrations"), &mut files);
    let mut tables = Vec::new();
    for (_, text) in files {
        let text = text.to_lowercase();
        let words: Vec<&str> = text
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .filter(|w| !w.is_empty())
            .collect();
        for pair in words.windows(2) {
            // The second is the name in `CREATE TABLE IF NOT EXISTS name`.
            if matches!(pair[0], "table" | "exists") && pair[1].starts_with("work_") {
                tables.push(pair[1].to_string());
            }
        }
    }
    tables
}

/// The files that write a `work_*` table, all but the one that may: a write anywhere else would
/// skip the door's version check and its batch.
fn writing_work(files: &[(PathBuf, String)]) -> Vec<String> {
    let tables = work_tables();
    let writes = |text: &str| {
        // An escape in a string literal is a space in its SQL, and `{}`, `{:}` or `{:?}` stands
        // for a name.
        let text = text
            .replace("\\n", " ")
            .replace("\\t", " ")
            .replace("\\r", " ");
        let text = text.replace("{}", "{name}").replace("{:}", "{name}");
        let text = text.replace("{:?}", "{name}").replace('.', " . ");
        let text = text.to_lowercase();
        let words: Vec<&str> = text
            .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.'))
            .filter(|w| !w.is_empty())
            .collect();
        words.iter().enumerate().any(|(i, word)| {
            let mut before = &words[..i];
            // The word before a dot is the schema of the table after it.
            if let [head @ .., _, "."] = before {
                before = head;
            }
            // `work_` alone is a name with its end filled in: `work_{}`.
            (*word == "work_" || tables.iter().any(|t| t == word))
                && matches!(
                    before,
                    [.., "insert" | "replace", "into"]
                        | [.., "insert", "or", _, "into"]
                        | [.., "update"]
                        | [.., "update", "or", _]
                        | [.., "delete", "from"]
                )
        })
    };
    files
        .iter()
        .map(|(path, text)| (path.to_string_lossy().replace('\\', "/"), text))
        .filter(|(name, text)| !name.ends_with("crates/brain-work/src/applier.rs") && writes(text))
        .map(|(name, _)| name)
        .collect()
}

#[test]
fn only_the_work_applier_writes_work_tables() {
    let mut files = Vec::new();
    for entry in fs::read_dir(root().join("crates")).unwrap() {
        let src = entry.unwrap().path().join("src");
        if src.is_dir() {
            rust_files(&src, &mut files);
        }
    }
    assert!(files.len() > 20);
    assert_eq!(writing_work(&files), Vec::<String>::new());
    let tables = work_tables();
    for table in ["pools", "nodes", "edges", "moves", "clears"] {
        assert!(tables.contains(&format!("work_{table}")), "{table}");
    }
    let at = |path: &str, text: &str| [(PathBuf::from(path), text.to_string())];
    for planted in [
        "conn.execute(\"INSERT INTO work_nodes(id) VALUES (?1)\", [id])",
        "conn.execute(\"INSERT OR IGNORE INTO work_nodes VALUES (?1)\", [id])",
        "conn.execute(\"REPLACE INTO work_nodes(id) VALUES (?1)\", [id])",
        "conn.execute(\"UPDATE work_nodes SET state = 'done'\", [])",
        "conn.execute(\"update or ignore store.work_nodes set state = 'done'\", [])",
        "conn.execute(\"DELETE FROM work_nodes\", [])",
        "conn.execute(\"DELETE FROM \\\n    work_clears WHERE node = ?1\", [id])",
        "conn.execute(r#\"UPDATE \"work_nodes\" SET state = 'done'\"#, [])",
        "conn.execute(\"UPDATE [work_nodes] SET state = 'done'\", [])",
        "conn.execute(\"UPDATE 'work_nodes' SET state = 'done'\", [])",
        "conn.execute(r#\"UPDATE \"store\".\"work_nodes\" SET state = 'done'\"#, [])",
        "conn.execute(\"UPDATE \\\"main\\\".\\\"work_nodes\\\" SET state = 'done'\", [])",
        "conn.execute_batch(\"DELETE FROM notes;UPDATE work_nodes SET state = 'done'\")",
        "conn.execute(\"UPDATE\\nwork_nodes SET state = 'done'\", [])",
        "conn.execute(\"UPDATE\\twork_nodes SET state = 'done'\", [])",
        "conn.execute(\"UPDATE\\rwork_nodes SET state = 'done'\", [])",
        "conn.execute(\"UPDATE cache.work_nodes SET state = 'done'\", [])",
        "conn.execute(&format!(\"DELETE FROM {schema}.work_nodes\"), [])",
        "conn.execute(&format!(\"DELETE FROM {}.work_nodes\", schema), [])",
        "conn.execute(&format!(\"DELETE FROM {:?}.work_nodes\", schema), [])",
        "conn.execute(&format!(\"DELETE FROM {:}.work_nodes\", schema), [])",
        "conn.execute(\"DELETE FROM work_nodes\", []).unwrap();",
        "let sql = \"UPDATE work_nodes\".to_owned();",
        "conn.execute(&format!(\"DELETE FROM work_{}\", kind), [])",
    ] {
        assert_eq!(
            writing_work(&at("crates/brain-work/src/open.rs", planted)).len(),
            1,
            "{planted}"
        );
        let applier = at("crates/brain-work/src/applier.rs", planted);
        assert_eq!(writing_work(&applier), Vec::<String>::new());
    }
    for fine in [
        "conn.prepare(\"SELECT id FROM work_nodes WHERE owner = ?1\")",
        "conn.execute(\"UPDATE notes SET size = 0\", [])",
        "hasher.update(work_id); fn update(work_dir: &Path) {}",
    ] {
        let read = at("crates/brain-work/src/open.rs", fine);
        assert_eq!(writing_work(&read), Vec::<String>::new(), "{fine}");
    }
}

/// Words of building software, one and many. The work graph is for any kind of work, so its core
/// has none.
const SOFTWARE_WORDS: &[&str] = &[
    "repo", "repos", "branch", "branches", "pr", "prs", "merge", "merges", "deploy", "deploys",
    "commit", "commits",
];

/// Each software word in `files`, comments too, as `path: word`. A name is split at `_` and where
/// a capital starts a word, so `MergeDone`, `PRState` and `PRs` hold one and `prompt` holds none.
fn software_words(files: &[(PathBuf, String)]) -> Vec<String> {
    let mut found = Vec::new();
    for (path, text) in files {
        let chars: Vec<char> = text.chars().collect();
        let at = |i: usize| chars.get(i).copied().unwrap_or(' ');
        let mut split = String::new();
        for (i, &c) in chars.iter().enumerate() {
            let before = if i == 0 { ' ' } else { at(i - 1) };
            // The `s` of `PRs` is the end of the word its capitals make.
            let plural = at(i + 1) == 's' && !at(i + 2).is_lowercase();
            let starts = before.is_uppercase() && at(i + 1).is_lowercase() && !plural;
            if c.is_uppercase() && (before.is_lowercase() || starts) {
                split.push(' ');
            }
            split.push(c);
        }
        for word in split.to_lowercase().split(|c: char| !c.is_alphanumeric()) {
            if SOFTWARE_WORDS.contains(&word) {
                found.push(format!("{}: {word}", path.display()));
            }
        }
    }
    found
}

#[test]
fn work_core_has_no_software_vocabulary() {
    let krate = root().join("crates/brain-work");
    let mut files = Vec::new();
    rust_files(&krate.join("src"), &mut files);
    let rust = files.len();
    sql_files(&krate.join("migrations"), &mut files);
    assert!(rust > 0 && files.len() > rust);
    assert_eq!(software_words(&files), Vec::<String>::new());
    let planted = [
        ("a.sql", "CHECK (kind IN ('serves', 'branch'))"),
        ("b.sql", "-- Closed by a merge.\n"),
        ("c.rs", "enum Evidence { PrClosed, Hand }"),
        ("d.rs", "struct Node { last_commit: String, repo: String }"),
        ("e.rs", "// Deploy"),
        ("f.sql", "CHECK (kind IN ('branches', 'repos'))"),
        ("g.rs", "// commits, prs, PRs, merges and deploys"),
        ("h.rs", "enum PRState { OpenPR, HTTPDeploy }"),
        ("i.rs", "struct PRNumber(i64);"),
        ("fine.rs", "let prompt = \"a report, merged and emergent\";"),
    ]
    .map(|(p, t)| (PathBuf::from(p), t.to_string()));
    assert_eq!(
        software_words(&planted),
        [
            "a.sql: branch",
            "b.sql: merge",
            "c.rs: pr",
            "d.rs: commit",
            "d.rs: repo",
            "e.rs: deploy",
            "f.sql: branches",
            "f.sql: repos",
            "g.rs: commits",
            "g.rs: prs",
            "g.rs: prs",
            "g.rs: merges",
            "g.rs: deploys",
            "h.rs: pr",
            "h.rs: pr",
            "h.rs: deploy",
            "i.rs: pr"
        ]
    );
}

/// `text` with the quotes taken off each single name, so `"id", *` is `id, *`.
fn unquoted_names(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('"') {
        out.push_str(before);
        let end = after
            .find(|c: char| !(c.is_alphanumeric() || c == '_'))
            .unwrap_or(after.len());
        if end > 0 && after[end..].starts_with('"') {
            out.push_str(&after[..end]);
            rest = &after[end + 1..];
        } else {
            out.push('"');
            rest = after;
        }
    }
    out + rest
}

/// The files of `brain-work`, and any other that names its nodes, that could read what an adapter
/// keeps in `extensions`: by the column's name, or by taking every column.
fn reading_extensions(files: &[(PathBuf, String)]) -> Vec<String> {
    files
        .iter()
        .map(|(path, text)| (path.to_string_lossy().replace('\\', "/"), text))
        .filter(|(path, text)| {
            path.contains("crates/brain-work/src/") || text.to_lowercase().contains("work_nodes")
        })
        .filter(|(_, text)| {
            let text = text.to_lowercase();
            let text = text
                .replace("\\n", " ")
                .replace("\\t", " ")
                .replace("\\r", " ");
            let text = unquoted_names(&text.replace("\\\"", "\""));
            let every_column = ["select", "returning"].iter().any(|list| {
                let starts: Vec<usize> = names(&text, list).collect();
                let ends = starts.iter().skip(1).copied().chain([text.len()]);
                starts.iter().zip(ends).any(|(&start, end)| {
                    let rest = &text[start + list.len()..end];
                    // A list ends at `from`, but one returned ends with its statement or string.
                    let end = |c| list == &"returning" && matches!(c, '"' | ';');
                    let rest = rest.split(end).next().unwrap_or_default();
                    rest.replace("*from", "* from")
                        .split(|c: char| c.is_whitespace() || matches!(c, ',' | '"' | ';' | '\\'))
                        .take_while(|w| *w != "from")
                        .any(|w| w == "*" || w.ends_with(".*"))
                })
            });
            every_column || names(&text, "extensions").next().is_some()
        })
        .map(|(path, _)| path)
        .collect()
}

#[test]
fn no_core_code_reads_extensions() {
    let mut files = Vec::new();
    for entry in fs::read_dir(root().join("crates")).unwrap() {
        let src = entry.unwrap().path().join("src");
        if src.is_dir() {
            rust_files(&src, &mut files);
        }
    }
    assert!(files.iter().any(|(_, text)| text.contains("work_nodes")));
    assert_eq!(reading_extensions(&files), Vec::<String>::new());
    let planted = [
        ("crates/brain-work/src/a.rs", "r.get(\"extensions\")"),
        ("crates/brain/src/b.rs", "SELECT extensions FROM work_nodes"),
        ("crates/brain/src/c.rs", "select\n * from work_nodes"),
        (
            "crates/brain/src/d.rs",
            "SELECT e.kind, n.* FROM work_edges e JOIN work_nodes n",
        ),
        (
            "crates/brain/src/e.rs",
            "\"UPDATE work_nodes SET version = 1 RETURNING *\"",
        ),
        (
            "crates/brain/src/f.rs",
            "SELECT n.*,b.state FROM work_nodes n",
        ),
        ("crates/brain/src/g.rs", "SELECT *,1 FROM work_nodes"),
        ("crates/brain/src/h.rs", "SELECT*FROM work_nodes"),
        (
            "crates/brain/src/i.rs",
            "DELETE FROM work_nodes RETURNING id,work_nodes.*",
        ),
        ("crates/brain/src/j.rs", "SELECT \"id\", * FROM work_nodes"),
        (
            "crates/brain/src/k.rs",
            "concat!(\"SELECT *\", \" FROM work_nodes\")",
        ),
        (
            "crates/brain/src/l.rs",
            "r#\"DELETE FROM work_nodes RETURNING \"id\", *\"#",
        ),
        (
            "crates/brain/src/m.rs",
            "\"DELETE FROM work_nodes RETURNING \\\"id\\\", *\"",
        ),
        (
            "crates/brain/src/n.rs",
            "\"DELETE FROM work_nodes; SELECT *;\"",
        ),
        (
            "crates/brain/src/o.rs",
            "\"SELECT *\\\n     FROM work_nodes\"",
        ),
        (
            "crates/brain/src/p.rs",
            "\"SELECT id,\\n* FROM work_nodes\"",
        ),
        (
            "crates/brain/src/q.rs",
            "\"SELECT id,\\t* FROM work_nodes\"",
        ),
        (
            "crates/brain/src/cr.rs",
            "\"SELECT id,\\r* FROM work_nodes\"",
        ),
        ("crates/brain/src/r.rs", "SELECT * FROM WORK_NODES"),
        (
            "crates/brain/src/s.rs",
            "delete from Work_Nodes returning *;",
        ),
        (
            "crates/brain/src/longer_words.rs",
            "// Of work_nodes.\nlet selected = wide * 2; let preselect = wide * 2;",
        ),
        (
            "crates/brain/src/longer_returns.rs",
            "// Of work_nodes.\nlet returnings = wide * 2; let unreturning = wide * 2;",
        ),
        (
            "crates/brain/src/returns.rs",
            "\"UPDATE work_nodes SET version = 1 RETURNING id\"; at * 1000",
        ),
        (
            "crates/brain/src/returns_quoted.rs",
            "r#\"DELETE FROM work_nodes RETURNING \"id\"\"#; at * 1000",
        ),
        (
            "crates/brain-work/src/fine.rs",
            "SELECT count(*) FROM work_nodes",
        ),
        ("crates/brain/src/fine.rs", "let extensions = [\"md\"];"),
    ]
    .map(|(p, t)| (PathBuf::from(p), t.to_string()));
    assert_eq!(
        reading_extensions(&planted),
        [
            "crates/brain-work/src/a.rs",
            "crates/brain/src/b.rs",
            "crates/brain/src/c.rs",
            "crates/brain/src/d.rs",
            "crates/brain/src/e.rs",
            "crates/brain/src/f.rs",
            "crates/brain/src/g.rs",
            "crates/brain/src/h.rs",
            "crates/brain/src/i.rs",
            "crates/brain/src/j.rs",
            "crates/brain/src/k.rs",
            "crates/brain/src/l.rs",
            "crates/brain/src/m.rs",
            "crates/brain/src/n.rs",
            "crates/brain/src/o.rs",
            "crates/brain/src/p.rs",
            "crates/brain/src/q.rs",
            "crates/brain/src/cr.rs",
            "crates/brain/src/r.rs",
            "crates/brain/src/s.rs"
        ]
    );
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

/// No test and no live check runs the tools of whoever runs it, opens a window on their screen or
/// reads their clients' folders: what starts brain for either points each at a name that is not
/// there, sets no window to stand in, and names the one folder brain may run in.
#[test]
fn both_harnesses_isolate_external_binaries() {
    let main = fs::read_to_string(root().join("crates/brain/tests/it/main.rs")).unwrap();
    let confined = main.split("fn confined").nth(1).expect("fn confined");
    let body = confined.split("\n}\n").next().unwrap();
    assert!(body.contains("throwaway::MARK"));
    let script = fs::read_to_string(root().join("scripts/throwaway.py")).unwrap();
    let mark = format!("\nMARK = \"{}\"\n", brain_platform::throwaway::MARK);
    assert!(script.contains(&mark), "{mark}");
    for var in [
        "BRAIN_LAUNCHCTL",
        "BRAIN_OPEN",
        "BRAIN_BROWSER",
        "BRAIN_AGY",
        "BRAIN_CLIPBOARD",
        "BRAIN_APPLICATIONS",
        "BRAIN_TEST_DIALOG",
        "BRAIN_OSASCRIPT",
        "CODEX_HOME",
        "CLAUDE_CONFIG_DIR",
    ] {
        let named = format!("\"{var}\"");
        assert!(body.contains(&named), "confined: {var}");
        assert!(script.contains(&named), "throwaway.py: {var}");
    }
}

/// An installed brain cannot be told to run another program on what a person typed or opens.
#[test]
fn a_stand_in_program_is_read_in_debug_builds_only() {
    for (file, var) in [
        ("editor.rs", "BRAIN_OPEN"),
        ("clipboard.rs", "BRAIN_CLIPBOARD"),
    ] {
        let code = fs::read_to_string(root().join("crates/brain-platform/src").join(file)).unwrap();
        let read = format!("var_os(\"{var}\")");
        assert_eq!(code.matches(&read).count(), 1, "{file}");
        let before = code.split(&read).next().unwrap();
        let body = before.rsplit("\nfn ").next().unwrap();
        assert!(body.contains("cfg!(debug_assertions)"), "{file}");
    }
}

/// No live check but through `throwaway.py` names a home for brain, so none makes one the guard has
/// not checked. A released brain has no guard of its own, and a debug one asks only when told. It
/// reads text, so a name built at run time is not seen. Tests of the scripts are not read.
#[test]
fn no_script_but_throwaway_py_sets_brain_home() {
    let sets = |text: &str| {
        let text = text.replace('\'', "\"");
        ["BRAIN_HOME=", "BRAIN_HOME\":", "BRAIN_HOME\"] ="]
            .iter()
            .any(|set| text.contains(set))
    };
    let found: Vec<_> = fs::read_dir(root().join("scripts"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            let name = path.to_string_lossy();
            (name.ends_with(".py") || name.ends_with(".sh")) && !name.contains(".test.")
        })
        .filter(|path| sets(&fs::read_to_string(path).unwrap()))
        .map(|path| path.file_name().unwrap().to_string_lossy().to_string())
        .collect();
    assert_eq!(found, ["throwaway.py"]);
    for text in ["BRAIN_HOME=\"$work\" brain", "env['BRAIN_HOME'] = home"] {
        assert!(sets(text), "{text}");
    }
    assert!(!sets("os.environ.get(\"BRAIN_HOME\")"));
}

/// The pages under `root` beyond the crates' sources: every Markdown file under `docs` at any
/// depth (specs and plans are read on review), each shared file under `processes`, each crate's
/// `CLAUDE.md` and `CONTEXT.md`, and every file under a crate's test fixtures.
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
    walk(&root.join("processes"), true, &mut out);
    for krate in fs::read_dir(root.join("crates")).into_iter().flatten() {
        let krate = krate.unwrap().path();
        for page in ["CLAUDE.md", "CONTEXT.md"] {
            if let Ok(text) = fs::read_to_string(krate.join(page)) {
                out.push((krate.join(page), text));
            }
        }
        walk(&krate.join("tests/fixtures"), false, &mut out);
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
    put("crates/x/CONTEXT.md", "# x \u{2014} y");
    put("crates/x/CLAUDE.md", "a \u{2014} b");
    put("processes/p.md", "a \u{2013} b");
    let mut found: Vec<String> = deep_pages(dir.path())
        .into_iter()
        .filter(|(_, t)| t.contains(['\u{2013}', '\u{2014}']))
        .map(|(p, _)| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    found.sort();
    assert_eq!(
        found,
        ["CLAUDE.md", "CONTEXT.md", "a.md", "c.jsonl", "p.md"]
    );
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
    files.extend(agy_plugin_files());
    files.extend(meet_sources());
    let mut pages: Vec<PathBuf> = [
        "plugins/meet/Info.plist",
        "README.md",
        "SECURITY.md",
        "ARCHITECTURE.md",
        "CLAUDE.md",
        "CODING_STANDARDS.md",
        "VISION.md",
        "mcpb/manifest.json",
        "registry/server.json",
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
    // A view's pages, scripts and styles, whatever their ending, walked as `source.rs` walks
    // them.
    fn walk(dir: &Path, out: &mut Vec<(PathBuf, String)>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, out);
            } else {
                let text = fs::read_to_string(&path).unwrap();
                out.push((path, text));
            }
        }
    }
    let views = root().join("crates/brain/web");
    let before = files.len();
    walk(&views, &mut files);
    assert!(files.len() > before, "no view files in {}", views.display());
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
    assert_eq!(allowing(&agy_plugin_files()), Vec::<String>::new());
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

/// While this file is there no tag builds: each of its lines names one piece a release still lacks.
const RELEASE_HOLD: &str = "scripts/release-hold";
const HOLD_STEP: &str = "\
if [ -e scripts/release-hold ]; then
  echo \"no release while these are missing (scripts/release-hold):\" >&2
  cat scripts/release-hold >&2
  exit 1
fi
";

/// The build asks for the hold right after checkout, in a step that says nothing but its name and its
/// script, so nothing can skip it, pass over it or run it elsewhere, and every other job of a release
/// waits for the build, on no condition that runs it when the build failed.
fn a_held_release_builds_nothing(workflow: &str) -> Result<(), String> {
    let docs = YamlLoader::load_from_str(workflow).map_err(|e| e.to_string())?;
    let build = &docs[0]["jobs"]["build"];
    if !build["continue-on-error"].is_badvalue() || !build["if"].is_badvalue() {
        return Err("the build may be skipped or pass over its failure".into());
    }
    let steps = build["steps"].as_vec().ok_or("build: no steps")?;
    let checkout = steps.first().and_then(action);
    if checkout.is_none_or(|(uses, _)| uses != "actions/checkout") {
        return Err("the build does not start with a checkout".into());
    }
    let hold = steps.get(1).ok_or("nothing follows the checkout")?;
    if hold["run"].as_str() != Some(HOLD_STEP) {
        return Err("the hold is not asked for right after checkout".into());
    }
    if !hold["if"].is_badvalue() {
        return Err("the hold has a condition".into());
    }
    if !hold["continue-on-error"].is_badvalue() {
        return Err("the hold may be passed over".into());
    }
    let plain = hold.as_hash().is_some_and(|keys| {
        keys.keys()
            .all(|key| matches!(key.as_str(), Some("name" | "run")))
    });
    if !plain {
        return Err("the hold runs with a setting of its own".into());
    }
    let jobs = docs[0]["jobs"].as_hash().ok_or("no jobs")?;
    // What waits for the build, a job further from it each round.
    let mut waits = vec!["build"];
    while let Some(next) = jobs.iter().find_map(|(name, job)| {
        let name = name.as_str().filter(|name| !waits.contains(name))?;
        let needs = &job["needs"];
        let mut needed = needs.as_vec().into_iter().flatten().chain([needs]);
        needed
            .any(|on| on.as_str().is_some_and(|on| waits.contains(&on)))
            .then_some(name)
    }) {
        waits.push(next);
    }
    // GitHub runs a job whose condition calls one of these whatever became of the jobs it needs.
    for (name, job) in jobs {
        let condition = job["if"].as_str().unwrap_or_default().to_lowercase();
        let condition: String = condition.split_whitespace().collect();
        let asks = ["always(", "failure(", "cancelled(", "success("];
        if asks.iter().any(|status| condition.contains(status)) {
            let name = name.as_str().unwrap_or_default();
            return Err(format!("{name} may run when the build failed"));
        }
    }
    match jobs
        .keys()
        .filter_map(Yaml::as_str)
        .find(|name| !waits.contains(name))
    {
        Some(name) => Err(format!("{name} does not wait for the build")),
        None => Ok(()),
    }
}

#[test]
fn a_held_release_stops_right_after_checkout() {
    let workflow = fs::read_to_string(root().join(".github/workflows/release.yml")).unwrap();
    assert_eq!(a_held_release_builds_nothing(&workflow), Ok(()));
    let name = "      - name: No release while a piece is missing\n";
    let toolchain = "      - name: Toolchain\n";
    let build = "  build:\n";
    const DRAFT_NEEDS: &str = "    needs: [attest, upgrade]\n";
    let missed: Vec<&str> = [
        ("a condition", name, format!("{name}        if: false\n")),
        (
            "a failure passed over",
            name,
            format!("{name}        continue-on-error: true\n"),
        ),
        (
            "another folder",
            name,
            format!("{name}        working-directory: /tmp\n"),
        ),
        (
            "a step before it",
            name,
            format!("      - run: cargo build\n{name}"),
        ),
        ("another script", "          exit 1\n", String::new()),
        ("no step", RELEASE_HOLD, "scripts/another".to_string()),
        (
            "a build let fail",
            build,
            format!("{build}    continue-on-error: true\n"),
        ),
        ("no checkout", "actions/checkout@", "actions/other@".into()),
        (
            "a job that waits for nothing",
            build,
            format!("  other:\n    runs-on: ubuntu-24.04\n{build}"),
        ),
        (
            "jobs that wait for one that waits for nothing",
            "    needs: build\n    runs-on: macos-15\n",
            "    runs-on: macos-15\n".to_string(),
        ),
        (
            "a job that runs always",
            DRAFT_NEEDS,
            format!("{DRAFT_NEEDS}    if: always()\n"),
        ),
        (
            "a job that runs on a failure",
            DRAFT_NEEDS,
            format!("{DRAFT_NEEDS}    if: ${{{{ github.ref_type == 'tag' && Failure () }}}}\n"),
        ),
        (
            "a job that runs unless cancelled",
            DRAFT_NEEDS,
            format!("{DRAFT_NEEDS}    if: ${{{{ !cancelled() }}}}\n"),
        ),
        (
            "a job that runs unless all went well",
            DRAFT_NEEDS,
            format!("{DRAFT_NEEDS}    if: ${{{{ !success() }}}}\n"),
        ),
    ]
    .into_iter()
    .filter(|(_, from, to)| a_held_release_builds_nothing(&planted(&workflow, from, to)).is_ok())
    .map(|(name, ..)| name)
    .collect();
    assert_eq!(missed, Vec::<&str>::new());
    // A condition that asks for no status still waits for the jobs it needs to pass.
    let plain = format!("{DRAFT_NEEDS}    if: github.ref_type == 'tag'\n");
    let plain = planted(&workflow, DRAFT_NEEDS, &plain);
    assert_eq!(a_held_release_builds_nothing(&plain), Ok(()));
    // The same step, after the next one.
    let (before, rest) = workflow.split_once(name).unwrap();
    let (step, after) = rest.split_once(toolchain).unwrap();
    let (run, others) = after.split_once("      # The copy").unwrap();
    let late = format!("{before}{toolchain}{run}{name}{step}      # The copy{others}");
    assert_eq!(
        a_held_release_builds_nothing(&late),
        Err("the hold is not asked for right after checkout".into())
    );
}

/// What the step does: it fails and says every line while the file is there, and passes without it.
#[cfg(unix)]
#[test]
fn the_hold_says_what_a_release_lacks() {
    let dir = tempfile::tempdir().unwrap();
    let asked = || {
        std::process::Command::new("bash")
            .args(["-e", "-c", HOLD_STEP])
            .current_dir(dir.path())
            .output()
            .unwrap()
    };
    assert!(asked().status.success());
    fs::create_dir(dir.path().join("scripts")).unwrap();
    fs::write(dir.path().join(RELEASE_HOLD), "one piece\nanother piece\n").unwrap();
    let held = asked();
    assert_eq!(held.status.code(), Some(1));
    let said = String::from_utf8(held.stderr).unwrap();
    assert!(said.ends_with("one piece\nanother piece\n"), "{said}");
}

/// A line is one piece, so an empty or a repeated one is a slip. With no piece left the file goes.
#[test]
fn the_hold_names_one_piece_a_line() {
    let path = root().join(RELEASE_HOLD);
    if !path.exists() {
        return;
    }
    let held = fs::read_to_string(path).unwrap();
    let pieces: std::collections::BTreeSet<&str> = held.lines().map(str::trim).collect();
    assert!(!pieces.is_empty() && !pieces.contains(""), "{held}");
    assert_eq!(pieces.len(), held.lines().count(), "{held}");
}

// ll-core reads the 33 MB bge-small model from LL_MODELS_DIR at run time and curls it when it is
// missing, so a test job that does not restore that folder fetches it again on every run.
fn caches_the_models_folder(workflow: &str, job: &str) -> Result<(), String> {
    let docs = YamlLoader::load_from_str(workflow).map_err(|e| e.to_string())?;
    let cache = models_action(job);
    let job = &docs[0]["jobs"][job];
    let dir = job["env"]["LL_MODELS_DIR"]
        .as_str()
        .ok_or("the job does not set LL_MODELS_DIR")?;
    let cached = job["steps"]
        .as_vec()
        .into_iter()
        .flatten()
        .filter(|s| action(s).is_some_and(|(uses, _)| uses == cache))
        .filter_map(|s| s["with"]["path"].as_str())
        .any(|path| dir.contains(path));
    if cached {
        Ok(())
    } else {
        Err(format!("no cache step restores {dir}"))
    }
}

#[test]
fn the_test_jobs_restore_the_models_folder() {
    let workflow = fs::read_to_string(root().join(".github/workflows/ci.yml")).unwrap();
    for job in ["test", "linux-shard"] {
        assert_eq!(caches_the_models_folder(&workflow, job), Ok(()), "{job}");
    }
}

#[test]
fn a_test_job_that_refetches_the_model_is_found() {
    let workflow = fs::read_to_string(root().join(".github/workflows/ci.yml")).unwrap();
    let dir = "LL_MODELS_DIR: ${{ github.workspace }}/.model-cache/models";
    assert!(workflow.contains(dir), "nothing to plant on");
    let unset = workflow.replace(dir, "LL_UNRELATED: 1");
    for job in ["test", "linux-shard"] {
        assert!(caches_the_models_folder(&unset, job).is_err(), "{job}");
    }
    let elsewhere = workflow.replace(dir, "LL_MODELS_DIR: ${{ github.workspace }}/.elsewhere");
    for job in ["test", "linux-shard"] {
        assert!(caches_the_models_folder(&elsewhere, job).is_err(), "{job}");
    }
}

/// The test job saves the models; a shard only restores them.
fn models_action(job: &str) -> &'static str {
    if job == "test" {
        "actions/cache"
    } else {
        "actions/cache/restore"
    }
}

const FETCH_MODELS: &str = r#"scripts/fetch-models.sh "$LL_MODELS_DIR""#;

/// A job that runs the tests stages bge-small after the cache is restored and before the first test runs, in a
/// step that cannot be passed over. A restored cache is no proof it is there: one saved without it
/// hits on every run, and then each test home downloads its own, where one reset fails the test.
fn stages_the_model_before_the_tests(workflow: &str, job: &str) -> Result<(), String> {
    let docs = YamlLoader::load_from_str(workflow).map_err(|e| e.to_string())?;
    let steps = docs[0]["jobs"][job]["steps"].as_vec().ok_or("no steps")?;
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
        .position(|s| {
            action(s).is_some_and(|(uses, _)| uses == models_action(job))
                && s["with"]["path"].as_str() == Some(".model-cache")
        })
        .ok_or("the test job restores no model cache")?;
    let tested = steps
        .iter()
        .position(|s| {
            // A command with --no-run builds the tests and runs none. It says so for itself alone, not
            // for another on its line, nor from a comment. A # opens one at the start of a line or
            // after white space.
            s["run"].as_str().is_some_and(|r| {
                r.lines()
                    .map(|l| {
                        l.match_indices('#')
                            .find(|&(i, _)| i == 0 || l[..i].ends_with(char::is_whitespace))
                            .map_or(l, |(i, _)| &l[..i])
                    })
                    .flat_map(|l| l.split(['&', '|', ';']))
                    .any(|c| {
                        (c.contains("nextest run") || c.contains("cargo test"))
                            && !c.contains("--no-run")
                    })
            })
        })
        .ok_or("the test job runs no tests")?;
    if restored < staged && staged < tested {
        Ok(())
    } else {
        Err("the model is not staged between the cache and the tests".into())
    }
}

#[test]
fn the_test_jobs_stage_the_model_before_the_tests() {
    let workflow = fs::read_to_string(root().join(".github/workflows/ci.yml")).unwrap();
    for job in ["test", "linux-shard"] {
        assert_eq!(
            stages_the_model_before_the_tests(&workflow, job),
            Ok(()),
            "{job}"
        );
    }
    let step = format!("        run: {FETCH_MODELS}\n");
    assert!(workflow.contains(&step), "nothing to plant on");
    let skipped = format!("        if: false\n{step}");
    let allowed_to_fail = format!("        continue-on-error: true\n{step}");
    for planted in [
        "        run: true\n",
        skipped.as_str(),
        allowed_to_fail.as_str(),
    ] {
        let planted = workflow.replace(&step, planted);
        for job in ["test", "linux-shard"] {
            assert!(
                stages_the_model_before_the_tests(&planted, job).is_err(),
                "{job}"
            );
        }
    }
    let stage = format!("      - run: {FETCH_MODELS}\n");
    let checkout = "      - uses: actions/checkout@";
    for (job, next) in [("test", "linux-build"), ("linux-shard", "upgrade")] {
        let unstaged = planted_in(&workflow, job, &step, "        run: true\n");
        let early = planted_in(&unstaged, job, checkout, &format!("{stage}{checkout}"));
        let last = format!("\n{stage}  {next}:\n");
        let late = planted(&unstaged, &format!("\n  {next}:\n"), &last);
        for planted in [early, late] {
            assert_eq!(
                stages_the_model_before_the_tests(&planted, job),
                Err("the model is not staged between the cache and the tests".into()),
                "{job}"
            );
        }
    }
    for (job, uses) in [
        ("test", "actions/cache"),
        ("linux-shard", "actions/cache/restore"),
    ] {
        let not_a_cache = workflow.replace(&format!("uses: {uses}@"), "uses: actions/other@");
        assert_ne!(not_a_cache, workflow, "nothing to plant on");
        assert!(
            stages_the_model_before_the_tests(&not_a_cache, job).is_err(),
            "{job}"
        );
    }
    let tested_first = workflow.replace(
        checkout,
        &format!("      - run: cargo test --locked\n{checkout}"),
    );
    assert_ne!(tested_first, workflow, "nothing to plant on");
    for job in ["test", "linux-shard"] {
        assert!(
            stages_the_model_before_the_tests(&tested_first, job).is_err(),
            "{job}"
        );
    }
    let toolchain = "      - name: Toolchain\n";
    let built_first = workflow.replacen(
        toolchain,
        &format!("      - run: cargo nextest run --locked --no-run\n{toolchain}"),
        1,
    );
    assert_eq!(
        stages_the_model_before_the_tests(&built_first, "test"),
        Ok(())
    );
    for run in ["# cargo test", "true # then cargo test"] {
        let step = format!("      - run: |\n          {run}\n{toolchain}");
        let commented = workflow.replacen(toolchain, &step, 1);
        assert_eq!(
            stages_the_model_before_the_tests(&commented, "test"),
            Ok(()),
            "{run} was read as a command"
        );
    }
    for run in [
        "cargo nextest run --no-run && cargo test --workspace",
        "cargo test --workspace; cargo nextest run --no-run",
        "cargo test --workspace # not --no-run",
    ] {
        let step = format!("      - run: |\n          {run}\n{toolchain}");
        let tested_first = workflow.replacen(toolchain, &step, 1);
        assert!(
            stages_the_model_before_the_tests(&tested_first, "test").is_err(),
            "{run} passed"
        );
    }
}

/// A saved cache is never saved again under its key, so the key is made from the files that pin
/// what it holds.
const PINNED_FILES: &str =
    "-${{ hashFiles('scripts/fetch-models.sh', 'crates/brain-index/build.rs') }}";

/// The test job builds into `.model-cache` and alone saves it. Every other job that builds brain,
/// or runs its tests or a release of it, first restores that copy. The two macOS jobs are the test job's own
/// steps, which `scripts/ci-queue.test.sh` holds. Only a run on main saves a cache a tag or
/// another branch can read, and release.yml never runs there; a job that saved under that key would
/// leave bge-small out.
fn takes_the_saved_models(ci: &str, release: &str) -> Result<(), String> {
    let ci = YamlLoader::load_from_str(ci).map_err(|e| e.to_string())?;
    let release = YamlLoader::load_from_str(release).map_err(|e| e.to_string())?;
    let steps = |job: &Yaml| job["steps"].as_vec().cloned().unwrap_or_default();
    let unskippable = |s: &Yaml| s["if"].is_badvalue() && s["continue-on-error"].is_badvalue();
    let cache = "${{ github.workspace }}/.model-cache";
    let test = &ci[0]["jobs"]["test"];
    if test["env"]["LL_MODEL_CACHE_DIR"].as_str() != Some(cache) {
        return Err("the test job does not build into the saved folder".into());
    }
    // Its path, key and fallback and nothing else: `lookup-only`, say, would save nothing.
    let saved = steps(test)
        .into_iter()
        .find(|s| {
            action(s).is_some_and(|(uses, _)| uses == "actions/cache")
                && s["with"]["path"].as_str() == Some(".model-cache")
                && s["with"].as_hash().is_some_and(|with| with.len() == 3)
                && unskippable(s)
        })
        .ok_or("the test job saves no model cache")?;
    let older = saved["with"]["restore-keys"].as_str();
    let pinned = saved["with"]["key"]
        .as_str()
        .and_then(|key| key.strip_suffix(PINNED_FILES));
    if !pinned.is_some_and(|prefix| older == Some(prefix)) {
        return Err("the key is not the fallback and then the files that pin the models".into());
    }
    for (file, docs) in [("ci", &ci), ("release", &release)] {
        for (name, job) in docs[0]["jobs"].as_hash().ok_or("no jobs")? {
            let name = name.as_str().unwrap_or_default();
            if file == "ci" && (name == "test" || MAC_TESTS.contains(&name)) {
                continue;
            }
            let steps = steps(job);
            if steps.iter().any(|s| {
                action(s).is_some_and(|(uses, _)| {
                    uses == "actions/cache" || uses == "actions/cache/save"
                }) && s["with"]["path"]
                    .as_str()
                    .is_some_and(|path| path.contains(".model-cache"))
            }) {
                return Err(format!("{file} {name} saves the models"));
            }
            let runs = |s: &Yaml, wanted: &[&str]| times(s, wanted) > 0;
            // wasm builds brain-usage alone, which compiles no model in, so its cargo commands are let
            // through. A call of cargo-nextest by its own name is let through in no job.
            let builds = steps.iter().position(|s| {
                ((file, name) != ("ci", "wasm")
                    && ["build", "test", "nextest", "run", "clippy", "check"]
                        .iter()
                        .any(|verb| runs(s, &["cargo", verb])))
                    || nextest_builds(s)
            });
            let starts = steps
                .iter()
                .position(|s| runs(s, &["scripts/upgrade-check.sh"]) || runs_prebuilt(s));
            let Some(first) = builds.into_iter().chain(starts).min() else {
                continue;
            };
            let restored = steps[..first]
                .iter()
                .position(|s| {
                    action(s).is_some_and(|(uses, _)| uses == "actions/cache/restore")
                        && s["with"] == saved["with"]
                        && unskippable(s)
                })
                .ok_or(format!("{file} {name} restores no saved models"))?;
            if builds.is_some() && job["env"]["LL_MODEL_CACHE_DIR"].as_str() != Some(cache) {
                return Err(format!(
                    "{file} {name} does not build from the restored copy"
                ));
            }
            let models = format!("{cache}/models");
            if let Some(start) = starts
                && !(job["env"]["LL_MODELS_DIR"].as_str() == Some(models.as_str())
                    && steps[restored..start].iter().any(|s| {
                        s["run"].as_str().map(str::trim) == Some(FETCH_MODELS) && unskippable(s)
                    }))
            {
                return Err(format!("{file} {name} does not stage the model"));
            }
        }
    }
    Ok(())
}

#[test]
fn a_job_that_builds_or_runs_brain_takes_the_saved_models() {
    let read =
        |name: &str| fs::read_to_string(root().join(".github/workflows").join(name)).unwrap();
    let (ci, release) = (read("ci.yml"), read("release.yml"));
    assert_eq!(takes_the_saved_models(&ci, &release), Ok(()));
    let commented = format!(
        "{ci}\n  another:\n    steps:\n      - run: |\n          # cargo build, then scripts/upgrade-check.sh\n          true\n"
    );
    assert_eq!(takes_the_saved_models(&commented, &release), Ok(()));
    let restore = "uses: actions/cache/restore@";
    let saves = "uses: actions/cache@";
    let key = &format!("key: ll-core-models-0.2.3-bge-small{PINNED_FILES}\n          restore-keys");
    let fixed = |workflow: &str| workflow.replace(PINNED_FILES, "-2");
    assert!(takes_the_saved_models(&fixed(&ci), &fixed(&release)).is_err());
    let dir = "LL_MODEL_CACHE_DIR: ${{ github.workspace }}/.model-cache\n    steps:";
    // Each `nth` is one job's copy of the line, so every job is planted on by itself.
    // The runtime's cache holds no model, so nothing is planted on the step that restores it.
    let planted_nth = |workflow: &str, from: &str, to: &str, nth: usize| {
        let (at, _) = workflow
            .match_indices(from)
            .filter(|&(at, _)| {
                let under = workflow[at..].lines().nth(2);
                under.is_none_or(|line| line.trim() != "path: .ort-built")
            })
            .nth(nth)
            .unwrap_or_else(|| panic!("nothing to plant on: {from} {nth}"));
        format!("{}{to}{}", &workflow[..at], &workflow[at + from.len()..])
    };
    // build, upgrade and verify in release.yml. In ci.yml linux-build, linux-shard and upgrade, and the
    // test job, which saves and whose key has a comment under it.
    for (from, to, in_ci, in_release) in [
        (restore, saves, 3, 3),
        (key, "key: another\n          restore-keys", 3, 3),
        (dir, "LL_UNRELATED: 1\n    steps:", 1, 2),
        ("LL_MODEL_CACHE_DIR:", "LL_UNRELATED:", 2, 0),
    ] {
        for nth in 0..in_ci {
            let planted = planted_nth(&ci, from, to, nth);
            assert!(
                takes_the_saved_models(&planted, &release).is_err(),
                "{to} {nth}"
            );
        }
        for nth in 0..in_release {
            let planted = planted_nth(&release, from, to, nth);
            assert!(takes_the_saved_models(&ci, &planted).is_err(), "{to} {nth}");
        }
    }
    let older = "\n          restore-keys: ll-core-models-0.2.3-bge-small\n";
    let path = "path: .model-cache\n";
    let skipped = format!("if: false\n        {restore}");
    let looks_up = format!("{older}          lookup-only: true\n");
    for (from, to, in_ci) in [
        (older, "\n", 4),
        (path, "path: .elsewhere\n", 4),
        (restore, skipped.as_str(), 3),
        (older, looks_up.as_str(), 4),
    ] {
        for nth in 0..in_ci {
            let planted = planted_nth(&ci, from, to, nth);
            assert!(
                takes_the_saved_models(&planted, &release).is_err(),
                "{to} {nth}"
            );
        }
        for nth in 0..3 {
            let planted = planted_nth(&release, from, to, nth);
            assert!(takes_the_saved_models(&ci, &planted).is_err(), "{to} {nth}");
        }
    }
    let unrelated = |w: &str| w.replace(older, "\n          restore-keys: another\n");
    assert!(takes_the_saved_models(&unrelated(&ci), &unrelated(&release)).is_err());
    for command in [
        "cargo build --locked --package brain",
        "cargo build --workspace --locked",
        "cargo nextest run -p brain-index --locked",
        "scripts/upgrade-check.sh a b",
    ] {
        let added = format!("{ci}\n  another:\n    steps:\n      - run: {command}\n");
        assert!(
            takes_the_saved_models(&added, &release).is_err(),
            "{command}"
        );
    }
    let models_skipped = planted(
        &release,
        &format!("run: {FETCH_MODELS}\n"),
        &format!("if: false\n        run: {FETCH_MODELS}\n"),
    );
    assert!(takes_the_saved_models(&ci, &models_skipped).is_err());
    let homeless = planted(&release, "LL_MODELS_DIR:", "LL_UNRELATED:");
    assert!(takes_the_saved_models(&ci, &homeless).is_err());
    let unstaged = planted(&release, &format!("run: {FETCH_MODELS}\n"), "run: true\n");
    assert!(takes_the_saved_models(&ci, &unstaged).is_err());
}

#[test]
fn a_way_to_lose_the_saved_models_is_found() {
    let read =
        |name: &str| fs::read_to_string(root().join(".github/workflows").join(name)).unwrap();
    let (ci, release) = (read("ci.yml"), read("release.yml"));
    let older = "          restore-keys: ll-core-models-0.2.3-bge-small\n";
    let restore = format!(
        "      - uses: actions/cache/restore@v4\n        with:\n          path: .model-cache\n          key: ll-core-models-0.2.3-bge-small{PINNED_FILES}\n{older}"
    );
    let stage = format!("      - run: {FETCH_MODELS}\n");
    let upgrade = "      - run: scripts/upgrade-check.sh a b\n";
    let build = "      - run: cargo build\n";
    let prebuilt = "      - run: cargo-nextest nextest run --archive-file a.tar.zst\n";
    let saver = |uses: &str| {
        format!(
            "      - uses: {uses}@v4\n        with:\n          path: .model-cache\n          key: short\n"
        )
    };
    // A job added to ci.yml with every setting one may need, so only its steps are under test.
    let job = |steps: &[&str]| {
        let env = "    env:\n      LL_MODEL_CACHE_DIR: ${{ github.workspace }}/.model-cache\n      LL_MODELS_DIR: ${{ github.workspace }}/.model-cache/models\n";
        format!("{ci}\n  another:\n{env}    steps:\n{}", steps.concat())
    };
    let in_order = job(&[&restore, &stage, upgrade, build]);
    assert_eq!(takes_the_saved_models(&in_order, &release), Ok(()));

    let save = "uses: actions/cache@";
    let test_cache = |line: &str| planted(&ci, save, &format!("{line}\n        {save}"));
    let empty = |w: &str| w.replace(older, "          restore-keys: \"\"\n");
    let looks_up = |w: &str| w.replace(older, &format!("{older}          lookup-only: true\n"));
    let elsewhere = |w: &str| w.replace("path: .model-cache\n", "path: .elsewhere\n");
    let same = |ci: String| (ci, release.clone());
    let missed: Vec<&str> = [
        (
            "the test job builds elsewhere",
            same(planted(&ci, "LL_MODEL_CACHE_DIR:", "LL_UNRELATED:")),
        ),
        ("its cache is skipped", same(test_cache("if: false"))),
        (
            "its cache may fail",
            same(test_cache("continue-on-error: true")),
        ),
        (
            "every cache only looks up",
            (looks_up(&ci), looks_up(&release)),
        ),
        (
            "every cache holds another folder",
            (elsewhere(&ci), elsewhere(&release)),
        ),
        ("an empty fallback", (empty(&ci), empty(&release))),
        ("another job saves", same(job(&[&saver("actions/cache")]))),
        (
            "another job saves by hand",
            same(job(&[&saver("actions/cache/save")])),
        ),
        (
            "upgrades before it restores",
            same(job(&[upgrade, &restore, &stage, build])),
        ),
        (
            "upgrades before it stages",
            same(job(&[&restore, upgrade, &stage, build])),
        ),
        (
            "a new shard job stages nothing",
            same(job(&[&restore, prebuilt])),
        ),
        (
            "a new shard job names no models folder",
            same(planted_in(
                &job(&[&restore, &stage, prebuilt]),
                "another",
                "LL_MODELS_DIR:",
                "LL_UNRELATED:",
            )),
        ),
    ]
    .into_iter()
    .filter(|(_, (ci, release))| takes_the_saved_models(ci, release).is_ok())
    .map(|(name, _)| name)
    .collect();
    assert_eq!(missed, Vec::<&str>::new());

    // However the flags of a run of an archive are written, the job has to stage the model.
    let missed: Vec<&str> = [
        "cargo-nextest nextest run --no-fail-fast --archive-file a.tar.zst",
        "cargo-nextest nextest run --archive-file=a.tar.zst",
        "cargo-nextest nextest --color never run --archive-file a.tar.zst",
        "cargo-nextest nextest run \\\n            --archive-file a.tar.zst",
        "cargo nextest run --archive-file a.tar.zst",
    ]
    .into_iter()
    .filter(|run| {
        let step = format!("      - run: |\n          {run}\n");
        let staged = takes_the_saved_models(&job(&[&restore, &stage, &step]), &release);
        assert_eq!(staged, Ok(()), "{run}");
        takes_the_saved_models(&job(&[&restore, &step]), &release)
            != Err("ci another does not stage the model".into())
    })
    .collect();
    assert_eq!(missed, Vec::<&str>::new());

    // wasm may build with cargo and no model, and may not call cargo-nextest by its own name.
    let in_wasm = |run: &str| {
        let toolchain = "      - name: Toolchain\n";
        let step = format!("      - run: {run}\n{toolchain}");
        takes_the_saved_models(&planted_in(&ci, "wasm", toolchain, &step), &release)
    };
    assert_eq!(in_wasm("cargo build -p brain-usage"), Ok(()));
    assert_eq!(
        in_wasm("cargo-nextest nextest run -p brain-usage"),
        Err("ci wasm restores no saved models".into())
    );
}

const SHIPPED_CHECK: &str = "cargo test --locked -p brain-repo-rules --test source -- --ignored --exact every_shipped_step_is_released";

/// The build of every target runs the ignored check that each migration step it ships is pinned,
/// in a step that cannot be passed over, and the check is there under that name to run.
fn checks_every_shipped_step(workflow: &str, source_rs: &str) -> Result<(), String> {
    let docs = YamlLoader::load_from_str(workflow).map_err(|e| e.to_string())?;
    let steps = docs[0]["jobs"]["build"]["steps"]
        .as_vec()
        .ok_or("build: no steps")?;
    if !steps.iter().any(|s| {
        s["run"].as_str().map(str::trim) == Some(SHIPPED_CHECK)
            && s["if"].is_badvalue()
            && s["continue-on-error"].is_badvalue()
    }) {
        return Err("the build does not check every shipped migration step".into());
    }
    if !source_rs.contains("#[ignore = \"run by the release workflow on its tag\"]\nfn every_shipped_step_is_released() {") {
        return Err("source.rs has no ignored every_shipped_step_is_released to run".into());
    }
    Ok(())
}

fn source_rs() -> String {
    fs::read_to_string(root().join("crates/brain-repo-rules/tests/source.rs")).unwrap()
}

#[test]
fn the_release_checks_every_shipped_step() {
    let workflow = fs::read_to_string(root().join(".github/workflows/release.yml")).unwrap();
    assert_eq!(checks_every_shipped_step(&workflow, &source_rs()), Ok(()));
}

#[test]
fn a_release_that_skips_the_shipped_step_check_is_found() {
    let workflow = fs::read_to_string(root().join(".github/workflows/release.yml")).unwrap();
    let run = format!("run: {SHIPPED_CHECK}");
    let skipped = format!("if: false\n        {run}");
    let passed_over = format!("continue-on-error: true\n        {run}");
    let ignored = format!("{run} || true");
    assert!(workflow.contains(&run), "nothing to plant on");
    for to in ["run: 'true'", &skipped, &passed_over, &ignored] {
        let planted = workflow.replace(&run, to);
        assert!(
            checks_every_shipped_step(&planted, &source_rs()).is_err(),
            "{to} passed"
        );
    }
    let renamed = source_rs().replace(
        "fn every_shipped_step_is_released()",
        "fn every_released_step_is_shipped()",
    );
    assert!(checks_every_shipped_step(&workflow, &renamed).is_err());
}

/// A release is verified only when every archive holds the folder the installers look for, every
/// crate built in and every asset a person gets has passed the notice check, and the Windows archive
/// the check of what it loads, in a step that cannot be passed over.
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
    if !(job["if"].is_badvalue() && job["continue-on-error"].is_badvalue()) {
        return Err("the verify job can be passed over".into());
    }
    for check in [
        "for archive in *.tar.gz; do\n  ../target/release/brain release-verify \"$archive\"\n  tar -tzf \"$archive\" | grep -Fx \"brain-$version/NOTICE\" >/dev/null\ndone\n",
        "python3 -I ../scripts/check-notices.py crates\n",
        "python3 -I ../scripts/check-notices.py files ./*.tar.gz ./*.mcpb \\\n  \"pkg/brain-component.pkg/Payload/Library/Application Support/nz.omit.brain/bin/brain-current\"\n",
        "tar -xzf \"brain-$version-x86_64-pc-windows-msvc.tar.gz\" -C windows\npython3 -I ../scripts/windows-runtime.py \"windows/brain-$version\"\n",
    ] {
        // At the start of a line, so one behind a `#` or another command is not taken for it.
        if !runs
            .iter()
            .any(|run| format!("\n{run}").contains(&format!("\n{check}")))
        {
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
            "brain-$version/NOTICE\" >/dev/null\n",
            "brain-$version/NOTICE\" >/dev/null || true\n",
        ),
        ("brain-$version/NOTICE\"", "NOTICE\""),
        (
            "for archive in *.tar.gz; do",
            "for archive in *-darwin.tar.gz; do",
        ),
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
        ("  verify:\n", "  verify:\n    continue-on-error: true\n"),
        (
            "python3 -I ../scripts/check-notices.py crates\n",
            "# python3 -I ../scripts/check-notices.py crates\n",
        ),
        (
            "python3 -I ../scripts/check-notices.py files",
            "true || python3 -I ../scripts/check-notices.py files",
        ),
        (
            "tar -xzf \"brain-$version-x86_64-pc-windows-msvc.tar.gz\"",
            "# tar -xzf \"brain-$version-x86_64-pc-windows-msvc.tar.gz\"",
        ),
    ] {
        assert!(workflow.contains(from), "nothing to plant on: {from}");
        let planted = workflow.replace(from, to);
        assert!(ships_what_it_may(&planted).is_err(), "{to} passed");
    }
}

/// ci.yml packs a brain with the features that ship. Its tests build others over the same path, so
/// the last thing cargo is asked before one is packed is the build release.yml makes, in the same
/// step or in the one before it.
fn packs_what_ships(workflow: &str) -> Result<(), String> {
    const BUILD: &str = "cargo build --locked -p brain";
    let docs = YamlLoader::load_from_str(workflow).map_err(|e| e.to_string())?;
    let jobs = docs[0]["jobs"].as_hash().ok_or("no jobs")?;
    let mut packed = 0;
    for (name, job) in jobs {
        let mut before = "";
        for step in job["steps"].as_vec().into_iter().flatten() {
            let run = step["run"].as_str().unwrap_or("");
            let mut built = before == BUILD;
            for line in run.lines().map(str::trim).filter(|l| !l.starts_with('#')) {
                if line.contains("scripts/pack-release.sh ") {
                    packed += 1;
                    if !built {
                        return Err(format!("{name:?} packs what something else built"));
                    }
                }
                if line.contains("cargo ") {
                    built = line == BUILD;
                }
            }
            before = run.trim();
        }
    }
    if packed == 0 {
        return Err("no step packs a release".into());
    }
    Ok(())
}

#[test]
fn ci_packs_what_ships() {
    let workflow = fs::read_to_string(root().join(".github/workflows/ci.yml")).unwrap();
    assert_eq!(packs_what_ships(&workflow), Ok(()));
}

#[test]
fn a_packed_brain_of_other_features_is_found() {
    let workflow = fs::read_to_string(root().join(".github/workflows/ci.yml")).unwrap();
    for (from, to) in [
        ("          cargo build --locked -p brain\n", ""),
        ("        run: cargo build --locked -p brain\n", ""),
        (
            "          cargo build --locked -p brain\n",
            "          cargo build --locked -p brain --features team-sync\n",
        ),
        (
            "          cargo build --locked -p brain\n",
            "          cargo build --locked -p brain\n          cargo build --locked -p brain --features team-sync\n",
        ),
        (
            "          cargo build --locked -p brain\n",
            "          cargo build --locked -p brain\n          cargo test -p brain --features team-sync\n",
        ),
        ("scripts/pack-release.sh ", "scripts/other.sh "),
    ] {
        assert!(workflow.contains(from), "nothing to plant on: {from}");
        let planted = workflow.replace(from, to);
        assert!(packs_what_ships(&planted).is_err(), "{to:?} passed");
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

/// CI keeps the ONNX Runtime that build-ort.sh builds for Windows. The version it builds is in
/// fetch-ort.sh, and a cache is saved under a name once, so a name that leaves either script out
/// brings back a build that is not used and builds it again on every run. One that leaves out the
/// runner or its toolset keeps CI green with a build the release can no longer make.
fn keeps_the_runtime_by_both_scripts(workflow: &str) -> Result<(), String> {
    let docs = YamlLoader::load_from_str(workflow).map_err(|e| e.to_string())?;
    let keys: Vec<&str> = docs[0]["jobs"]["test"]["steps"]
        .as_vec()
        .into_iter()
        .flatten()
        .filter(|s| s["with"]["path"].as_str() == Some(".ort-built"))
        .filter_map(|s| s["with"]["key"].as_str())
        .collect();
    let [restored, saved] = keys[..] else {
        return Err(format!("{} steps keep the runtime, not two", keys.len()));
    };
    if restored != saved {
        return Err(format!(
            "it is saved as {saved} and looked for as {restored}"
        ));
    }
    for part in [
        "'scripts/build-ort.sh'",
        "'scripts/fetch-ort.sh'",
        "${{ matrix.os }}",
        "${{ steps.toolset.outputs.version }}",
    ] {
        if !restored.contains(part) {
            return Err(format!("{restored} leaves out {part}"));
        }
    }
    // An output no step wrote is empty, so the step is asked for whole, and before the key is used.
    let names_it = |s: &Yaml| {
        s["id"].as_str() == Some("toolset")
            && s["if"].as_str() == Some("runner.os == 'Windows'")
            && s["continue-on-error"].is_badvalue()
            && s["run"].as_str().map(str::trim_end)
                == Some(
                    "version=$(scripts/build-ort.sh toolset)\n\
                     echo \"version=$version\" >>\"$GITHUB_OUTPUT\"",
                )
    };
    let named = docs[0]["jobs"]["test"]["steps"]
        .as_vec()
        .into_iter()
        .flatten()
        .take_while(|s| s["with"]["path"].as_str() != Some(".ort-built"))
        .any(names_it);
    if !named {
        return Err("no step names the toolset before its use, or it can fail unseen".into());
    }
    Ok(())
}

#[test]
fn ci_keeps_the_runtime_by_both_scripts() {
    let workflow = fs::read_to_string(root().join(".github/workflows/ci.yml")).unwrap();
    assert_eq!(keeps_the_runtime_by_both_scripts(&workflow), Ok(()));
}

#[test]
fn a_kept_runtime_named_by_one_script_is_found() {
    let workflow = fs::read_to_string(root().join(".github/workflows/ci.yml")).unwrap();
    let both = "'scripts/build-ort.sh', 'scripts/fetch-ort.sh'";
    assert!(workflow.contains(both), "nothing to plant on");
    for one in ["'scripts/build-ort.sh'", "'scripts/fetch-ort.sh'"] {
        let planted = workflow.replace(both, one);
        assert!(keeps_the_runtime_by_both_scripts(&planted).is_err());
        let planted = workflow.replacen(both, one, 1);
        assert!(keeps_the_runtime_by_both_scripts(&planted).is_err());
    }
    for (from, to) in [
        ("ort-${{ matrix.os }}-", "ort-windows-"),
        ("-${{ steps.toolset.outputs.version }}-", "-"),
        ("$(scripts/build-ort.sh toolset)", "14.44"),
        (
            "        id: toolset\n",
            "        id: toolset\n        continue-on-error: true\n",
        ),
        (
            "      - if: runner.os == 'Windows'\n        id: toolset\n",
            "      - if: false\n        id: toolset\n",
        ),
        (
            "          echo \"version=$version\" >>\"$GITHUB_OUTPUT\"\n",
            "",
        ),
        (
            "echo \"version=$version\" >>\"$GITHUB_OUTPUT\"",
            "echo \"version=\" >>\"$GITHUB_OUTPUT\"",
        ),
    ] {
        assert!(workflow.contains(from), "nothing to plant on: {from}");
        let planted = workflow.replace(from, to);
        assert!(
            keeps_the_runtime_by_both_scripts(&planted).is_err(),
            "{to:?} passed"
        );
    }
    let step = "      - if: runner.os == 'Windows'\n        id: toolset\n        run: |\n          \
                version=$(scripts/build-ort.sh toolset)\n          \
                echo \"version=$version\" >>\"$GITHUB_OUTPUT\"\n";
    let after = "      - name: Temporary files on D\n";
    assert!(workflow.contains(step) && workflow.contains(after));
    let planted = workflow
        .replace(step, "")
        .replace(after, &format!("{step}{after}"));
    assert!(
        keeps_the_runtime_by_both_scripts(&planted).is_err(),
        "a toolset named after its use passed"
    );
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

/// SQLCipher's licence asks a binary release to carry its notice, so what a release packs brain
/// into takes every one: the archive, which the package is built from, and the `.mcpb`.
const PACKS_THE_NOTICES: [&str; 2] = [
    r#"scripts/pack-release.sh "$TARGET" "target/release/$EXE" "$RUNNER_TEMP/pack/brain-$VERSION""#,
    r#"(cd "$RUNNER_TEMP/unpack/brain-$version" && cp NOTICE LICENSE THIRD-PARTY-CRATES.txt COPYRIGHT-library.html "$ext/")"#,
];

fn packs_the_notices(workflow: &str) -> Result<(), String> {
    for copy in PACKS_THE_NOTICES {
        if !workflow.lines().any(|l| l.trim() == copy) {
            return Err(format!("no line reads {copy}"));
        }
    }
    Ok(())
}

#[test]
fn a_release_carries_the_notices() {
    let workflow = fs::read_to_string(root().join(".github/workflows/release.yml")).unwrap();
    assert_eq!(packs_the_notices(&workflow), Ok(()));
    for copy in PACKS_THE_NOTICES {
        assert!(
            packs_the_notices(&workflow.replace(copy, "true")).is_err(),
            "without {copy} it passed"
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
    17,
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

/// What a person told brain lives in these tables and columns of `brain.db`; no pass reads it
/// again.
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
    "clients",
    "client_domains",
    "client_contacts",
    "projects",
    "project_signs",
    "settings",
    "hour_spans",
    "weeks",
    "hours_meta",
    "session_meta",
    "session_skips",
    "session_tombstones",
    "session_buried",
    "activity_meta",
    "activity_counts",
    "activity_sends",
    "gaps",
    "misses",
    "slips",
    "room_shown",
    "money_settings",
    "money_transactions",
    "money_layouts",
    "money_rules",
    "batches",
    "changes",
    "work_pools",
    "work_nodes",
    "work_edges",
    "work_moves",
    "work_clears",
];

/// Whether a store migration does anything but add: a statement may only create, add a column,
/// insert a row that replaces none, or update columns no person told, one the file itself has
/// just added among them. A trigger is refused: what it does later is not a migration's to decide.
fn removes_told(sql: &str) -> bool {
    let sql = without_comments(sql).to_lowercase();
    // The tables and columns added so far.
    let mut added = Vec::new();
    sql.split(';').any(|statement| {
        let words: Vec<&str> = statement
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .filter(|w| !w.is_empty())
            .collect();
        let adds = match words.first() {
            None | Some(&"create") => true,
            // `alter table [schema.]name add`.
            Some(&"alter") => {
                if let Some(["table", table, "add", "column", column]) = words.get(1..6) {
                    added.push((table.to_string(), column.to_string()));
                }
                words.get(3..5).is_some_and(|w| w.contains(&"add"))
            }
            Some(&"update") if fills_added(statement, &added) => true,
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

/// `sql` with each comment, `--` to the end of its line or `/* */`, left out as SQLite leaves it
/// out: one that opens inside quotes is text.
fn without_comments(sql: &str) -> String {
    let (mut code, mut rest, mut quote) = (String::new(), sql, None);
    while let Some(c) = rest.chars().next() {
        if quote.is_none() && rest.starts_with("--") {
            rest = rest.find('\n').map_or("", |end| &rest[end..]);
        } else if quote.is_none() && rest.starts_with("/*") {
            rest = rest[2..].split_once("*/").map_or("", |(_, after)| after);
            code.push(' ');
        } else {
            quote = match quote {
                None => match c {
                    '\'' | '"' | '`' => Some(c),
                    '[' => Some(']'),
                    _ => None,
                },
                Some(end) => (c != end).then_some(end),
            };
            code.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    code
}

/// Whether `statement`, its comments left out, is `update t set c = ..` with `c` a column in
/// `added` and no other column set: nobody can have told what it writes over.
fn fills_added(statement: &str, added: &[(String, String)]) -> bool {
    let words: Vec<&str> = statement.split_whitespace().collect();
    let ["update", table, "set", column, "=", value @ ..] = &words[..] else {
        return false;
    };
    let value = value.join(" ");
    // Only text in single quotes is told apart below, so nothing else may hide a bracket.
    if value.contains(['"', '`', '[']) {
        return false;
    }
    // A comma outside every bracket and quote would set a second column.
    let (mut depth, mut quoted) = (0, false);
    let one = value.chars().all(|c| {
        quoted ^= c == '\'';
        if !quoted {
            depth += i32::from(c == '(') - i32::from(c == ')');
        }
        c != ',' || quoted || depth > 0
    });
    // A quote left open was cut at a semicolon in it.
    one && !quoted && added.iter().any(|(t, c)| t == table && c == column)
}

/// The migration directories of `brain.db`: `store`, and `brain_<namespace>` for the others.
const BRAIN_DB_MIGRATIONS: &[&str] = &[
    "crates/brain-index/migrations/store",
    "crates/brain-index/migrations/brain_sessions",
    "crates/brain-index/migrations/brain_activity",
    "crates/brain-hours/migrations/brain_hours",
    "crates/brain-money/migrations/brain_money",
    "crates/brain-work/migrations/brain_work",
];

/// The one step that makes a table again, to drop a CHECK it no longer asks, and the statements of
/// it that do more than add. It keeps every row, which an upgrade test over a graph in use holds
/// it to.
const REMADE: (&str, [&str; 3]) = (
    "crates/brain-work/migrations/brain_work/0002_waits.sql",
    [
        "PRAGMA defer_foreign_keys = ON;",
        "DROP TABLE work_nodes;",
        "DROP TABLE work_nodes_kept;",
    ],
);

/// Whether the step at `path` does more than add, past what it is let by name, each once.
fn removes_unasked(path: &Path, sql: &str) -> bool {
    let (step, statements) = REMADE;
    let lets: &[&str] = if path.ends_with(step) {
        &statements
    } else {
        &[]
    };
    let once = |rest: String, statement: &&str| rest.replacen(statement, "", 1);
    removes_told(&lets.iter().fold(sql.to_string(), once))
}

#[test]
fn only_the_named_step_may_make_a_table_again() {
    let dir = "crates/brain-work/migrations/brain_work";
    let waits = root().join(dir).join("0002_waits.sql");
    let sql = fs::read_to_string(&waits).unwrap();
    assert!(removes_told(&sql));
    assert!(!removes_unasked(&waits, &sql));
    // The same statements in any other step.
    for other in [
        "crates/brain-work/migrations/brain_work/0003_waits.sql",
        "crates/brain-work/migrations/brain_work/10002_waits.sql",
        "crates/brain-money/migrations/brain_money/0002_waits.sql",
    ] {
        assert!(removes_unasked(&root().join(other), &sql), "{other}");
    }
    // Anything more in the step itself, a statement it is let said twice too.
    for more in [
        "DELETE FROM records;",
        "DROP TABLE work_moves_old;",
        "DROP TABLE work_nodes;",
        "DROP TABLE work_nodes_kept;",
    ] {
        let grown = format!("{sql}\n{more}");
        assert!(removes_unasked(&waits, &grown), "{more}");
    }
    // Another table made again.
    let edges = "CREATE TABLE work_edges_kept AS SELECT * FROM work_edges;
        DROP TABLE work_edges;
        CREATE TABLE work_edges(id TEXT PRIMARY KEY);
        INSERT INTO work_edges SELECT * FROM work_edges_kept;
        DROP TABLE work_edges_kept;";
    let next = root().join(dir).join("0003_edges.sql");
    assert!(removes_unasked(&next, edges));
}

#[test]
fn store_migrations_only_add() {
    for dir in BRAIN_DB_MIGRATIONS {
        let mut seen = 0;
        for entry in fs::read_dir(root().join(dir)).unwrap() {
            let path = entry.unwrap().path();
            let sql = fs::read_to_string(&path).unwrap();
            assert!(
                !removes_unasked(&path, &sql),
                "{} removes what was told",
                path.display()
            );
            seen += 1;
        }
        assert!(seen > 0, "{dir} holds no migration");
    }
    for krate in fs::read_dir(root().join("crates")).unwrap() {
        let Ok(dirs) = fs::read_dir(krate.unwrap().path().join("migrations")) else {
            continue;
        };
        for dir in dirs {
            let path = dir.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy();
            let rel = path.strip_prefix(root()).unwrap().to_string_lossy();
            if name == "store" || name.starts_with("brain_") {
                assert!(
                    BRAIN_DB_MIGRATIONS.contains(&&*rel.replace('\\', "/")),
                    "{rel} is not checked"
                );
            }
        }
    }
}

/// The two partial indexes `brain-index` builds when a writer starts, outside the migrations so
/// a release that has the store at its schema version keeps reading it.
fn names_a_due_index(sql: &str) -> bool {
    ["notes_review", "notes_said"]
        .iter()
        .any(|n| sql.contains(n))
}

#[test]
fn no_migration_names_an_index_the_store_builds_at_a_writers_start() {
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
        "UPDATE clients SET name = 'x';",
        "UPDATE session_skips SET folder = '';",
        "UPDATE activity_counts SET n = 0;",
        "UPDATE misses SET truth = '';",
        "CREATE TRIGGER t AFTER INSERT ON clients BEGIN SELECT 1; END;",
        // A comment marker in a quoted name starts no comment, and a comment still parts two words.
        "CREATE TABLE \"a--b\" (x TEXT); DROP TABLE notes;",
        "CREATE TABLE `a--b` (x TEXT); DROP TABLE notes;",
        "CREATE TABLE [a--b] (x TEXT); DROP TABLE notes;",
        "UPDATE notes SET/**/owner = NULL;",
        // Only a column added just before may be filled, in its own table, and nothing beside it.
        "ALTER TABLE slips ADD COLUMN x TEXT; UPDATE slips SET posted = NULL;",
        "ALTER TABLE slips ADD COLUMN x TEXT; UPDATE slips SET x = 1, posted = NULL;",
        "ALTER TABLE slips ADD COLUMN x TEXT; UPDATE slips SET x = '(', posted = NULL;",
        "ALTER TABLE slips ADD COLUMN x TEXT; UPDATE slips SET x = \"(\", posted = NULL;",
        "ALTER TABLE slips ADD COLUMN x TEXT; UPDATE slips SET x = `(`, posted = NULL;",
        "ALTER TABLE slips ADD COLUMN x TEXT; UPDATE slips SET x = [(], posted = NULL;",
        "ALTER TABLE slips ADD COLUMN x TEXT; UPDATE slips SET x = 1 /* ( */, posted = NULL;",
        "ALTER TABLE slips ADD COLUMN x TEXT; UPDATE slips SET x = 1 -- (\n, posted = NULL;",
        "ALTER TABLE slips ADD COLUMN x TEXT; UPDATE slips SET x = '--', posted = NULL;",
        "ALTER TABLE slips ADD COLUMN x TEXT; UPDATE slips SET x = '/*', posted = NULL, what = '*/';",
        "ALTER TABLE slips ADD COLUMN x TEXT; UPDATE slips SET x = '; create ', posted = NULL;",
        "ALTER TABLE slips ADD COLUMN x TEXT; UPDATE gaps SET x = 1;",
        "UPDATE slips SET x = 1; ALTER TABLE slips ADD COLUMN x TEXT;",
        "ALTER TABLE slips ADD COLUMN x TEXT; UPDATE OR REPLACE slips SET x = 1;",
    ] {
        assert!(removes_told(planted), "{planted}");
    }
    // What hours, sessions, activity, money and work were told, in `brain.db` beside the store.
    for table in [
        "clients",
        "client_domains",
        "client_contacts",
        "projects",
        "project_signs",
        "settings",
        "hour_spans",
        "weeks",
        "hours_meta",
        "session_meta",
        "session_skips",
        "session_tombstones",
        "session_buried",
        "activity_meta",
        "activity_counts",
        "activity_sends",
        "gaps",
        "misses",
        "slips",
        "room_shown",
        "money_settings",
        "money_transactions",
        "money_layouts",
        "money_rules",
        "batches",
        "changes",
        "work_pools",
        "work_nodes",
        "work_edges",
        "work_moves",
        "work_clears",
    ] {
        let planted = format!("UPDATE {table} SET x = 0;");
        assert!(removes_told(&planted), "{planted}");
    }
    for fine in [
        "ALTER TABLE notes ADD COLUMN x TEXT;",
        "UPDATE notes SET size = 0;",
        "INSERT INTO meta(key, value) VALUES ('a', 'b');",
        "INSERT OR IGNORE INTO meta(key, value) VALUES ('a', 'b');",
        "ALTER TABLE main.notes ADD COLUMN y TEXT;",
        "ALTER TABLE slips ADD COLUMN x TEXT;
         UPDATE slips SET x = CASE WHEN kind IN ('a', 'b') THEN 'a' ELSE 'b' END;",
        "ALTER TABLE slips ADD COLUMN x TEXT; UPDATE slips SET x = 1 /* was (a, b; c */;",
        "UPDATE OR IGNORE notes SET size = 0;",
        "INSERT INTO meta(key, value) VALUES ('a', 'b') ON CONFLICT DO NOTHING;",
        "-- drop nothing\nCREATE INDEX a ON notes(path);",
    ] {
        assert!(!removes_told(fine), "{fine}");
    }
}

/// A schema built from migration SQL as it lies on disk, each directory's files in name order,
/// which `every_migration_file_is_a_declared_step` holds to the declared order. With `first`,
/// only each directory's first step.
fn schema(dirs: &[&str], first: bool) -> rusqlite::Connection {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    for dir in dirs {
        let mut files: Vec<PathBuf> = fs::read_dir(root().join(dir))
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|x| x == "sql"))
            .collect();
        files.sort();
        assert!(!files.is_empty(), "{dir} holds no migration");
        if first {
            files.truncate(1);
        }
        for file in files {
            conn.execute_batch(&fs::read_to_string(&file).unwrap())
                .unwrap_or_else(|e| panic!("{}: {e}", file.display()));
        }
    }
    conn
}

/// The words of `sql`, comments and spacing gone, with every name and quoted name passed
/// through `name`.
fn words(sql: &str, name: &dyn Fn(&str) -> String) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = sql.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => {}
            '-' if chars.peek() == Some(&'-') => {
                chars.by_ref().find(|&c| c == '\n');
            }
            '\'' | '"' => {
                let mut inner = String::new();
                while let Some(d) = chars.next() {
                    if d == c && chars.next_if_eq(&c).is_none() {
                        break;
                    }
                    inner.push(d);
                }
                out.push(format!("{c}{}{c}", name(&inner)));
            }
            c if c.is_alphanumeric() || c == '_' => {
                let mut word = c.to_string();
                while let Some(d) = chars.next_if(|d| d.is_alphanumeric() || *d == '_') {
                    word.push(d);
                }
                out.push(name(&word));
            }
            c => out.push(c.to_string()),
        }
    }
    out
}

/// A table's own statement, then those of its indexes and triggers, each without its own name.
/// A word that is the second name of one of `pairs` becomes its first, unless it is one of the
/// table's own columns.
fn shape(conn: &rusqlite::Connection, table: &str, pairs: &[(&str, &str)]) -> Vec<String> {
    let mut st = conn
        .prepare("SELECT name FROM pragma_table_xinfo(?1) WHERE hidden = 0")
        .unwrap();
    let columns: Vec<String> = st
        .query_map([table], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let name = |word: &str| match pairs.iter().find(|(_, from)| *from == word) {
        Some((to, _)) if !columns.iter().any(|c| c == word) => to.to_string(),
        _ => word.to_string(),
    };
    let mut st = conn
        .prepare(
            "SELECT type, name, sql FROM sqlite_master WHERE tbl_name = ?1 AND sql IS NOT NULL \
             ORDER BY type <> 'table'",
        )
        .unwrap();
    let rows: Vec<(String, String, String)> = st
        .query_map([table], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(
        rows.first().is_some_and(|r| r.0 == "table"),
        "{table} does not exist"
    );
    let mut out: Vec<String> = rows
        .into_iter()
        .map(|(kind, own, sql)| {
            let mut w = words(&sql, &name);
            if kind != "table" {
                let at = w
                    .iter()
                    .position(|x| *x == own)
                    .unwrap_or_else(|| panic!("{own} is not a word of {sql}"));
                w.remove(at);
            }
            format!("{kind} {}", w.join(" "))
        })
        .collect();
    out[1..].sort();
    out
}

/// What `conn`'s schema holds, by the table or view each statement belongs to; full text
/// shadow tables are their table's own.
fn tables(conn: &rusqlite::Connection) -> Vec<String> {
    let mut st = conn
        .prepare(
            "SELECT DISTINCT m.tbl_name FROM sqlite_master m \
             LEFT JOIN pragma_table_list t ON t.schema = 'main' AND t.name = m.tbl_name \
             WHERE m.sql IS NOT NULL AND t.type IS NOT 'shadow' \
             AND m.tbl_name NOT LIKE 'sqlite\\_%' ESCAPE '\\' ORDER BY 1",
        )
        .unwrap();
    st.query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

/// A legacy directory and the tables it gives `brain.db` or `cache.db`.
struct Taken {
    dir: &'static str,
    /// Whether its triggers carry over.
    triggers: bool,
    /// Each table's new name, with the name it had.
    names: &'static [(&'static str, &'static str)],
}

const TAKEN: &[Taken] = &[
    Taken {
        dir: "crates/brain-index/migrations/activity",
        triggers: true,
        names: &[
            ("activity_meta", "meta"),
            ("activity_counts", "counts"),
            ("gaps", "gaps"),
            ("activity_sends", "sends"),
            ("misses", "misses"),
            ("slips", "slips"),
            ("room_shown", "shown"),
        ],
    },
    Taken {
        dir: "crates/brain-index/migrations/sessions",
        triggers: true,
        names: &[
            ("session_meta", "meta"),
            ("session_exchanges", "exchanges"),
            ("session_records", "records"),
            ("session_seen", "seen"),
            ("session_titles", "titles"),
            ("session_exchanges_fts", "exchanges_fts"),
            ("session_reads", "reads"),
            ("session_tombstones", "tombstones"),
            ("session_skips", "skips"),
            ("session_buried", "buried"),
        ],
    },
    // The directory_version triggers go: brain.db counts directory changes in Rust.
    Taken {
        dir: "crates/brain-hours/migrations",
        triggers: false,
        names: &[
            ("hours_meta", "meta"),
            ("clients", "clients"),
            ("client_domains", "client_domains"),
            ("client_contacts", "client_contacts"),
            ("projects", "projects"),
            ("project_signs", "project_signs"),
            ("settings", "settings"),
            ("hour_spans", "hour_spans"),
            ("weeks", "weeks"),
        ],
    },
    Taken {
        dir: "crates/brain-reflex/migrations",
        triggers: true,
        names: &[
            ("reflex_meta", "meta"),
            ("reflex_verdicts", "verdicts"),
            ("reflex_verdict_sources", "verdict_sources"),
            ("reflex_picks", "picks"),
        ],
    },
];

const BRAIN_DIRS: &[&str] = &[
    "crates/brain-index/migrations/store",
    "crates/brain-index/migrations/brain_sessions",
    "crates/brain-index/migrations/brain_activity",
    "crates/brain-hours/migrations/brain_hours",
    "crates/brain-money/migrations/brain_money",
    "crates/brain-work/migrations/brain_work",
];

const CACHE_DIRS: &[&str] = &[
    "crates/brain-index/migrations/cache_sessions",
    "crates/brain-reflex/migrations/cache_verdicts",
];

/// The tables `cache.db` mirrors from `brain.db` to fence a restore, by their name in each.
const FENCED: &[(&str, &str)] = &[
    ("fence_meta", "session_meta"),
    ("fence_session_tombstones", "session_tombstones"),
    ("fence_session_skips", "session_skips"),
    ("fence_session_buried", "session_buried"),
    ("fence_declined_people", "people"),
    ("fence_declined_person_names", "person_names"),
    ("fence_declined_person_facts", "person_facts"),
];

/// The first step of each new namespace keeps every legacy table it takes over as it was:
/// columns, keys, checks, indexes and triggers alike. Later steps grow under
/// `store_migrations_only_add`, but `cache.db`'s fence mirror keeps up with what it mirrors at
/// every step.
#[test]
fn new_namespaces_keep_the_tables_they_take() {
    let (brain, cache) = (schema(BRAIN_DIRS, true), schema(CACHE_DIRS, true));
    let cached = tables(&cache);
    for Taken {
        dir,
        triggers,
        names: pairs,
    } in TAKEN
    {
        let legacy = schema(&[dir], false);
        let mut had: Vec<String> = pairs.iter().map(|(_, old)| old.to_string()).collect();
        had.sort();
        assert_eq!(tables(&legacy), had, "{dir}: a table left out of TAKEN");
        for (new, old) in *pairs {
            let now = if cached.contains(&new.to_string()) {
                &cache
            } else {
                &brain
            };
            let mut was = shape(&legacy, old, pairs);
            if !triggers {
                was.retain(|s| !s.starts_with("trigger "));
            }
            assert_eq!(
                shape(now, new, &[]),
                was,
                "{dir}: {new} is not the {old} it takes over"
            );
        }
    }

    let (brain, cache) = (schema(BRAIN_DIRS, false), schema(CACHE_DIRS, false));
    let mut fences: Vec<&str> = FENCED.iter().map(|(f, _)| *f).collect();
    fences.sort();
    assert_eq!(
        tables(&cache)
            .iter()
            .filter(|t| t.starts_with("fence_"))
            .collect::<Vec<_>>(),
        fences,
        "a fence table left out of FENCED"
    );
    for (fence, mirrored) in FENCED {
        assert_eq!(
            shape(&cache, fence, &[])[0],
            shape(&brain, mirrored, FENCED)[0],
            "{fence} does not mirror {mirrored}"
        );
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

/// The secret detector reads text on the person's computer and sends none of it anywhere.
#[test]
fn the_detector_names_no_network_client() {
    for name in [
        "brain-note/src/secrets.rs",
        "brain-note/src/redact.rs",
        "brain-note/src/disclosure.rs",
        "brain-note/src/escapes.rs",
        "brain/src/prompt_guard.rs",
    ] {
        let code = fs::read_to_string(root().join("crates").join(name)).unwrap();
        assert_eq!(reaches_out(&code), None, "{name}");
    }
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

/// Words the captured Antigravity hook payloads may hold: made-up kiln text, nothing a person
/// wrote.
const KILN_WORDS: &[&str] = &[
    "update",
    "the",
    "cone",
    "celadon",
    "glaze",
    "firing",
    "schedule",
    "title",
    "reduction",
    "hold",
    "minutes",
    "cool",
    "to",
    "created",
    "file",
    "applied",
    "edit",
    "replacement",
    "in",
    "work",
    "kiln",
    "md",
    "lines",
    "100c",
];

fn only_kiln_words(text: &str) -> bool {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty() && !w.chars().all(|c| c.is_ascii_digit()))
        .all(|w| KILN_WORDS.contains(&w.to_lowercase().as_str()))
}

fn strings<'a>(v: &'a serde_json::Value, out: &mut Vec<&'a str>) {
    match v {
        serde_json::Value::String(s) => out.push(s),
        serde_json::Value::Array(a) => a.iter().for_each(|v| strings(v, out)),
        serde_json::Value::Object(o) => o.values().for_each(|v| strings(v, out)),
        _ => {}
    }
}

/// What a captured payload holds that is not made up.
fn not_made_up(line: &str) -> Vec<String> {
    let p: serde_json::Value = serde_json::from_str(line).expect("a JSON line");
    let id = "00000000-0000-4000-8000-000000000001";
    let mut bad = Vec::new();
    for key in ["conversationId", "rootConversationId"] {
        if p[key] != id {
            bad.push(format!("{key} is not the made-up id"));
        }
    }
    if p["modelName"] != "test-model" {
        bad.push("modelName".into());
    }
    let mut paths = Vec::new();
    for key in [
        "artifactDirectoryPath",
        "transcriptPath",
        "cwd",
        "workspacePaths",
    ] {
        strings(&p[key], &mut paths);
    }
    strings(&p["toolCall"]["args"]["Path"], &mut paths);
    bad.extend(
        paths
            .iter()
            .filter(|s| !s.starts_with("/work/kiln"))
            .map(|s| format!("a path outside /work/kiln: {s}")),
    );
    if let Some(call) = p["toolCall"]["id"].as_str()
        && !(call.len() == 9
            && call.starts_with("call_")
            && call[5..].bytes().all(|b| b.is_ascii_digit()))
    {
        bad.push(format!("toolCall id {call}"));
    }
    let mut words = Vec::new();
    for v in [
        &p["lastUserInput"],
        &p["result"],
        &p["toolCall"]["args"]["Content"],
        &p["toolCall"]["args"]["Target"],
        &p["toolCall"]["args"]["Replacement"],
        &p["toolCall"]["args"]["Edits"],
    ] {
        strings(v, &mut words);
    }
    bad.extend(
        words
            .iter()
            .filter(|s| !only_kiln_words(s))
            .map(|s| format!("words that are not kiln text: {s}")),
    );
    for s in line.split('"') {
        if s.contains("/Users/")
            || s.contains("/home/")
            || s.contains("C:\\Users")
            || s.contains('@')
        {
            bad.push(format!("a real-looking path or address: {s}"));
        }
    }
    bad
}

#[test]
fn antigravity_hook_fixture_holds_only_invented_kiln_text() {
    let text =
        fs::read_to_string(root().join("crates/brain/tests/fixtures/antigravity-hooks.jsonl"))
            .unwrap();
    assert_eq!(text.lines().count(), 7);
    for line in text.lines() {
        assert_eq!(not_made_up(line), Vec::<String>::new());
    }
}

#[test]
fn a_captured_payload_with_real_looking_text_is_caught() {
    let line = r#"{"conversationId":"x","modelName":"test-model","cwd":"/Users/pat/work","lastUserInput":"price the Acme job"}"#;
    let bad = not_made_up(line).join("\n");
    for needle in ["conversationId", "/Users/pat/work", "Acme"] {
        assert!(bad.contains(needle), "{needle} in {bad}");
    }
}

/// The daemon tests whose body waits on the system's watcher, by the way each one says so.
fn waits_on_a_report(source: &str) -> std::collections::BTreeSet<String> {
    const MARKS: [&str; 4] = [
        "Daemon::watching",
        "Daemon::reporting",
        "wait_for_report",
        "wait_for_wake",
    ];
    source
        .split("\n#[test]\n")
        .skip(1)
        .filter_map(|test| test.split("\n}\n").next())
        .filter(|body| MARKS.iter().any(|mark| body.contains(mark)))
        .filter_map(|body| {
            body.split_once("fn ")?
                .1
                .split_once('(')
                .map(|(n, _)| n.into())
        })
        .collect()
}

/// The daemon tests nextest runs with nothing beside them.
fn run_alone(config: &str) -> std::collections::BTreeSet<String> {
    config
        .split("test(=daemon::")
        .skip(1)
        .filter_map(|rest| rest.split_once(')').map(|(n, _)| n.into()))
        .collect()
}

#[test]
fn a_report_waiting_test_is_found_by_how_it_starts_its_daemon() {
    let source = "\n#[test]\nfn a() {\n    Daemon::watching(&h);\n}\n\n#[test]\nfn b() {\n    Daemon::start(&h);\n}\n\nfn helper() {\n    Daemon::reporting(&h);\n}\n";
    assert_eq!(waits_on_a_report(source), ["a".to_string()].into());
}

#[test]
fn every_daemon_test_that_waits_on_a_report_runs_alone() {
    let read = |path: &str| fs::read_to_string(root().join(path)).unwrap();
    assert!(
        read(".config/nextest.toml").contains("'''\nthreads-required = \"num-test-threads\""),
        "the daemon group takes every test thread"
    );
    assert_eq!(
        waits_on_a_report(&read("crates/brain/tests/it/daemon.rs")),
        run_alone(&read(".config/nextest.toml")),
        "the daemon group in .config/nextest.toml holds exactly the tests that wait on a report"
    );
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

/// The Claude directory follows this repository, so what it installs is held to what brain ships.
/// The bundle names no version: main's is not the release's, and with none every change reaches
/// the people who have it.
#[test]
fn the_directory_bundle_is_what_brain_ships() {
    let read = |path: &str| {
        fs::read_to_string(root().join(path))
            .unwrap_or_else(|e| panic!("{path}: {e}"))
            .replace("\r\n", "\n")
    };
    let manifest = read("directory/brain/.claude-plugin/plugin.json");
    let manifest = &YamlLoader::load_from_str(&manifest).unwrap()[0];
    assert_eq!(manifest["name"].as_str(), Some("brain-by-omit"));
    assert!(manifest["version"].is_badvalue(), "a version goes stale");
    // The manifest can declare hooks and servers inline, so its keys are held too.
    let keys: Vec<_> = manifest
        .as_hash()
        .unwrap()
        .keys()
        .filter_map(Yaml::as_str)
        .collect();
    assert_eq!(
        keys,
        ["name", "description", "author", "license", "repository"]
    );

    // Exactly these files: an added hook or skill would run on the computers of everyone who has it.
    let mut shipped = Vec::new();
    let mut folders = vec![root().join("directory/brain")];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else {
                let path = path.strip_prefix(root().join("directory/brain")).unwrap();
                shipped.push(path.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    shipped.sort();
    assert_eq!(
        shipped,
        [
            ".claude-plugin/icon.png",
            ".claude-plugin/plugin.json",
            ".mcp.json",
            "LICENSE",
            "NOTICE",
            "README.md",
            "skills/brain/SKILL.md",
            "start.sh",
        ]
    );

    let servers = read("directory/brain/.mcp.json");
    let servers = &YamlLoader::load_from_str(&servers).unwrap()[0];
    let count = |yaml: &Yaml| yaml.as_hash().map(|hash| hash.len());
    assert_eq!(count(servers), Some(1), "only mcpServers");
    assert_eq!(count(&servers["mcpServers"]), Some(1), "one server");
    let server = &servers["mcpServers"]["brain"];
    assert_eq!(
        count(server),
        Some(2),
        "a command and its arguments, no env"
    );
    assert_eq!(server["command"].as_str(), Some("sh"));
    let args: Vec<_> = server["args"]
        .as_vec()
        .unwrap()
        .iter()
        .filter_map(Yaml::as_str)
        .collect();
    assert_eq!(args, ["${CLAUDE_PLUGIN_ROOT}/start.sh"]);
    assert_eq!(
        read("directory/brain/start.sh"),
        "#!/bin/sh\nexec brain mcp --door claude-code\n"
    );

    for (bundled, source) in [
        ("directory/brain/skills/brain/SKILL.md", "plugin/SKILL.md"),
        ("directory/brain/LICENSE", "LICENSE"),
        ("directory/brain/NOTICE", "NOTICE"),
    ] {
        assert_eq!(read(bundled), read(source), "{bundled} is not {source}");
    }
    // The directory takes its listing icon from here, once, at the first save.
    let icon = |path: &str| fs::read(root().join(path)).unwrap_or_else(|e| panic!("{path}: {e}"));
    assert!(
        icon("directory/brain/.claude-plugin/icon.png") == icon("mcpb/icon.png"),
        "the bundle's icon is not brain's"
    );
}
