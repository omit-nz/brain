//! `brain take-over`, which an install runs: exactly one daemon of this brain is left, running the
//! installed binary. Real `brain daemon` processes in temporary homes, against a `launchctl` stub,
//! so no test reaches the real launchd.

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};

use brain_platform::fs::Lock;

use super::Home;

/// A process that ends with whoever holds it.
struct Reaped(Child);

impl Drop for Reaped {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Reaped {
    fn pid(&self) -> u32 {
        self.0.id()
    }

    fn running(&mut self) -> bool {
        self.0.try_wait().unwrap().is_none()
    }
}

/// A brain set up and installed in temporary folders, with a `launchctl` of its own.
struct Brain {
    h: Home,
    /// With no `BRAIN_HOME`, as the person's own brain is: its folders are under `HOME`.
    own: bool,
    stub: tempfile::TempDir,
}

/// A `launchctl` that records its calls and, asked to load a property list, starts the daemon it
/// names, as launchd would. A file beside it changes what it answers: `unloaded`, `no-domain`, and
/// `refuse` with the number of loads still to refuse.
fn stub() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let script = format!(
        r#"#!/bin/sh
d='{}'
echo "$*" >>"$d/calls"
case "$1" in
  print)
    case "$2" in
      gui/*/*) [ ! -e "$d/unloaded" ] || exit 113 ;;
      *) [ ! -e "$d/no-domain" ] || exit 125 ;;
    esac ;;
  bootout) : >"$d/unloaded" ;;
  bootstrap)
    n=$(cat "$d/refuse" 2>/dev/null || echo 0)
    if [ "$n" -gt 0 ]; then
      echo $((n - 1)) >"$d/refuse"
      echo 'Bootstrap failed: 5: Input/output error' >&2
      exit 5
    fi
    rm -f "$d/unloaded"
    exe=$(sed -n 's:^ *<string>\(/.*/brain\)</string>$:\1:p' "$3")
    "$exe" daemon </dev/null >/dev/null 2>&1 & ;;
esac
exit 0
"#,
        dir.path().display()
    );
    executable(&dir.path().join("launchctl"), script.as_bytes());
    dir
}

