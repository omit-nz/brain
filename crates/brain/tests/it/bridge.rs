//! The bridge release: a brain installed at the root of `brain-current` beside `Brain.app` moves
//! the install into the bundle and runs as the bundle's binary. A script stands in for that binary
//! and writes what it was started with.

use std::fs;
use std::io::Write;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// A home with a bare brain installed in `brain-current`, and the `Brain.app` a bridge release
/// puts beside it.
struct Bridged {
    dir: tempfile::TempDir,
}

impl Bridged {
    fn new() -> Bridged {
        let b = Bridged {
            dir: tempfile::tempdir().unwrap(),
        };
        fs::create_dir_all(b.current()).unwrap();
        let built = crate::built();
        if fs::hard_link(&built, b.root()).is_err() {
            fs::copy(&built, b.root()).unwrap();
        }
        b
    }

    fn with_bundle(self) -> Bridged {
        let inside = self.inside();
        fs::create_dir_all(inside.parent().unwrap()).unwrap();
        fs::write(&inside, "#!/bin/sh\necho \"bundle $0 $*\"\ncat\n").unwrap();
        fs::set_permissions(&inside, fs::Permissions::from_mode(0o755)).unwrap();
        self
    }

    fn home(&self) -> PathBuf {
        self.dir.path().canonicalize().unwrap()
    }

    fn current(&self) -> PathBuf {
        self.home().join("data/bin/brain-current")
    }

    fn root(&self) -> PathBuf {
        self.current().join("brain")
    }

    fn inside(&self) -> PathBuf {
        self.current().join("Brain.app/Contents/MacOS/brain")
    }

    fn link(&self) -> PathBuf {
        self.home().join(".local/bin/brain")
    }

    fn agent(&self) -> PathBuf {
        self.home().join("Library/LaunchAgents/nz.omit.brain.plist")
    }

    /// The doors an install of the last bare-binary release has: the link and the login item.
    fn installed_bare(&self, program: &Path) {
        fs::create_dir_all(self.link().parent().unwrap()).unwrap();
        symlink(program, self.link()).unwrap();
        fs::create_dir_all(self.agent().parent().unwrap()).unwrap();
        fs::write(
            self.agent(),
            format!(
                "<plist version=\"1.0\">\n<dict>\n  <key>ProgramArguments</key>\n  <array>\n    \
                 <string>{}</string>\n    <string>daemon</string>\n  </array>\n  \
                 <key>RunAtLoad</key>\n  <true/>\n</dict>\n</plist>\n",
                program.display()
            ),
        )
        .unwrap();
    }

