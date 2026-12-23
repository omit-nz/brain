//! The login item calls against a stub of the system's tool that answers as each test needs.

use std::fs;
use std::path::{Path, PathBuf};

use brain_platform::service::{Item, Service};

/// A tool that adds each call's arguments as a line to `calls`, then runs `body`: a batch file on
/// Windows, a shell script elsewhere. `body` finds its own files in the folder it runs from.
struct Stub {
    dir: tempfile::TempDir,
}

impl Stub {
    fn new(body: &str) -> Stub {
        let stub = Stub {
            dir: tempfile::tempdir().unwrap(),
        };
        stub.answers(body);
        stub
    }

    fn answers(&self, body: &str) {
        let script = self.program();
        #[cfg(windows)]
        fs::write(
            &script,
            format!("@echo off\r\ncd /d \"%~dp0\"\r\n>>calls echo %*\r\n{body}\r\n"),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let text = format!("#!/bin/sh\ncd \"${{0%/*}}\"\necho \"$*\" >> calls\n{body}\n");
            fs::write(&script, text).unwrap();
            fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    fn program(&self) -> PathBuf {
        let name = if cfg!(windows) { "stub.cmd" } else { "stub" };
        self.dir.path().join(name)
    }

    /// The person's own login items, kept in the stub's folder.
    fn items(&self) -> Service {
        Service {
            program: self.program(),
            home: self.dir.path().join("home"),
            brain_home: None,
        }
    }

    /// The calls since the last time this was asked.
    fn calls(&self) -> Vec<String> {
        let file = self.dir.path().join("calls");
        let calls = fs::read_to_string(&file).unwrap_or_default();
        let _ = fs::remove_file(&file);
        calls.lines().map(|l| l.trim_end().to_string()).collect()
    }

    fn start(&self, item: Item) -> std::io::Result<()> {
        fs::create_dir_all(self.dir.path().join("home")).unwrap();
        self.items()
            .start(item, Path::new("brain"), Path::new("log"))
    }
}

/// `echo 2>>calls` would send errors to `calls`, not the digit.
#[cfg(windows)]
#[test]
fn a_call_that_ends_in_a_digit_is_recorded() {
    let stub = Stub::new("exit /b 0");
    std::process::Command::new(stub.program())
        .args(["/x", "2"])
        .status()
        .unwrap();
    assert_eq!(stub.calls(), ["/x 2"]);
}

/// The order Microsoft's schema gives a logon trigger's children: those of every trigger
/// (`triggerBaseType`), then its own.
#[test]
fn a_logon_trigger_keeps_the_schemas_order() {
    const ORDER: [&str; 7] = [
        "Enabled",
        "StartBoundary",
        "EndBoundary",
        "Repetition",
        "ExecutionTimeLimit",
        "UserId",
        "Delay",
    ];
    for (item, holds) in [
        (Item::Daemon, &["Repetition", "UserId"][..]),
        (Item::Tray, &["UserId"]),
    ] {
        let xml = brain_platform::service::task_xml(item, Path::new("C:\\brain.exe"), "u", None);
        let (_, trigger) = xml.split_once("<LogonTrigger>").unwrap();
        let (trigger, _) = trigger.split_once("</LogonTrigger>").unwrap();
        let mut children = Vec::new();
        let mut depth = 0;
        for tag in trigger.split('<').skip(1) {
            if tag.starts_with('/') {
                depth -= 1;
                continue;
            }
            if depth == 0 {
                children.push(tag.split_once('>').unwrap().0);
            }
            depth += 1;
        }
        let place = |child: &&str| ORDER.iter().position(|o| o == child).unwrap();
        assert!(children.is_sorted_by_key(place), "{children:?}");
        assert!(holds.iter().all(|h| children.contains(h)), "{children:?}");
    }
}

/// This person's Task Scheduler.
#[cfg(windows)]
fn scheduler() -> ::windows::Win32::System::TaskScheduler::ITaskService {
    use ::windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
    };
    use ::windows::Win32::System::TaskScheduler::{ITaskService, TaskScheduler};
    use ::windows::Win32::System::Variant::VARIANT;

    let here = VARIANT::default();
    // SAFETY: the class implements the interface, and each call is made on a live object.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).unwrap();
        let service: ITaskService =
            CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER).unwrap();
        service.Connect(&here, &here, &here, &here).unwrap();
        service
    }
}

