//! `brain take-over`, which an install runs: exactly one daemon of this brain is left, running the
//! installed binary. Real `brain daemon` processes in temporary homes, against a `launchctl` stub,
//! so no test reaches the real launchd.

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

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

    /// Waits for the process, which a signal is to have ended: waiting closes a holder's input,
    /// at which it would leave of itself.
    fn assert_ended(&mut self) {
        let status = self.0.wait().unwrap();
        assert!(status.signal().is_some(), "not ended by a signal: {status}");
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
/// names, as launchd would. A file beside it changes what it answers: `unloaded`, `no-domain`,
/// `refuse` with the number of loads still to refuse, and `stuck`, a job that can be neither booted
/// out nor loaded over, only kicked into starting.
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
  bootout) [ ! -e "$d/stuck" ] || exit 5; : >"$d/unloaded" ;;
  kickstart) "$(cat "$d/installed")" daemon </dev/null >/dev/null 2>&1 & ;;
  bootstrap)
    [ ! -e "$d/stuck" ] || exit 5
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

    /// A brain installed and never set up: no config, so its daemon waits for one.
    fn not_set_up() -> Brain {
        let b = Brain {
            h: Home::new(),
            own: false,
            stub: stub(),
        };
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
            // No key, so no daemon here asks for a release and replaces the build under test.
            .env("BRAIN_TEST_RELEASE_KEY", "00".repeat(32))
            .env("BRAIN_TEST_EMBEDDER", "1")
            // A new daemon is waited for by what it does: the test runner ends a hung test.
            .env("BRAIN_TEST_TAKE_OVER_START_MS", "600000")
            // A load refused costs the test no wait.
            .env("BRAIN_TEST_LOAD_APART_MS", "0")
            .env("LL_ORT_DIR", super::daemon::ort_dir(&self.h))
            .env_remove("ORT_DYLIB_PATH")
            .env_remove("LL_MODELS_DIR")
            .current_dir(self.h.vault.path());
        c
    }

    /// A daemon run from the installed binary, returned once it has made its first pass or says it
    /// waits, behind another or for setup.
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
        let up = lines.by_ref().map_while(Result::ok).any(|l| {
            l.starts_with("pass 1:")
                || l.starts_with("waiting for setup")
                || l.contains("waiting for another brain writer")
        });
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
        open_by(&self.lock())
    }

    fn alive(&self) -> PathBuf {
        self.stub.path().join("alive")
    }

    /// The first lines of a script a test writes, so that dropping the brain ends it.
    fn script(&self) -> String {
        format!("#!/bin/sh\nexec 9>>'{}'\n", self.alive().display())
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
                "{}exec 3<>'{}'\n{then}\nread x <'{}'\n",
                self.script(),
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
    /// Ends what is left of the test, by who has a file of its temporary folders open: the daemons,
    /// and the scripts that hold `alive`, which a failed test leaves waiting on a pipe no one will
    /// write.
    fn drop(&mut self) {
        for pid in [self.lock(), self.alive()].iter().flat_map(|f| open_by(f)) {
            if pid > 1 && pid != std::process::id() {
                let _ = Command::new("/bin/kill")
                    .args(["-KILL", &pid.to_string()])
                    .status();
            }
        }
    }
}

/// The processes that have `file` open.
fn open_by(file: &Path) -> Vec<u32> {
    if !file.exists() {
        return Vec::new();
    }
    let out = Command::new("/usr/sbin/lsof")
        .args(["-w", "-t", "--"])
        .arg(file)
        .output()
        .unwrap();
    // `lsof` exits 1 and says nothing where it finds nothing.
    let none = out.status.code() == Some(1) && out.stderr.is_empty();
    if !std::thread::panicking() {
        assert!(out.status.success() || none, "{out:?}");
    }
    String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|l| l.parse().unwrap())
        .collect()
}