fn executable(path: &Path, bytes: &[u8]) {
    fs::write(path, bytes).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

impl Brain {
    fn new() -> Brain {
        let b = Brain {
            h: Home::new(),
            own: false,
            stub: stub(),
        };
        b.h.init();
        b.install();
        b
    }

    /// The person's own brain, set up with no `BRAIN_HOME`.
    fn own() -> Brain {
        let b = Brain {
            h: Home::new(),
            own: true,
            stub: stub(),
        };
        let vault = b.h.vault.path().to_str().unwrap().to_string();
        let out = b
            .command(&crate::built())
            .args(["init", "--me", "riley", "--vault", &vault])
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", said(&out));
        b.install();
        b
    }

    fn data(&self) -> PathBuf {
        if self.own {
            self.h
                .user
                .path()
                .join("Library/Application Support/nz.omit.brain")
        } else {
            self.h.home.path().join("data")
        }
    }

    fn exe(&self) -> PathBuf {
        self.data().join("bin/brain-current/brain")
    }

    /// Puts the built brain where an install has it, as a new file, as an installer does.
    fn install(&self) {
        let exe = self.exe();
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        let _ = fs::remove_file(&exe);
        fs::copy(crate::built(), &exe).unwrap();
    }

    fn command(&self, program: &Path) -> Command {
        let mut c = crate::confined(program, self.h.user.path());
        if self.own {
            c.env_remove("BRAIN_HOME");
        } else {
            c.env("BRAIN_HOME", self.h.home.path());
        }
        c.env("BRAIN_LAUNCHCTL", self.stub.path().join("launchctl"))
            .env("BRAIN_TEST_EMBEDDER", "1")
            // A new daemon is waited for by what it does: the test runner ends a hung test.
            .env("BRAIN_TEST_TAKE_OVER_START_MS", "600000")
            .env("LL_ORT_DIR", super::daemon::ort_dir(&self.h))
            .env_remove("ORT_DYLIB_PATH")
            .env_remove("LL_MODELS_DIR")
            .current_dir(self.h.vault.path());
        c
    }

    /// A daemon run from the installed binary, returned once it has made its first pass or says it
    /// waits behind another.
    fn daemon(&self) -> Reaped {
        let mut child = self
            .command(&self.exe())
            .arg("daemon")
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
        let child = Reaped(child);
        let up = lines
            .by_ref()
            .map_while(Result::ok)
            .any(|l| l.starts_with("pass 1:") || l.contains("waiting for another brain writer"));
        assert!(up, "the daemon ended before it was up");
        // Read on, so the daemon is never held up by a full pipe.
        std::thread::spawn(move || lines.for_each(drop));
        child
    }

    /// A shell that opens the daemon's lock with `redirect` (`<>` to write as a daemon does) and
    /// stays until dropped, named `name` in its command line.
    fn holder(&self, name: &str, redirect: &str, before: &str) -> Reaped {
        let lock = self.data().join("daemon.lock");
        fs::create_dir_all(self.data()).unwrap();
        fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(&lock)
            .unwrap();
        let mut child = Command::new("/bin/sh")
            .args([
                "-c",
                &format!("{before}exec 3{redirect}\"$1\"; echo up; read x"),
            ])
            .arg(name)
            .arg(&lock)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        assert_eq!(line, "up\n");
        Reaped(child)
    }

    fn take_over(&self) -> Output {
        self.command(&self.exe()).arg("take-over").output().unwrap()
    }

    /// The processes that have this brain's daemon lock open.
    fn holders(&self) -> Vec<u32> {
        let out = Command::new("/usr/sbin/lsof")
            .args(["-t", "--"])
            .arg(self.data().join("daemon.lock"))
            .output()
            .unwrap();
        String::from_utf8(out.stdout)
            .unwrap()
            .lines()
            .map(|l| l.parse().unwrap())
            .collect()
    }

    /// The one daemon left, having checked that it runs the file installed now.
    fn the_one_new_daemon(&self) -> u32 {
        let holders = self.holders();
        assert_eq!(holders.len(), 1, "{holders:?}");
        let out = Command::new("/usr/sbin/lsof")
            .args(["-a", "-p", &holders[0].to_string(), "-d", "txt", "-F", "i"])
            .output()
            .unwrap();
        let installed = format!("i{}", fs::metadata(self.exe()).unwrap().ino());
        let maps = String::from_utf8(out.stdout).unwrap();
        assert!(
            maps.lines().any(|l| l == installed),
            "it does not run the installed brain ({installed}):\n{maps}"
        );
        holders[0]
    }

    /// Writes the login item of the brain with `brain_home`, naming an install long gone.
    fn login_item(&self, brain_home: Option<&Path>) -> (PathBuf, String) {
        let item = self
            .h
            .user
            .path()
            .join("Library/LaunchAgents/nz.omit.brain.plist");
        fs::create_dir_all(item.parent().unwrap()).unwrap();
        let plist = brain_platform::service::plist(
            Path::new("/Users/sam/old/brain"),
            Path::new("/Users/sam/daemon.log"),
            brain_home,
        );
        fs::write(&item, &plist).unwrap();
        (item, plist)
    }

    fn own_login_item(&self) -> (PathBuf, String) {
        self.login_item((!self.own).then(|| self.h.home.path()))
    }

    fn lock(&self) -> PathBuf {
        self.data().join("daemon.lock")
    }

    /// A named pipe beside the stub: opening one end waits for the other, so a script and its
    /// test meet there.
    fn pipe(&self, name: &str) -> PathBuf {
        let path = self.stub.path().join(name);
        assert!(
            Command::new("/usr/bin/mkfifo")
                .arg(&path)
                .status()
                .unwrap()
                .success()
        );
        path
    }

    /// Installs, in place of brain, a script that opens the daemon's lock as a daemon does, runs
    /// `then` and stays until the test writes to the pipe it returns. It never opens a store.
    fn installs_a_daemon_that_stays(&self, then: &str) -> PathBuf {
        let go = self.pipe("go");
        executable(
            &self.exe(),
            format!(
                "#!/bin/sh\nexec 3<>'{}'\n{then}\nread x <'{}'\n",
                self.lock().display(),
                go.display()
            )
            .as_bytes(),
        );
        go
    }

    /// `take-over` as the build under test runs it, for an install that is a script.
    fn take_over_of_a_script(&self) -> Command {
        let mut c = self.command(&crate::built());
        c.arg("take-over");
        c
    }

    fn set(&self, flag: &str, value: &str) {
        fs::write(self.stub.path().join(flag), value).unwrap();
    }

    fn calls(&self) -> Vec<String> {
        fs::read_to_string(self.stub.path().join("calls"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    /// What launchd was asked to do, without the questions.
    fn changes(&self) -> Vec<String> {
        self.calls()
            .iter()
            .filter(|c| !c.starts_with("print "))
            .filter_map(|c| c.split(' ').next())
            .map(str::to_string)
            .collect()
    }
}

impl Drop for Brain {
    /// Ends what a take-over started: only processes of this test have a file of these temporary
    /// folders open.
    fn drop(&mut self) {
        for pid in self.holders() {
            if pid > 1 && pid != std::process::id() {
                let _ = Command::new("/bin/kill")
                    .args(["-KILL", &pid.to_string()])
                    .status();
            }
        }
    }
}

fn said(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn restarted(out: &Output) {
    assert!(out.status.success(), "{}", said(out));
    assert!(said(out).contains("restarted the daemon"), "{}", said(out));
}

fn did_nothing(out: &Output) {
    assert!(out.status.success(), "{}", said(out));
    assert_eq!(said(out), "");
}

#[test]
fn a_terminal_daemon_and_one_waiting_behind_it_give_way_to_one_new_daemon() {
    let b = Brain::new();
    let holding = b.daemon();
    let waiting = b.daemon();
    b.install();
    restarted(&b.take_over());
    let new = b.the_one_new_daemon();
    assert!(![holding.pid(), waiting.pid()].contains(&new));
    assert!(b.calls().is_empty(), "{:?}", b.calls());
}

#[test]
fn the_login_items_daemon_is_booted_out_and_loaded_again() {
    let b = Brain::new();
    let (item, _) = b.own_login_item();
    let old = b.daemon();
    b.install();
    restarted(&b.take_over());
    assert_ne!(b.the_one_new_daemon(), old.pid());
    assert_eq!(b.changes(), ["bootout", "enable", "bootout", "bootstrap"]);
    let plist = fs::read_to_string(item).unwrap();
    assert!(plist.contains(&format!("<string>{}</string>", b.exe().display())));
}

#[test]
fn the_persons_own_login_items_daemon_is_booted_out_and_loaded_again() {
    let b = Brain::own();
    let (item, _) = b.own_login_item();
    let old = b.daemon();
    b.install();
    restarted(&b.take_over());
    assert_ne!(b.the_one_new_daemon(), old.pid());
    assert_eq!(b.changes(), ["bootout", "enable", "bootout", "bootstrap"]);
    let plist = fs::read_to_string(item).unwrap();
    assert!(plist.contains(&format!("<string>{}</string>", b.exe().display())));
    assert!(!plist.contains("BRAIN_HOME"), "{plist}");
}

#[test]
fn a_login_item_that_cannot_be_read_leaves_the_daemon() {
    let b = Brain::new();
    let (item, _) = b.own_login_item();
    fs::remove_file(&item).unwrap();
    fs::create_dir(&item).unwrap();
    let mut old = b.daemon();
    b.install();
    let out = b.take_over();
    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    assert!(said(&out).contains("left as it is"), "{}", said(&out));
    assert!(old.running());
    assert_eq!(b.holders(), [old.pid()]);
}

#[test]
fn a_loaded_login_item_with_no_daemon_running_is_loaded_again() {
    let b = Brain::new();
    b.own_login_item();
    restarted(&b.take_over());
    b.the_one_new_daemon();
}

#[test]
fn a_stopped_daemon_stays_stopped() {
    let b = Brain::new();
    let (item, before) = b.own_login_item();
    b.set("unloaded", "");
    did_nothing(&b.take_over());
    assert!(b.holders().is_empty());
    assert!(b.changes().is_empty(), "{:?}", b.calls());
    assert_eq!(fs::read_to_string(item).unwrap(), before);
}

#[test]
fn a_terminal_daemon_beside_a_stopped_login_item_leaves_the_item_stopped() {
    let b = Brain::new();
    let (item, before) = b.own_login_item();
    b.set("unloaded", "");
    let old = b.daemon();
    b.install();
    restarted(&b.take_over());
    assert_ne!(b.the_one_new_daemon(), old.pid());
    assert!(b.changes().is_empty(), "{:?}", b.calls());
    assert_eq!(fs::read_to_string(item).unwrap(), before);
}

#[test]
fn with_no_daemon_and_no_login_item_nothing_happens() {
    let b = Brain::new();
    did_nothing(&b.take_over());
    assert!(b.holders().is_empty());
    assert!(b.calls().is_empty(), "{:?}", b.calls());
}

#[test]
fn another_brains_daemon_and_login_item_are_left_alone() {
    let other = Brain::new();
    let mut theirs = other.daemon();
    let b = Brain::new();
    // Both brains are one person's: one home folder, one login item.
    let (item, before) = b.login_item(Some(other.h.home.path()));
    let old = b.daemon();
    b.install();
    restarted(&b.take_over());
    assert_ne!(b.the_one_new_daemon(), old.pid());
    assert!(theirs.running());
    assert_eq!(other.holders(), [theirs.pid()]);
    assert!(b.calls().is_empty(), "{:?}", b.calls());
    assert_eq!(fs::read_to_string(item).unwrap(), before);
}

#[test]
fn the_persons_own_brain_leaves_a_scratch_brains_login_item_alone() {
    let b = Brain::own();
    let (item, before) = b.login_item(Some(Path::new("/Users/sam/scratch")));
    let old = b.daemon();
    b.install();
    restarted(&b.take_over());
    assert_ne!(b.the_one_new_daemon(), old.pid());
    assert!(b.changes().is_empty(), "{:?}", b.calls());
    assert_eq!(fs::read_to_string(item).unwrap(), before);
}

#[test]
fn a_brain_in_a_throwaway_home_never_touches_the_login_item() {
    let b = Brain::new();
    let (item, before) = b.own_login_item();
    let old = b.daemon();
    b.install();
    let account = tempfile::tempdir().unwrap();
    let out = b
        .command(&b.exe())
        .env("BRAIN_TEST_ACCOUNT_HOME", account.path())
        .arg("take-over")
        .output()
        .unwrap();
    restarted(&out);
    assert_ne!(b.the_one_new_daemon(), old.pid());
    assert!(b.calls().is_empty(), "{:?}", b.calls());
    assert_eq!(fs::read_to_string(item).unwrap(), before);
}

#[test]
fn where_the_desktop_login_cannot_be_reached_the_old_daemon_is_left() {
    let b = Brain::new();
    let (item, before) = b.own_login_item();
    b.set("no-domain", "");
    did_nothing(&b.take_over());
    let mut old = b.daemon();
    let out = b.take_over();
    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    assert!(
        said(&out).contains("cannot reach your desktop login"),
        "{}",
        said(&out)
    );
    assert!(old.running());
    assert_eq!(b.holders(), [old.pid()]);
    assert!(b.changes().is_empty(), "{:?}", b.calls());
    assert_eq!(fs::read_to_string(item).unwrap(), before);
}

#[test]
fn a_load_refused_once_is_tried_again() {
    let b = Brain::new();
    b.own_login_item();
    let old = b.daemon();
    b.set("refuse", "1");
    b.install();
    let out = b.take_over();
    restarted(&out);
    assert!(!said(&out).contains("Input/output error"), "{}", said(&out));
    assert_ne!(b.the_one_new_daemon(), old.pid());
    assert_eq!(
        b.changes(),
        ["bootout", "enable", "bootout", "bootstrap", "bootstrap"]
    );
}

#[test]
fn a_load_always_refused_still_leaves_one_new_daemon() {
    let b = Brain::new();
    b.own_login_item();
    let old = b.daemon();
    b.set("refuse", "1000");
    b.install();
    let out = b.take_over();
    restarted(&out);
    assert!(said(&out).contains("Input/output error"), "{}", said(&out));
    assert!(
        said(&out).contains("its login item was not loaded again"),
        "{}",
        said(&out)
    );
    assert_ne!(b.the_one_new_daemon(), old.pid());
}

#[test]
fn a_daemon_that_does_not_end_when_asked_is_killed() {
    let b = Brain::new();
    let mut deaf = b.holder("daemon", "<>", "trap '' TERM; ");
    restarted(&b.take_over());
    assert!(!deaf.running());
    b.the_one_new_daemon();
}

#[test]
fn only_a_daemon_that_holds_the_lock_to_write_is_ended() {
    let b = Brain::new();
    let mut no_daemon = b.holder("backup", "<>", "");
    let mut only_reads = b.holder("daemon", "<", "");
    did_nothing(&b.take_over());
    assert!(no_daemon.running());
    assert!(only_reads.running());
}

#[test]
fn with_no_install_the_daemon_is_left() {
    let b = Brain::new();
    let mut old = b.daemon();
    let exe = crate::built();
    fs::remove_file(b.exe()).unwrap();
    let out = b.command(&exe).arg("take-over").output().unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    assert!(said(&out).contains("no install"), "{}", said(&out));
    assert!(old.running());
}

#[test]
fn with_a_config_that_cannot_be_read_the_daemon_is_left() {
    let b = Brain::new();
    let mut old = b.daemon();
    fs::write(b.h.home.path().join("config/config.toml"), "not toml [").unwrap();
    let out = b.take_over();
    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    assert!(said(&out).contains("left as it is"), "{}", said(&out));
    assert!(old.running());
}

#[test]
fn a_new_daemon_that_does_not_start_is_said() {
    let b = Brain::new();
    let mut old = b.holder("daemon", "<>", "");
    executable(&b.exe(), b"#!/bin/sh\nexit 1\n");
    let out = b.take_over_of_a_script().output().unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    assert!(said(&out).contains("did not start"), "{}", said(&out));
    assert!(!old.running());
}

/// The new release takes the daemon's lock and then refuses the store, as one a newer brain made.
#[test]
fn a_new_daemon_that_cannot_open_the_store_is_a_failure() {
    let b = Brain::new();
    rusqlite::Connection::open(b.data().join("brain.db"))
        .unwrap()
        .execute(
            "INSERT INTO schema_migrations (namespace, id, applied_at) \
             VALUES ('hours', '9999_newer', '2026-12-11T00:00:00Z')",
            [],
        )
        .unwrap();
    let mut old = b.holder("daemon", "<>", "");
    let out = b.take_over();
    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    assert!(said(&out).contains("did not start"), "{}", said(&out));
    assert!(
        !said(&out).contains("restarted the daemon"),
        "{}",
        said(&out)
    );
    assert!(!old.running());
    assert!(!b.data().join("daemon.up").exists());
}

#[test]
fn a_daemon_says_it_is_up_once_it_has_opened_the_store() {
    let b = Brain::new();
    let daemon = b.daemon();
    let up = fs::read_to_string(b.data().join("daemon.up")).unwrap();
    assert_eq!(up, daemon.pid().to_string());
}

#[test]
fn a_new_daemon_still_starting_is_said_to_be_neither_restarted_nor_failed() {
    let b = Brain::new();
    let mut old = b.holder("daemon", "<>", "");
    let go = b.installs_a_daemon_that_stays("");
    let out = b
        .take_over_of_a_script()
        .env("BRAIN_TEST_TAKE_OVER_START_MS", "0")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", said(&out));
    assert!(said(&out).contains("still starting"), "{}", said(&out));
    assert!(
        !said(&out).contains("restarted the daemon"),
        "{}",
        said(&out)
    );
    assert!(!old.running());
    // Waits for the new daemon to be there to read it.
    fs::write(go, "\n").unwrap();
}

/// The limit is up while the new daemon is still starting: it is left to it.
#[test]
fn the_limit_leaves_a_new_daemon_still_starting_to_it() {
    let b = Brain::new();
    let mut old = b.holder("daemon", "<>", "");
    let expire = b.pipe("expire");
    let go = b.installs_a_daemon_that_stays(&format!("echo >'{}'", expire.display()));
    let out = b
        .take_over_of_a_script()
        .env("BRAIN_TEST_TAKE_OVER_EXPIRE", &expire)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", said(&out));
    assert!(said(&out).contains("still starting"), "{}", said(&out));
    assert!(!old.running());
    fs::write(go, "\n").unwrap();
}

/// A `launchctl` that, at `call`, runs `first`, says through `expire` that the limit is up and
/// hangs. Returns the file its process id is written to.
fn hangs_at(b: &Brain, call: &str, first: &str, expire: &Path) -> PathBuf {
    let pid = b.stub.path().join("pid");
    executable(
        &b.stub.path().join("launchctl"),
        format!(
            "#!/bin/sh\n[ \"$1\" = {call} ] || exit 0\n{first}\necho $$ >'{}'\necho >'{}'\nexec sleep 60\n",
            pid.display(),
            expire.display()
        )
        .as_bytes(),
    );
    pid
}

/// Ends the stuck stub. It holds its own pipes only, so the output ended when brain did.
fn end_stuck(pid: &Path) {
    let stuck: u32 = fs::read_to_string(pid).unwrap().trim().parse().unwrap();
    if stuck > 1 {
        let _ = Command::new("/bin/kill")
            .args(["-KILL", &stuck.to_string()])
            .status();
    }
}

#[test]
fn a_launchctl_that_never_answers_does_not_hold_an_install() {
    let b = Brain::new();
    b.own_login_item();
    let mut old = b.daemon();
    let expire = b.pipe("expire");
    let pid = hangs_at(&b, "print", "", &expire);
    let out = b
        .command(&b.exe())
        .env("BRAIN_TEST_TAKE_OVER_EXPIRE", &expire)
        .arg("take-over")
        .output()
        .unwrap();
    end_stuck(&pid);
    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    assert!(said(&out).contains("did not finish"), "{}", said(&out));
    assert!(
        !said(&out).contains("a new daemon was started"),
        "{}",
        said(&out)
    );
    assert!(old.running());
    assert_eq!(b.holders(), [old.pid()]);
}

#[test]
fn the_limit_never_leaves_no_daemon_once_the_old_one_is_ended() {
    let b = Brain::new();
    b.own_login_item();
    let mut old = b.holder("daemon", "<>", "");
    let ready = b.pipe("ready");
    let expire = b.pipe("expire");
    let go = b.installs_a_daemon_that_stays(&format!("echo $$ >'{}'", ready.display()));
    // `enable` comes once the old daemon is ended and before the new one is loaded.
    let pid = hangs_at(&b, "enable", "", &expire);
    let out = b
        .take_over_of_a_script()
        .env("BRAIN_TEST_TAKE_OVER_EXPIRE", &expire)
        .output()
        .unwrap();
    end_stuck(&pid);
    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    assert!(
        said(&out).contains("a new daemon was started"),
        "{}",
        said(&out)
    );
    assert!(!old.running());
    let new: u32 = fs::read_to_string(ready).unwrap().trim().parse().unwrap();
    assert_eq!(b.holders(), [new]);
    fs::write(go, "\n").unwrap();
}

#[test]
fn the_limit_says_when_it_cannot_start_the_daemon_it_owes() {
    let b = Brain::new();
    b.own_login_item();
    let mut old = b.holder("daemon", "<>", "");
    let expire = b.pipe("expire");
    // The install goes while `launchctl` hangs.
    let gone = format!("rm '{}'", b.exe().display());
    let pid = hangs_at(&b, "enable", &gone, &expire);
    let out = b
        .take_over_of_a_script()
        .env("BRAIN_TEST_TAKE_OVER_EXPIRE", &expire)
        .output()
        .unwrap();
    end_stuck(&pid);
    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    assert!(
        said(&out).contains("no new daemon could be started"),
        "{}",
        said(&out)
    );
    assert!(!old.running());
}

/// An installed plugin learns the release as the daemon starts, and an editor can take seconds to
/// answer: the daemon is to be seen by then.
#[test]
fn a_daemon_holds_its_lock_before_it_asks_an_editor_anything() {
    let b = Brain::new();
    fs::create_dir_all(b.data().join("agy-plugin")).unwrap();
    let asked = b.pipe("asked");
    let answer = b.pipe("answer");
    let agy = b.stub.path().join("agy");
    executable(
        &agy,
        format!(
            "#!/bin/sh\necho >'{}'\nread x <'{}'\necho '[]'\n",
            asked.display(),
            answer.display()
        )
        .as_bytes(),
    );
    let _daemon = Reaped(
        b.command(&b.exe())
            .env("BRAIN_AGY", &agy)
            .env("BRAIN_TEST_AGY_TIMEOUT_MS", "600000")
            .arg("daemon")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    fs::read(asked).unwrap();
    let held = Lock::is_held(&b.lock());
    fs::write(answer, "\n").unwrap();
    assert!(held, "asked before the daemon's lock was taken");
}