/// Task Scheduler reads each task. Nothing is registered.
#[cfg(windows)]
#[test]
fn task_scheduler_reads_each_task() {
    let service = scheduler();
    for item in [Item::Daemon, Item::Tray] {
        let xml = brain_platform::service::task_xml(item, Path::new("C:\\brain.exe"), "u", None);
        // SAFETY: each call is made on a live object.
        unsafe {
            let task = service.NewTask(0).unwrap();
            task.SetXmlText(&xml.into()).unwrap();
        }
    }
}

/// When the task next starts by itself, in days since the end of 1899; zero for never.
#[cfg(windows)]
fn next_run(name: &str) -> f64 {
    // SAFETY: each call is made on a live object.
    unsafe {
        let folder = scheduler().GetFolder(&"\\".into()).unwrap();
        folder.GetTask(&name.into()).unwrap().NextRunTime().unwrap()
    }
}

/// Only "no such task" means there is nothing left to delete: a tool that is missing, refused or
/// broken leaves the task in place, and its file is what says whose it is.
#[cfg(windows)]
#[test]
fn a_task_that_cannot_be_deleted_keeps_its_file() {
    let stub = Stub::new("exit /b 0");
    stub.start(Item::Daemon).unwrap();
    let file = stub.items().home.join(".brain/tasks/brain.xml");

    // Access denied, then a scheduler service that does not answer.
    for code in ["-2147024891", "-2147023174"] {
        stub.answers(&format!("echo refused>&2\r\nexit /b {code}"));
        let said = stub.items().stop(Item::Daemon).unwrap_err().to_string();
        assert!(said.contains("refused"), "{said}");
        assert!(file.is_file(), "{code}");
    }

    // The delete is refused and the task still answers.
    stub.answers("if \"%1\"==\"/delete\" (echo refused>&2& exit /b 1)\r\nexit /b 0");
    let said = stub.items().stop(Item::Daemon).unwrap_err().to_string();
    assert!(said.contains("refused"), "{said}");
    assert!(file.is_file());

    let mut missing = stub.items();
    missing.program = stub.dir.path().join("no-schtasks.exe");
    assert!(missing.stop(Item::Daemon).is_err());
    assert!(file.is_file());

    stub.answers(
        "if not \"%1\"==\"/query\" exit /b 1\r\necho %*|findstr /c:\"/hresult\">nul && exit /b -2147024894\r\nexit /b 1",
    );
    stub.calls();
    stub.items().stop(Item::Daemon).unwrap();
    assert!(stub.calls().contains(&"/delete /tn brain /f".to_string()));
    assert!(!file.exists());
}

/// A task, in batch: `up` is there while it runs. Once ended it still runs for a question more, or
/// for good when it does not stop.
#[cfg(windows)]
fn task(stops: bool) -> String {
    let stop = if stops { "del left1 up" } else { "rem" };
    format!(
        "if \"%1\"==\"/run\" echo x>up\r\n\
         if \"%1\"==\"/end\" if exist up echo x>left2\r\n\
         if not \"%1\"==\"/state\" exit /b 0\r\n\
         if exist left1 {stop}\r\n\
         if exist left2 ren left2 left1\r\n\
         if exist up echo 4\r\n\
         exit /b 0"
    )
}