fn said(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

const BY_ITSELF: &str = "until you log out or restart this Mac, and no brain command stops it";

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
    let out = b.take_over();
    restarted(&out);
    // No terminal holds the new one, and `brain stop` ends only the login item's.
    assert!(said(&out).contains(BY_ITSELF), "{}", said(&out));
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
    let out = b.take_over();
    restarted(&out);
    assert!(!said(&out).contains(BY_ITSELF), "{}", said(&out));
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
fn a_daemon_waiting_for_setup_gives_way_to_a_new_one() {
    let b = Brain::not_set_up();
    b.own_login_item();
    let old = b.daemon();
    b.install();
    let out = b.take_over();
    restarted(&out);
    assert_ne!(b.the_one_new_daemon(), old.pid());
}

/// The old daemon ends by a signal, so nothing of it stops its chat reader: that one leaves when
/// its input closes, and holds no daemon's lock while it runs.
#[test]
fn a_take_over_leaves_one_daemon_and_one_chat_reader() {
    let b = Brain::new();
    let said = b.pipe("reader");
    // Open for both, so no open of it waits and it has no end between two readers.
    let pipe = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&said)
        .unwrap();
    executable(
        &b.exe().with_file_name("brain-whatsapp"),
        format!(
            "{}exec 3>'{}'\necho \"up $$\" >&3\nwhile read line; do :; done\nexec 9>&-\necho \"gone $$\" >&3\n",
            b.script(),
            said.display()
        )
        .as_bytes(),
    );
    brain_chats::Store::open(&b.data())
        .unwrap()
        .ask(Some(brain_chats::Request::Pair))
        .unwrap();
    let old = b.daemon();
    let mut lines = BufReader::new(pipe).lines().map(Result::unwrap);
    let first = lines.next().unwrap();
    let first = first.strip_prefix("up ").expect("the reader starts");

    restarted(&b.take_over());
    let mut after = [lines.next().unwrap(), lines.next().unwrap()];
    after.sort();
    assert_eq!(after[0], format!("gone {first}"), "{after:?}");
    let second = after[1].strip_prefix("up ").expect("a new reader starts");
    assert_eq!(open_by(&b.alive()), [second.parse::<u32>().unwrap()]);
    assert_ne!(b.the_one_new_daemon(), old.pid());
}