    fn run(&self, program: &Path, args: &[&str], stdin: &str) -> String {
        let mut child = crate::confined(program, &self.home())
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(stdin.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }
}

#[test]
fn the_root_binary_runs_as_the_bundle() {
    let bare = Bridged::new();
    let said = bare.run(&bare.root(), &["--version"], "");
    assert!(said.starts_with("brain "), "{said}");

    let b = Bridged::new().with_bundle();
    let said = b.run(&b.root(), &["search", "two words"], "from stdin\n");
    assert_eq!(
        said,
        format!(
            "bundle {} search two words\nfrom stdin\n",
            b.inside().display()
        )
    );
}

#[test]
fn the_root_binary_moves_the_install_into_the_bundle_once() {
    let b = Bridged::new().with_bundle();
    b.installed_bare(&b.root());
    b.run(&b.link(), &["--version"], "");
    assert_eq!(fs::read_link(b.link()).unwrap(), b.inside());
    let moved = fs::read_to_string(b.agent()).unwrap();
    assert!(
        moved.contains(&format!("<string>{}</string>", b.inside().display())),
        "{moved}"
    );
    assert!(moved.contains("AssociatedBundleIdentifiers"), "{moved}");
    assert!(!moved.contains(&format!("<string>{}</string>", b.root().display())));

    let linked = fs::symlink_metadata(b.link()).unwrap().modified().unwrap();
    let written = fs::metadata(b.agent()).unwrap().modified().unwrap();
    b.run(&b.root(), &["--version"], "");
    assert_eq!(fs::read_to_string(b.agent()).unwrap(), moved);
    assert_eq!(
        fs::symlink_metadata(b.link()).unwrap().modified().unwrap(),
        linked
    );
    assert_eq!(
        fs::metadata(b.agent()).unwrap().modified().unwrap(),
        written
    );
}

/// A link or login item that runs something else is someone's own, and is left as it is.
#[test]
fn another_brains_link_and_login_item_are_left() {
    let b = Bridged::new().with_bundle();
    let other = b.home().join("other-brain");
    fs::write(&other, "").unwrap();
    b.installed_bare(&other);
    let before = fs::read_to_string(b.agent()).unwrap();
    b.run(&b.root(), &["--version"], "");
    assert_eq!(fs::read_link(b.link()).unwrap(), other);
    assert_eq!(fs::read_to_string(b.agent()).unwrap(), before);
}

/// A bundle binary that cannot run takes nothing with it: the root brain still works, so the
/// link and the login item stay on it and it runs on.
#[test]
fn a_bundle_that_cannot_run_leaves_the_install_on_the_root() {
    for (mode, script) in [(0o644, "#!/bin/sh\n"), (0o755, "#!/bin/sh\nexit 1\n")] {
        let b = Bridged::new().with_bundle();
        fs::write(b.inside(), script).unwrap();
        fs::set_permissions(b.inside(), fs::Permissions::from_mode(mode)).unwrap();
        b.installed_bare(&b.root());
        let before = fs::read_to_string(b.agent()).unwrap();
        let said = b.run(&b.root(), &["--version"], "");
        assert!(said.starts_with("brain "), "{mode:o}: {said}");
        assert_eq!(fs::read_link(b.link()).unwrap(), b.root(), "{mode:o}");
        assert_eq!(fs::read_to_string(b.agent()).unwrap(), before, "{mode:o}");
    }
}

/// A `Brain.app` that is a link is not the release's bundle, so nothing moves through it.
#[test]
fn a_linked_bundle_is_not_entered() {
    let b = Bridged::new().with_bundle();
    let bundle = b.root().parent().unwrap().join("Brain.app");
    let elsewhere = b.home().join("Brain.app");
    fs::rename(&bundle, &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &bundle).unwrap();
    b.installed_bare(&b.root());
    let before = fs::read_to_string(b.agent()).unwrap();
    let said = b.run(&b.root(), &["--version"], "");
    assert!(said.starts_with("brain "), "{said}");
    assert_eq!(fs::read_link(b.link()).unwrap(), b.root());
    assert_eq!(fs::read_to_string(b.agent()).unwrap(), before);
}

/// Doors started at once move the install at once, so none leans on a name another may hold.
#[test]
fn two_moves_at_once_leave_one_working_link() {
    for _ in 0..20 {
        let b = Bridged::new().with_bundle();
        b.installed_bare(&b.root());
        let moves: Vec<_> = (0..2)
            .map(|_| {
                crate::confined(&b.root(), &b.home())
                    .arg("--version")
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .unwrap()
            })
            .collect();
        for child in moves {
            let out = child.wait_with_output().unwrap();
            let said = String::from_utf8_lossy(&out.stderr);
            assert!(!said.contains("could not"), "{said}");
        }
        assert_eq!(fs::read_link(b.link()).unwrap(), b.inside());
        let beside = fs::read_dir(b.link().parent().unwrap()).unwrap().count();
        assert_eq!(beside, 1, "a temporary link is left");
    }
}

#[test]
fn the_next_move_clears_what_a_dead_one_left_and_nothing_a_live_one_holds() {
    let b = Bridged::new().with_bundle();
    b.installed_bare(&b.root());
    let mut gone = Command::new("/usr/bin/true").spawn().unwrap();
    gone.wait().unwrap();
    let left = |pid: u32| b.link().with_extension(format!("next-{pid}"));
    let (dead, live) = (left(gone.id()), left(std::process::id()));
    symlink(b.inside(), &dead).unwrap();
    symlink(b.inside(), &live).unwrap();
    b.run(&b.root(), &["--version"], "");
    assert!(!dead.is_symlink(), "the dead move's link stayed");
    assert!(live.is_symlink(), "a running move lost its link");
    assert_eq!(fs::read_link(b.link()).unwrap(), b.inside());
}

#[test]
fn a_login_item_moved_outside_a_bundle_is_not_tied_to_one() {
    let b = Bridged::new();
    b.installed_bare(&b.root());
    let to = b.home().join("elsewhere/brain");
    let moved = brain_platform::service::repoint(&b.home(), &b.root(), &to, || true).unwrap();
    assert!(moved);
    let item = fs::read_to_string(b.agent()).unwrap();
    assert!(item.contains(&to.display().to_string()), "{item}");
    assert!(!item.contains("AssociatedBundleIdentifiers"), "{item}");
}

#[test]
fn a_link_that_cannot_move_does_not_keep_the_login_item_back() {
    let b = Bridged::new().with_bundle();
    b.installed_bare(&b.root());
    let folder = b.link().parent().unwrap().to_path_buf();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o555)).unwrap();
    b.run(&b.root(), &["--version"], "");
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();
    let agent = fs::read_to_string(b.agent()).unwrap();
    assert!(agent.contains(&b.inside().display().to_string()), "{agent}");
}