/// `IgnoreNew` drops a run of a task that still runs, and says nothing.
#[cfg(windows)]
#[test]
fn a_task_is_run_again_only_once_it_has_stopped() {
    let stub = Stub::new(&task(true));
    let up = stub.dir.path().join("up");
    stub.start(Item::Daemon).unwrap();
    assert!(up.exists());

    // Started again and restarted, it is asked after until it has stopped.
    for again in ["start", "restart"] {
        stub.calls();
        match again {
            "start" => stub.start(Item::Daemon).unwrap(),
            _ => assert!(stub.items().restart_if_loaded(Item::Daemon, false).unwrap()),
        }
        let calls = stub.calls();
        let at = |verb: &str| calls.iter().position(|c| c.starts_with(verb)).unwrap();
        let asked = calls[at("/end")..at("/run")].iter();
        let asked = asked.filter(|c| c.starts_with("/state")).count();
        assert_eq!(asked, 2, "{again}: {calls:?}");
        assert!(up.exists(), "{again}");
    }

    assert!(stub.items().end_for_update(Item::Daemon).unwrap());
    assert!(!up.exists(), "it still ran when the swap was let go ahead");
}

#[cfg(windows)]
#[test]
fn a_task_that_does_not_stop_is_said_and_not_run() {
    let stub = Stub::new(&task(false));
    stub.start(Item::Daemon).unwrap();
    stub.calls();
    let failed = stub
        .items()
        .restart_if_loaded(Item::Daemon, false)
        .unwrap_err();
    assert!(failed.to_string().contains("did not stop"), "{failed}");
    let calls = stub.calls();
    assert!(!calls.iter().any(|c| c.starts_with("/run")), "{calls:?}");
}

/// A copy of `cmd.exe` as `name` in the install under `dir`. Given no command and a pipe it waits
/// on the pipe, so it runs for as long as the test holds it.
#[cfg(windows)]
fn install(dir: &Path, name: &str) -> PathBuf {
    let current = dir.join("bin").join("brain-current");
    fs::create_dir_all(&current).unwrap();
    let exe = current.join(name);
    let cmd = Path::new(&std::env::var_os("SystemRoot").unwrap()).join("System32\\cmd.exe");
    fs::copy(cmd, &exe).unwrap();
    exe
}

/// A process of the test's own, ended with it.
#[cfg(windows)]
struct Running(std::process::Child);