/// A daemon started through a link, as `~/.local/bin/brain` is, finds the reader beside the
/// file the link points to.
#[test]
fn a_daemon_started_through_a_link_runs_the_reader_beside_the_real_file() {
    let b = Brain::new();
    let link = b.stub.path().join("brain-link");
    std::os::unix::fs::symlink(b.exe(), &link).unwrap();
    let started = b.stub.path().join("reader-started");
    executable(
        &b.exe().with_file_name("brain-whatsapp"),
        format!(
            "{}: >'{}'\nwhile read line; do :; done\n",
            b.script(),
            started.display()
        )
        .as_bytes(),
    );
    brain_chats::Store::open(&b.data())
        .unwrap()
        .ask(Some(brain_chats::Request::Pair))
        .unwrap();
    let _daemon = Reaped(
        b.command(&link)
            .arg("daemon")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let state = || {
        brain_chats::Store::open(&b.data())
            .unwrap()
            .link()
            .unwrap()
            .state
    };
    super::daemon::until(
        "the reader to be run or missed",
        || started.exists() || state() == "no-reader",
        state,
    );
    assert!(started.exists(), "{}", state());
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
    let out = b
        .command(&b.exe())
        .env("BRAIN_TEST_TAKE_OVER_ASK_MS", "0")
        .arg("take-over")
        .output()
        .unwrap();
    restarted(&out);
    deaf.assert_ended();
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
    b.own_login_item();
    let mut old = b.daemon();
    let exe = crate::built();
    fs::remove_file(b.exe()).unwrap();
    let out = b.command(&exe).arg("take-over").output().unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    assert!(said(&out).contains("no install"), "{}", said(&out));
    assert!(old.running());
    assert!(b.changes().is_empty(), "{:?}", b.calls());
}

#[test]
fn with_a_config_that_cannot_be_read_the_daemon_is_left() {
    let b = Brain::new();
    b.own_login_item();
    let mut old = b.daemon();
    fs::write(b.h.home.path().join("config/config.toml"), "not toml [").unwrap();
    let out = b.take_over();
    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    assert!(said(&out).contains("left as it is"), "{}", said(&out));
    assert!(old.running());
    assert!(b.changes().is_empty(), "{:?}", b.calls());
}

#[test]
fn a_new_daemon_that_does_not_start_is_said() {
    let b = Brain::new();
    let mut old = b.holder("daemon", "<>", "");
    executable(&b.exe(), b"#!/bin/sh\nexit 1\n");
    let out = b.take_over_of_a_script().output().unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    assert!(said(&out).contains("did not start"), "{}", said(&out));
    old.assert_ended();
}

/// The new release takes the daemon's lock and then refuses the store, as one a newer brain made.
/// It stays to try again, so it is there, found by its lock, and is said not to have started.
#[test]
fn a_new_daemon_that_cannot_open_the_store_did_not_start_and_tries_again() {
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
    let out = b
        .command(&b.exe())
        // Long enough for its first start to fail on a busy computer.
        .env("BRAIN_TEST_TAKE_OVER_START_MS", "10000")
        .arg("take-over")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    for words in ["did not start, and tries again", " status` in a terminal"] {
        assert!(said(&out).contains(words), "{words}: {}", said(&out));
    }
    assert!(!said(&out).contains("still starting"), "{}", said(&out));
    assert!(
        !said(&out).contains("restarted the daemon"),
        "{}",
        said(&out)
    );
    old.assert_ended();
    super::daemon::until(
        "the new daemon's lock",
        || !b.holders().is_empty(),
        || format!("{:?}", b.holders()),
    );
    b.the_one_new_daemon();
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
    old.assert_ended();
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
    old.assert_ended();
    fs::write(go, "\n").unwrap();
}

/// A `launchctl` that, at `call`, runs `first`, says through `expire` that the limit is up and
/// hangs on a pipe no one writes, until the test's brain is dropped.
fn hangs_at(b: &Brain, call: &str, first: &str, expire: &Path) {
    let never = b.pipe("never");
    executable(
        &b.stub.path().join("launchctl"),
        format!(
            "{}[ \"$1\" = {call} ] || exit 0\n{first}\necho >'{}'\nread x <'{}'\n",
            b.script(),
            expire.display(),
            never.display()
        )
        .as_bytes(),
    );
}

#[test]
fn a_launchctl_that_never_answers_does_not_hold_an_install() {
    let b = Brain::new();
    b.own_login_item();
    let mut old = b.daemon();
    let expire = b.pipe("expire");
    hangs_at(&b, "print", "", &expire);
    let out = b
        .command(&b.exe())
        .env("BRAIN_TEST_TAKE_OVER_EXPIRE", &expire)
        .arg("take-over")
        .output()
        .unwrap();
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
    hangs_at(&b, "enable", "", &expire);
    let out = b
        .take_over_of_a_script()
        .env("BRAIN_TEST_TAKE_OVER_EXPIRE", &expire)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    assert!(
        said(&out).contains("a new daemon was started"),
        "{}",
        said(&out)
    );
    old.assert_ended();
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
    hangs_at(&b, "enable", &gone, &expire);
    let out = b
        .take_over_of_a_script()
        .env("BRAIN_TEST_TAKE_OVER_EXPIRE", &expire)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1), "{}", said(&out));
    assert!(
        said(&out).contains("no new daemon could be started"),
        "{}",
        said(&out)
    );
    old.assert_ended();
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
            "{}echo >'{}'\nread x <'{}'\necho '[]'\n",
            b.script(),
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

/// Nothing to replace and a login item that is not this brain's: an update says why it is left,
/// and does not fail.
#[test]
fn a_stopped_brain_beside_another_brains_login_item_says_so_and_ends_well() {
    let b = Brain::new();
    let (item, before) = b.login_item(Some(Path::new("/Users/sam/scratch")));
    let out = b.take_over();
    assert!(out.status.success(), "{}", said(&out));
    assert!(
        said(&out).contains("belongs to another brain"),
        "{}",
        said(&out)
    );
    assert!(b.holders().is_empty());
    assert!(b.calls().is_empty(), "{:?}", b.calls());
    assert_eq!(fs::read_to_string(item).unwrap(), before);
}