#[test]
fn a_second_release_keeps_the_bridged_install_working() {
    let b = Bridged::new().with_bundle();
    b.installed_bare(&b.root());
    b.run(&b.link(), &["--version"], "");
    let moved = fs::read_to_string(b.agent()).unwrap();
    // An update swaps the whole folder for the next release's.
    fs::rename(b.current(), b.current().with_extension("old")).unwrap();
    fs::create_dir_all(b.current()).unwrap();
    fs::copy(crate::built(), b.root()).unwrap();
    let b = b.with_bundle();
    let said = b.run(&b.link(), &["search", "again"], "");
    assert!(said.starts_with("bundle "), "{said}");
    assert!(said.ends_with(" search again\n"), "{said}");
    assert_eq!(fs::read_link(b.link()).unwrap(), b.inside());
    assert_eq!(fs::read_to_string(b.agent()).unwrap(), moved);
}

/// The bundle's login item is associated with `Brain.app`; a plain install has none to name.
#[test]
fn only_a_login_item_in_a_bundle_names_it() {
    let plist =
        |program: &str| brain_platform::service::plist(Path::new(program), Path::new("/log"), None);
    let key = "AssociatedBundleIdentifiers";
    assert!(!plist("/i/brain-current/brain").contains(key));
    assert!(plist("/i/brain-current/Brain.app/Contents/MacOS/brain").contains(key));
}

#[test]
fn a_door_registered_before_the_bundle_still_starts() {
    let b = Bridged::new().with_bundle();
    for door in [
        &["mcp", "--door", "claude-code"][..],
        &["hook", "--door", "codex", "prompt"][..],
    ] {
        let said = b.run(&b.root(), door, "{}\n");
        assert_eq!(
            said,
            format!("bundle {} {}\n{{}}\n", b.inside().display(), door.join(" "))
        );
    }
}

/// The updater of the last bare-binary release asks for plain `brain` and `lib/<runtime>` at the
/// release folder's root.
#[test]
fn every_release_meets_the_last_bare_binary_updater() {
    let release = release_folder();
    assert!(assemble(release.path()).status.success());
    for inside in ["brain", "lib", "lib/libonnxruntime.dylib"] {
        let meta = fs::symlink_metadata(release.path().join(inside)).unwrap();
        assert!(!meta.file_type().is_symlink(), "{inside}");
    }

    for inside in ["brain", "lib/libonnxruntime.dylib", "lib"] {
        let release = release_folder();
        let path = release.path().join(inside);
        let aside = release.path().join("aside");
        fs::rename(&path, &aside).unwrap();
        let missing = assemble(release.path());
        assert!(!missing.status.success(), "assembled without {inside}");
        symlink(&aside, &path).unwrap();
        let linked = assemble(release.path());
        assert!(!linked.status.success(), "assembled with {inside} a link");
    }
}

#[test]
fn the_bridge_release_holds_both_layouts() {
    let release = release_folder();
    assert!(assemble(release.path()).status.success());
    for inside in [
        "brain",
        "lib/libonnxruntime.dylib",
        "Brain.app/Contents/MacOS/brain",
        "Brain.app/Contents/Frameworks/libonnxruntime.dylib",
    ] {
        assert!(release.path().join(inside).is_file(), "{inside}");
    }
    let plist = fs::read_to_string(release.path().join("Brain.app/Contents/Info.plist")).unwrap();
    assert!(plist.contains("<string>9.9.9</string>"), "{plist}");
}

#[test]
fn a_brain_that_cannot_run_is_not_assembled() {
    let release = release_folder();
    fs::set_permissions(
        release.path().join("brain"),
        fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    assert!(!assemble(release.path()).status.success());
}

#[cfg(target_os = "macos")]
#[test]
fn a_package_is_not_built_without_the_bundle() {
    let release = release_folder();
    let out = Command::new("bash")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/build-pkg.sh"))
        .arg(release.path())
        .args(["9.9.9", "unmade.pkg"])
        .current_dir(release.path())
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success() && said.contains("holds no Brain.app"),
        "{said}"
    );
}

/// A release folder before its bundle is assembled.
fn release_folder() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("lib")).unwrap();
    fs::write(dir.path().join("lib/libonnxruntime.dylib"), "runtime").unwrap();
    fs::write(dir.path().join("brain"), "brain").unwrap();
    fs::set_permissions(dir.path().join("brain"), fs::Permissions::from_mode(0o755)).unwrap();
    dir
}

fn assemble(release: &Path) -> std::process::Output {
    Command::new("bash")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/bundle-macos.sh"))
        .arg(release)
        .arg("9.9.9")
        .output()
        .unwrap()
}