#[cfg(windows)]
impl Running {
    fn new(program: impl AsRef<std::ffi::OsStr>, args: &[&std::ffi::OsStr]) -> Running {
        use std::process::Stdio;
        let child = std::process::Command::new(program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        Running(child.unwrap())
    }
}

#[cfg(windows)]
impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Ends what is left of a program only one test runs: a `conhost.exe` that is killed may leave
/// what it started.
#[cfg(windows)]
struct Leftovers(&'static str);

#[cfg(windows)]
impl Drop for Leftovers {
    fn drop(&mut self) {
        let _ = std::process::Command::new("taskkill")
            .args(["/f", "/im", self.0])
            .output();
    }
}

/// How many processes of the program `name` run.
#[cfg(windows)]
fn count(name: &str) -> usize {
    let filter = format!("imagename eq {name}");
    let out = std::process::Command::new("tasklist")
        .args(["/fi", &filter, "/fo", "csv", "/nh"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).matches(name).count()
}

#[cfg(windows)]
fn becomes(name: &str, running: usize) {
    let by = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while count(name) != running {
        assert!(std::time::Instant::now() < by, "{} of {name}", count(name));
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// A task that says it has stopped once ended, and leaves every process it had: the most Task
/// Scheduler may leave behind.
#[cfg(windows)]
const LEAVES_ITS_PROCESSES: &str = "if \"%1\"==\"/end\" echo x>ended\r\n\
     if \"%1\"==\"/state\" if not exist ended echo 4\r\n\
     exit /b 0";

/// The daemon's task runs `conhost.exe`, and brain under it; one that updated itself runs the new
/// brain under the old, whose file it set aside. Neither a brain that another program started, as
/// an AI app starts `brain mcp`, nor another install's daemon is the task's.
#[cfg(windows)]
#[test]
fn an_ended_daemon_that_updated_itself_leaves_no_process() {
    let name = "brain-ended-daemon.exe";
    let stub = Stub::new("exit /b 0");
    let exe = install(stub.dir.path(), name);
    fs::create_dir_all(stub.items().home).unwrap();
    stub.items()
        .start(Item::Daemon, &exe, Path::new("log"))
        .unwrap();
    // The new brain, another file of the same install.
    let next = stub.dir.path().join("bin").join("next");
    fs::create_dir(&next).unwrap();
    let newer = next.join(name);
    fs::copy(&exe, &newer).unwrap();
    let other = tempfile::tempdir().unwrap();
    let elsewhere = install(other.path(), name);
    let _leftovers = Leftovers(name);

    let headless = std::ffi::OsStr::new("--headless");
    let under = |args: &[&std::ffi::OsStr]| Running::new("conhost.exe", args);
    let _task = under(&[headless, exe.as_os_str(), "/c".as_ref(), newer.as_os_str()]);
    let _theirs = under(&[headless, elsewhere.as_os_str()]);
    // From the file that is not renamed, so `tasklist` goes on calling it by `name`.
    let mut mcp = Running::new(&newer, &[]);
    becomes(name, 4);
    // As an updater does with the brain it runs.
    let aside = stub.dir.path().join("bin").join(".tmpX");
    fs::create_dir(&aside).unwrap();
    fs::rename(&exe, aside.join("exe-aside")).unwrap();

    stub.answers(LEAVES_ITS_PROCESSES);
    assert!(stub.items().end_for_update(Item::Daemon).unwrap());
    // At once: the end returns only when they have gone.
    assert_eq!(count(name), 2);
    assert!(mcp.0.try_wait().unwrap().is_none());
}

/// The tray's task runs the tray itself.
#[cfg(windows)]
#[test]
fn an_ended_tray_leaves_no_process() {
    let name = "brain-ended-tray.exe";
    let stub = Stub::new("exit /b 0");
    let exe = install(stub.dir.path(), name);
    fs::create_dir_all(stub.items().home).unwrap();
    stub.items()
        .start(Item::Tray, &exe, Path::new("log"))
        .unwrap();
    let _leftovers = Leftovers(name);
    let _tray = Running::new(&exe, &[]);
    becomes(name, 1);

    stub.answers(LEAVES_ITS_PROCESSES);
    assert!(stub.items().end_for_update(Item::Tray).unwrap());
    assert_eq!(count(name), 0);
}

/// `brain stop` of a task that would not stop says so, and leaves the task to stop again.
#[cfg(windows)]
#[test]
fn a_stop_of_a_task_that_does_not_stop_keeps_it() {
    let stub = Stub::new(&task(false));
    stub.start(Item::Daemon).unwrap();
    stub.calls();
    let failed = stub.items().stop(Item::Daemon).unwrap_err();
    assert!(failed.to_string().contains("did not stop"), "{failed}");
    let calls = stub.calls();
    assert!(!calls.iter().any(|c| c.starts_with("/delete")), "{calls:?}");
    assert!(stub.items().home.join(".brain/tasks/brain.xml").is_file());
}

/// A task still running after its file was deleted by hand can be stopped.
#[cfg(windows)]
#[test]
fn a_stop_of_a_running_task_with_no_file_deletes_it() {
    let stub = Stub::new(&task(true));
    stub.start(Item::Daemon).unwrap();
    fs::remove_file(stub.items().home.join(".brain/tasks/brain.xml")).unwrap();
    stub.calls();
    stub.items().stop(Item::Daemon).unwrap();
    assert!(stub.calls().contains(&"/delete /tn brain /f".to_string()));
}

/// The tool shares no console with its caller, so it can put no window in front of the person.
#[cfg(windows)]
#[test]
fn the_service_tool_is_run_with_no_console_window() {
    // So that there is a console to share. It fails where there is one already.
    // SAFETY: no pointers.
    unsafe { windows_sys::Win32::System::Console::AllocConsole() };
    // Writes the ids of the processes on the console it runs on.
    let stub = Stub::new("powershell -NoProfile -ExecutionPolicy Bypass -File console.ps1");
    fs::write(
        stub.dir.path().join("console.ps1"),
        "$k = Add-Type -PassThru -Namespace W -Name K -MemberDefinition '\
         [DllImport(\"kernel32.dll\")] public static extern uint GetConsoleProcessList(uint[] i, uint n);'\r\n\
         $ids = New-Object uint32[] 64\r\n\
         $n = $k::GetConsoleProcessList($ids, 64)\r\n\
         $ids[0..($n - 1)] | Set-Content -Encoding ascii console.txt\r\n",
    )
    .unwrap();
    stub.start(Item::Daemon).unwrap();
    let ids = fs::read_to_string(stub.dir.path().join("console.txt")).unwrap();
    let me = std::process::id().to_string();
    assert!(!ids.trim().is_empty());
    assert!(!ids.lines().any(|id| id.trim() == me), "{ids}");
}

/// Registered is not running: a tray the person quit is still registered.
#[cfg(windows)]
#[test]
fn a_tray_the_person_quit_is_neither_ended_nor_started() {
    let stub = Stub::new(&task(true));
    stub.start(Item::Tray).unwrap();
    fs::remove_file(stub.dir.path().join("up")).unwrap();
    stub.calls();
    assert!(!stub.items().end_for_update(Item::Tray).unwrap());
    assert!(!stub.items().restart_if_loaded(Item::Tray, false).unwrap());
    let calls = stub.calls();
    assert!(calls.iter().all(|c| c.starts_with("/state")), "{calls:?}");

    // One that brain ended is started again.
    assert!(stub.items().restart_if_loaded(Item::Tray, true).unwrap());
    assert!(stub.dir.path().join("up").exists());
}

/// Between a crash and its next repeat a daemon is not running, and is still wanted: `brain stop`
/// deletes the task of one that is not.
#[cfg(windows)]
#[test]
fn a_daemon_waiting_for_its_next_start_is_started() {
    let stub = Stub::new(&task(true));
    let up = stub.dir.path().join("up");
    stub.start(Item::Daemon).unwrap();
    fs::remove_file(&up).unwrap();
    assert!(stub.items().restart_if_loaded(Item::Daemon, false).unwrap());
    assert!(up.exists());
}

/// The file of a task deleted by hand, or never made, is no task to run: nothing failed.
#[cfg(windows)]
#[test]
fn a_file_with_no_task_behind_it_is_not_running() {
    let stub = Stub::new("exit /b 0");
    stub.start(Item::Daemon).unwrap();
    let refuses_run = |query: &str| {
        stub.answers(&format!(
            "if \"%1\"==\"/run\" (echo refused>&2& exit /b 1)\r\n\
             if \"%1\"==\"/query\" {query}\r\n\
             exit /b 0"
        ));
    };
    refuses_run("echo %*|findstr /c:\"/hresult\">nul && exit /b -2147024894");
    assert!(!stub.items().restart_if_loaded(Item::Daemon, false).unwrap());
    // A start that comes to nothing is still said.
    let said = stub.start(Item::Daemon).unwrap_err().to_string();
    assert!(said.contains("refused"), "{said}");

    // So is a task that is there and does not run.
    refuses_run("exit /b 0");
    let failed = stub.items().restart_if_loaded(Item::Daemon, false);
    let said = failed.unwrap_err().to_string();
    assert!(said.contains("refused"), "{said}");
}

/// What `schtasks` prints of a daemon that has run for five minutes says neither thing: its status
/// is in the person's language, and its last result is of the repeat that `IgnoreNew` refused.
#[cfg(windows)]
#[test]
fn a_task_is_seen_to_run_in_any_language() {
    let stub = Stub::new("exit /b 0");
    stub.start(Item::Daemon).unwrap();
    stub.answers(
        "if \"%1\"==\"/end\" echo x>ended\r\n\
         if exist ended exit /b 0\r\n\
         if \"%1\"==\"/query\" echo \"PC\",\"\\brain\",\"N/A\",\"L\u{e4}uft\",\"X\",\"X\",\"-2147020576\"\r\n\
         if \"%1\"==\"/state\" echo 4\r\n\
         exit /b 0",
    );
    assert!(stub.items().end_for_update(Item::Daemon).unwrap());
    assert!(stub.calls().contains(&"/end /tn brain".to_string()));
}

/// Asked of the real Task Scheduler, of a name no task has.
#[cfg(windows)]
#[test]
fn a_task_that_is_not_there_does_not_run() {
    let name = format!("brain test {}", std::process::id());
    assert!(!brain_platform::service::task_runs(&name).unwrap());
}

/// A window's thread has COM started apartment threaded before brain asks anything on it.
#[cfg(windows)]
#[test]
fn a_task_is_asked_after_on_a_thread_com_already_has() {
    use ::windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

    let name = format!("brain test {}", std::process::id());
    let asked = std::thread::spawn(move || {
        // SAFETY: the first call on a thread of the test's own, which ends with it.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.unwrap();
        brain_platform::service::task_runs(&name)
    });
    assert!(!asked.join().unwrap().unwrap());
}

/// A task that cannot be asked after is not taken for one that stopped. No task may have `<` in
/// its name.
#[cfg(windows)]
#[test]
fn a_name_task_scheduler_refuses_is_said() {
    let said = brain_platform::service::task_runs("brain<test").unwrap_err();
    assert!(said.to_string().contains("brain<test"), "{said}");
}

/// A task of its own on the real Task Scheduler, through a start `IgnoreNew` refuses and its end.
/// CI's Windows job runs it by name; by hand, run it signed in to a desktop.
#[cfg(windows)]
#[test]
#[ignore = "registers and runs a task on this computer"]
fn a_real_task_runs_until_it_is_ended() {
    use brain_platform::service::task_runs;
    use std::time::{Duration, Instant};

    struct Task(String);
    impl Task {
        fn schtasks(&self, verb: &str, rest: &[&str]) -> bool {
            let mut call = std::process::Command::new("schtasks");
            call.args([verb, "/tn", &self.0]).args(rest);
            call.status().unwrap().success()
        }
        fn becomes(&self, runs: bool) -> bool {
            let by = Instant::now() + Duration::from_secs(10);
            while task_runs(&self.0).unwrap() != runs {
                if Instant::now() > by {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            true
        }
    }
    impl Drop for Task {
        fn drop(&mut self) {
            self.schtasks("/end", &[]);
            self.schtasks("/delete", &["/f"]);
        }
    }

    let task = Task(format!("brain test {}", std::process::id()));
    let sleeps = "ping -n 60 127.0.0.1";
    // Today's midnight is past, so only `/run` starts it.
    assert!(task.schtasks("/create", &["/tr", sleeps, "/sc", "once", "/st", "00:00"]));
    assert_eq!(next_run(&task.0), 0.0);
    assert!(!task_runs(&task.0).unwrap());
    assert!(task.schtasks("/run", &[]));
    assert!(task.becomes(true));
    // Dropped, as an instance runs, and it runs on.
    task.schtasks("/run", &[]);
    std::thread::sleep(Duration::from_secs(2));
    assert!(task_runs(&task.0).unwrap());
    assert!(task.schtasks("/end", &[]));
    assert!(task.becomes(false));
}

/// The tool's own words, when the task it could not end runs on.
#[cfg(windows)]
#[test]
fn a_refused_end_says_why() {
    let stub = Stub::new("exit /b 0");
    stub.start(Item::Daemon).unwrap();
    stub.answers(
        "if \"%1\"==\"/state\" echo 4\r\n\
         if \"%1\"==\"/end\" (echo refused>&2& exit /b 5)\r\n\
         exit /b 0",
    );
    stub.calls();
    let failed = stub.items().restart_if_loaded(Item::Daemon, false);
    let said = failed.unwrap_err().to_string();
    assert!(said.contains("refused"), "{said}");
    let calls = stub.calls();
    assert!(!calls.iter().any(|c| c.starts_with("/run")), "{calls:?}");
    // Asked once before the end and once after: what was refused is not waited for.
    let asked = calls.iter().filter(|c| c.starts_with("/state")).count();
    assert_eq!(asked, 2, "{calls:?}");
}

/// A task that stops by itself first leaves nothing to end, and the refusal is no failure.
#[cfg(windows)]
#[test]
fn a_refused_end_of_a_task_that_has_stopped_is_no_failure() {
    let stub = Stub::new("exit /b 0");
    stub.start(Item::Daemon).unwrap();
    stub.answers(
        "if \"%1\"==\"/state\" if not exist ended echo 4\r\n\
         if \"%1\"==\"/end\" (echo x>ended& echo refused>&2& exit /b 5)\r\n\
         exit /b 0",
    );
    stub.calls();
    assert!(stub.items().restart_if_loaded(Item::Daemon, false).unwrap());
    assert!(stub.calls().contains(&"/run /tn brain".to_string()));
}

/// launchd keeps an agent loaded once it has ended, so loaded is not running.
#[cfg(target_os = "macos")]
#[test]
fn launchd_starts_no_tray_the_person_quit() {
    for (state, item, restarts) in [
        ("running", Item::Tray, true),
        ("not running", Item::Tray, false),
        // Between a crash and its next start, a daemon is restarted at once.
        ("spawn scheduled", Item::Daemon, true),
    ] {
        let stub = Stub::new("exit 0");
        stub.start(item).unwrap();
        stub.answers(&format!(
            "[ \"$1\" != print ] || printf 'gui/501/x = {{\\n\\tstate = {state}\\n}}\\n'"
        ));
        stub.calls();
        let restarted = stub.items().restart_if_loaded(item, false).unwrap();
        assert_eq!(restarted, restarts, "{item:?} {state}");
        let calls = stub.calls();
        let started = calls.iter().any(|c| c.starts_with("kickstart"));
        assert_eq!(started, restarts, "{calls:?}");
    }
}

/// Output that does not say the tray's state is not taken for a tray the person quit.
#[cfg(target_os = "macos")]
#[test]
fn a_tray_whose_state_launchd_does_not_say_is_an_error() {
    for printed in [
        "",
        "x = {\\n\\tgroup = {\\n\\t\\tstate = active\\n\\t}\\n}\\n",
    ] {
        let stub = Stub::new("exit 0");
        stub.start(Item::Tray).unwrap();
        stub.answers(&format!("[ \"$1\" != print ] || printf '{printed}'"));
        stub.calls();
        let failed = stub.items().restart_if_loaded(Item::Tray, false);
        let said = failed.unwrap_err().to_string();
        assert!(said.contains("gave no state"), "{said}");
        let calls = stub.calls();
        assert!(calls.iter().all(|c| c.starts_with("print ")), "{calls:?}");
    }
}

#[cfg(windows)]
#[test]
fn a_task_that_cannot_be_asked_after_is_said() {
    let stub = Stub::new("exit /b 0");
    stub.start(Item::Tray).unwrap();
    stub.answers("echo refused>&2\r\nexit /b -2147024891");
    let failed = stub
        .items()
        .restart_if_loaded(Item::Tray, false)
        .unwrap_err();
    assert!(failed.to_string().contains("refused"), "{failed}");
}

/// Windows takes two spellings of a folder that differ in case for one folder.
#[cfg(windows)]
#[test]
fn a_brain_home_in_another_case_is_still_its_own() {
    let stub = Stub::new("exit /b 0");
    let under = |brain_home: &str| Service {
        brain_home: Some(PathBuf::from(brain_home)),
        ..stub.items()
    };
    fs::create_dir_all(stub.items().home).unwrap();
    let start =
        |brain_home| under(brain_home).start(Item::Daemon, Path::new("brain"), Path::new("log"));
    start("C:\\Users\\Zo\u{eb}\\Brain").unwrap();
    start("c:\\users\\ZO\u{cb}\\brain\\").unwrap();
    let said = start("C:\\Users\\Zoe\\Brain").unwrap_err().to_string();
    assert!(said.contains("belongs to another brain"), "{said}");

    // It folds a character to one other, never to two: a sharp s is not a double s.
    under("C:\\Users\\Zo\u{eb}\\Brain")
        .stop(Item::Daemon)
        .unwrap();
    start("C:\\Users\\stra\u{df}e").unwrap();
    let said = start("C:\\Users\\STRASSE").unwrap_err().to_string();
    assert!(said.contains("belongs to another brain"), "{said}");
}

/// `is-active` exits 3 for a unit that is not active and 4 for one that is not there. Any other
/// failure is not an answer.
#[cfg(target_os = "linux")]
#[test]
fn a_unit_that_cannot_be_asked_after_is_said() {
    let stub = Stub::new("exit 0");
    stub.start(Item::Daemon).unwrap();
    stub.calls();
    for code in [3, 4] {
        stub.answers(&format!("[ \"$2\" != is-active ] || exit {code}"));
        assert!(!stub.items().restart_if_loaded(Item::Daemon, false).unwrap());
        assert_eq!(stub.calls().len(), 1, "{code}");
    }
    stub.answers("echo 'Failed to connect to bus' >&2\nexit 1");
    let failed = stub.items().restart_if_loaded(Item::Daemon, false);
    let said = failed.unwrap_err().to_string();
    assert!(said.contains("Failed to connect to bus"), "{said}");
}

/// No command starts the tray, so what is said of one names none.
#[test]
fn what_is_said_of_the_tray_names_no_command() {
    let fails = if cfg!(windows) {
        "if \"%1\"==\"/end\" echo x>ended\r\n\
         if not exist ended echo 4\r\n\
         if \"%1\"==\"/run\" exit /b 5\r\n\
         exit /b 0"
    } else {
        "case \"$*\" in kickstart* | *restart*) exit 5 ;; print*) printf '\\tstate = running\\n' ;; esac"
    };
    for (item, command) in [(Item::Daemon, true), (Item::Tray, false)] {
        let stub = Stub::new(if cfg!(windows) { "exit /b 0" } else { "exit 0" });
        stub.start(item).unwrap();
        stub.calls();
        let scratch = Service {
            brain_home: Some(stub.dir.path().join("scratch")),
            ..stub.items()
        };
        let said = scratch.stop(item).unwrap_err().to_string();
        assert!(said.contains("belongs to another brain"), "{said}");
        assert_eq!(said.contains("`brain daemon`"), command, "{said}");
        assert_eq!(said.contains('`'), command, "{said}");
        assert!(stub.calls().is_empty());

        stub.answers(fails);
        let failed = stub.items().restart_if_loaded(item, false).unwrap_err();
        let said = failed.to_string();
        assert_eq!(said.contains("`brain start`"), command, "{said}");
        assert_eq!(said.contains("next login"), !command, "{said}");

        #[cfg(target_os = "macos")]
        {
            stub.answers("[ \"$1\" != bootstrap ] || exit 5");
            let said = stub.start(item).unwrap_err().to_string();
            assert!(said.contains("outside your desktop login"), "{said}");
            assert_eq!(said.contains("`brain start`"), command, "{said}");
        }
    }
}