#[test]
fn a_stopped_brain_in_a_throwaway_home_says_so_and_ends_well() {
    let b = Brain::new();
    let (item, before) = b.own_login_item();
    let account = tempfile::tempdir().unwrap();
    let out = b
        .command(&b.exe())
        .env("BRAIN_TEST_ACCOUNT_HOME", account.path())
        .arg("take-over")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", said(&out));
    assert!(
        said(&out).contains("this account's home folder is"),
        "{}",
        said(&out)
    );
    assert!(b.holders().is_empty());
    assert!(b.calls().is_empty(), "{:?}", b.calls());
    assert_eq!(fs::read_to_string(item).unwrap(), before);
}

/// What a daemon that opened the store said is not to be taken for the word of the next one,
/// which may be given the same process id.
#[test]
fn the_word_of_an_earlier_daemon_is_gone_before_a_new_one_starts() {
    let b = Brain::new();
    let mut old = b.holder("daemon", "<>", "");
    let up = b.data().join("daemon.up");
    fs::write(&up, "4242").unwrap();
    let go = b.installs_a_daemon_that_stays("");
    let out = b
        .take_over_of_a_script()
        .env("BRAIN_TEST_TAKE_OVER_START_MS", "0")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", said(&out));
    old.assert_ended();
    assert!(!up.exists());
    fs::write(go, "\n").unwrap();
}

#[test]
fn take_over_runs_only_as_the_owner_of_the_data_folder() {
    for uid in ["0", "4294967294"] {
        let b = Brain::new();
        b.own_login_item();
        let mut old = b.daemon();
        let out = b
            .command(&b.exe())
            .arg("take-over")
            .env("BRAIN_TEST_UID", uid)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{uid}: {}", said(&out));
        assert!(
            said(&out).contains("only the owner of"),
            "{uid}: {}",
            said(&out)
        );
        assert!(old.running());
        assert_eq!(b.holders(), [old.pid()]);
        assert!(b.calls().is_empty(), "{:?}", b.calls());
        assert!(!b.data().join("take-over.lock").exists());
    }
}

#[test]
fn a_second_take_over_leaves_the_daemon_to_the_first() {
    let b = Brain::new();
    let mut old = b.daemon();
    b.install();
    let _first = Lock::try_acquire(&b.data().join("take-over.lock"))
        .unwrap()
        .unwrap();
    let out = b.take_over();
    assert!(out.status.success(), "{}", said(&out));
    assert!(
        said(&out).contains("another `brain take-over`"),
        "{}",
        said(&out)
    );
    assert!(old.running());
    assert_eq!(b.holders(), [old.pid()]);
}

/// launchd started the daemon and then `bootstrap` hangs: the limit starts no second one.
#[test]
fn the_limit_starts_no_daemon_beside_one_launchd_has_started() {
    let b = Brain::new();
    b.own_login_item();
    let mut old = b.holder("daemon", "<>", "");
    let ready = b.pipe("ready");
    let expire = b.pipe("expire");
    let go = b.installs_a_daemon_that_stays(&format!("echo >'{}'", ready.display()));
    let load = format!(
        "'{}' daemon </dev/null >/dev/null 2>&1 &\nread x <'{}'",
        b.exe().display(),
        ready.display()
    );
    hangs_at(&b, "bootstrap", &load, &expire);
    let out = b
        .take_over_of_a_script()
        .env("BRAIN_TEST_TAKE_OVER_EXPIRE", &expire)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", said(&out));
    assert!(said(&out).contains("still starting"), "{}", said(&out));
    assert!(
        !said(&out).contains("a new daemon was started"),
        "{}",
        said(&out)
    );
    old.assert_ended();
    assert_eq!(b.holders().len(), 1);
    fs::write(go, "\n").unwrap();
}

/// A job launchd would not boot out is started again by launchd, so none is started beside it.
#[test]
fn a_job_launchd_still_has_is_restarted_by_launchd() {
    let b = Brain::new();
    b.own_login_item();
    let old = b.daemon();
    b.set("stuck", "");
    b.set("installed", b.exe().to_str().unwrap());
    b.install();
    let out = b.take_over();
    restarted(&out);
    assert!(!said(&out).contains(BY_ITSELF), "{}", said(&out));
    assert!(!said(&out).contains("by itself"), "{}", said(&out));
    assert_eq!(b.changes().last().unwrap(), "kickstart", "{:?}", b.calls());
    assert_ne!(b.the_one_new_daemon(), old.pid());
}

/// The daemon started by itself outlives the session that ran the update, so it is not to speak as
/// that session.
#[test]
fn a_daemon_started_by_itself_is_handed_none_of_the_callers_session() {
    let b = Brain::new();
    let mut old = b.holder("daemon", "<>", "");
    let ready = b.pipe("ready");
    let env = b.stub.path().join("env");
    let go = b.installs_a_daemon_that_stays(&format!(
        "awk 'BEGIN {{ for (name in ENVIRON) print name }}' >'{}'\necho >'{}'",
        env.display(),
        ready.display()
    ));
    let mut c = b.take_over_of_a_script();
    let session = [
        "CLAUDECODE",
        "CLAUDE_CODE_SESSION_ID",
        "CLAUDE_CODE_ENTRYPOINT",
        "BRAIN_CALLER",
    ];
    for name in session {
        c.env(name, "of-the-updater");
    }
    // In the test's own folder, or a debug build refuses to run.
    c.env("CLAUDE_CONFIG_DIR", b.h.user.path().join("kept"))
        .env("BRAIN_TEST_TAKE_OVER_START_MS", "0")
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    assert!(c.status().unwrap().success());
    fs::read(ready).unwrap();
    old.assert_ended();
    let handed = fs::read_to_string(env).unwrap();
    let handed: Vec<&str> = handed.lines().collect();
    assert!(handed.contains(&"CLAUDE_CONFIG_DIR"), "{handed:?}");
    for name in session {
        assert!(!handed.contains(&name), "{name} was handed on");
    }
    fs::write(go, "\n").unwrap();
}

/// The daemon starts over on a vault the config now names, and is still the one start.
#[test]
fn a_daemon_asks_an_editor_once_for_one_start() {
    let b = Brain::new();
    fs::create_dir_all(b.data().join("agy-plugin")).unwrap();
    let asked = b.stub.path().join("asked");
    let agy = b.stub.path().join("agy");
    executable(
        &agy,
        format!(
            "#!/bin/sh\necho \"$*\" >>'{}'\necho '[]'\n",
            asked.display()
        )
        .as_bytes(),
    );
    let mut child = b
        .command(&b.exe())
        .env("BRAIN_AGY", &agy)
        .arg("daemon")
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let lines = BufReader::new(child.stderr.take().unwrap()).lines();
    let _daemon = Reaped(child);
    let (say, heard) = std::sync::mpsc::channel();
    std::thread::spawn(move || lines.map_while(Result::ok).try_for_each(|l| say.send(l)));
    let mut said_so_far = Vec::new();
    // Ends before the runner would, so a daemon that never says it shows what it did say.
    let mut wait_for = |wanted: &str| {
        let end = Instant::now() + Duration::from_secs(50);
        loop {
            let Ok(line) = heard.recv_timeout(end.saturating_duration_since(Instant::now())) else {
                panic!("no line with {wanted:?} in:\n{}", said_so_far.join("\n"));
            };
            said_so_far.push(line.clone());
            if line.contains(wanted) {
                return;
            }
        }
    };
    wait_for("pass 1:");
    let once = fs::read_to_string(&asked).unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let config = b.h.home.path().join("config/config.toml");
    let written = fs::read_to_string(&config).unwrap();
    let vault = b.h.vault.path().to_str().unwrap();
    assert!(written.contains(vault), "{written}");
    fs::write(
        &config,
        written.replace(vault, elsewhere.path().to_str().unwrap()),
    )
    .unwrap();
    wait_for("starting over");
    // A pass of the next service, whatever it makes of the folder: it comes after any asking.
    wait_for("pass ");
    assert_eq!(fs::read_to_string(&asked).unwrap(), once);
}

/// A daemon run from its install looks for a newer release, and one that found it would replace
/// the build under test with whatever GitHub has.
#[test]
fn a_daemon_of_a_test_brain_asks_for_no_release() {
    let b = Brain::new();
    let mut child = b
        .command(&b.exe())
        .arg("daemon")
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stderr.take().unwrap())
        .lines()
        .map_while(Result::ok);
    let _daemon = Reaped(child);
    let asked = lines
        .find(|l| l.contains("release"))
        .expect("the daemon ended before it looked for a release");
    assert!(asked.contains("has no release key"), "{asked}");
}
