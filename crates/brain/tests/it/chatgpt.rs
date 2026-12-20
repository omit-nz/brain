//! `brain connect chatgpt`'s setup, removal and supervision, against a stand-in `schtasks` and
//! stand-in `tunnel-client`s, on every platform; and what the command does outside Windows.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use brain::chatgpt::*;
use brain_platform::fs::{self as files, Privacy, write_atomic, write_user_only};
use brain_platform::process;
use brain_platform::task::{self, Scheduler};
use sha2::{Digest, Sha256};

/// Joined here so no file holds a string a secret scan would take for a key.
fn a_key() -> String {
    format!("sk-{}", "not-a-real-key-".repeat(2))
}

const ID: &str = "tunnel_0123456789abcdef0123456789abcdef";

/// Answers in order; a question past the last answer is a test failure.
struct Answers(VecDeque<String>, Vec<String>);

impl Answers {
    fn new(answers: &[&str]) -> Answers {
        Answers(
            answers.iter().map(|a| format!("{a}\n")).collect(),
            Vec::new(),
        )
    }
}

impl Ask for Answers {
    fn line(&mut self, prompt: &str) -> io::Result<String> {
        self.1.push(format!("line: {prompt}"));
        Ok(self
            .0
            .pop_front()
            .expect("asked more than the test answers"))
    }

    fn hidden(&mut self, prompt: &str) -> io::Result<String> {
        self.1.push(format!("hidden: {prompt}"));
        Ok(self
            .0
            .pop_front()
            .expect("asked more than the test answers"))
    }
}

/// A file in `dir` that runs: a shell script, or a batch file on Windows.
fn script(dir: &Path, name: &str, unix: &str, windows: &str) -> PathBuf {
    if cfg!(windows) {
        let path = dir.join(format!("{name}.cmd"));
        write_atomic(
            dir,
            Path::new(&format!("{name}.cmd")),
            format!("@echo off\r\n{}", windows.replace('\n', "\r\n")).as_bytes(),
            Privacy::Normal,
        )
        .unwrap();
        path
    } else {
        let path = dir.join(name);
        write_atomic(
            dir,
            Path::new(name),
            format!("#!/bin/sh\n{unix}").as_bytes(),
            Privacy::Normal,
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        path
    }
}

/// A `schtasks` stand-in that writes each call's arguments as a line of `calls`, and answers
/// `/Query` as registered from a `/Create` until a `/Delete`.
fn scheduler_stub(dir: &Path) -> Scheduler {
    let calls = dir.join("calls");
    let made = dir.join("registered");
    Scheduler {
        program: script(
            dir,
            "schtasks",
            &format!(
                "echo \"$*\" >> '{calls}'\ncase \"$1\" in\n/Create) : > '{made}' ;;\n\
                 /Delete) rm -f '{made}' ;;\n/Query) [ -e '{made}' ] || exit 1 ;;\nesac\nexit 0\n",
                calls = calls.display(),
                made = made.display()
            ),
            &format!(
                ">>\"{calls}\" echo %*\nif \"%~1\"==\"/Create\" type nul > \"{made}\"\n\
                 if \"%~1\"==\"/Delete\" del /q \"{made}\"\n\
                 if \"%~1\"==\"/Query\" if not exist \"{made}\" exit /b 1\nexit /b 0\n",
                calls = calls.display(),
                made = made.display()
            ),
        ),
    }
}

/// The calls, without the quotes a batch file's `echo %*` keeps around an argument.
fn calls(dir: &Path) -> String {
    std::fs::read_to_string(dir.join("calls"))
        .unwrap_or_default()
        .replace('"', "")
}

struct Box_ {
    _root: tempfile::TempDir,
    folder: PathBuf,
    tools: PathBuf,
    scheduler: Scheduler,
}

fn a_box() -> Box_ {
    let root = tempfile::tempdir().unwrap();
    let tools = root.path().join("tools");
    files::create_dir_private(&tools).unwrap();
    let scheduler = scheduler_stub(&tools);
    Box_ {
        folder: root.path().join("data").join(FOLDER),
        tools,
        scheduler,
        _root: root,
    }
}

fn set_up_in(b: &Box_, ask: &mut Answers) -> anyhow::Result<()> {
    let client = b.tools.join("tunnel-client");
    let find = move |_: &Path, _: &mut dyn Write| Ok(client.clone());
    let setup = Setup {
        folder: b.folder.clone(),
        brain: PathBuf::from("/opt/O'Brien brain/brain"),
        brain_home: None,
        task: "brain ChatGPT tunnel test".into(),
        user: "S-1-5-21-1-2-3-1001".into(),
        scheduler: &b.scheduler,
        client: &find,
        wait: Duration::from_millis(300),
    };
    set_up(&setup, ask, &mut Vec::new())
}

#[test]
fn a_plan_off_the_list_stops_before_anything_is_written() {
    for plan in ["Plus", "pro", "Free", "Go", "", "business class"] {
        let b = a_box();
        let mut ask = Answers::new(&[plan]);
        let err = set_up_in(&b, &mut ask).unwrap_err();
        assert_eq!(err.to_string(), NO_PLAN, "{plan}");
        assert_eq!(ask.1.len(), 1, "asked only the plan: {:?}", ask.1);
        assert!(ask.1[0].contains("Which ChatGPT plan do you have"));
        assert!(!b.folder.exists(), "{plan} wrote {}", b.folder.display());
        assert_eq!(calls(&b.tools), "", "{plan} reached the scheduler");
    }
}

#[test]
fn a_plan_on_the_list_is_taken_however_it_is_written() {
    for plan in [
        "Business",
        "enterprise",
        " EDU ",
        "ChatGPT Business",
        "Enterprise plan",
    ] {
        assert!(plan_allows(plan), "{plan}");
    }
    for plan in ["Plus", "Team plus", "Business Plus", "Pro"] {
        assert!(!plan_allows(plan), "{plan}");
    }
}

#[test]
fn a_tunnel_id_or_key_that_is_not_one_is_asked_again_and_an_empty_one_stops() {
    let b = a_box();
    let mut ask = Answers::new(&["Business", "tunnel_REPLACE_ME", ""]);
    let err = set_up_in(&b, &mut ask).unwrap_err();
    assert!(err.to_string().contains("no tunnel id"), "{err}");
    assert!(!b.folder.exists());
    let mut ask = Answers::new(&["Business", ID, "sk-short", ""]);
    let err = set_up_in(&b, &mut ask).unwrap_err();
    assert!(err.to_string().contains("no API key"), "{err}");
    assert!(ask.1.last().unwrap().starts_with("hidden: API key"));
    assert!(!b.folder.exists());
}

#[test]
fn the_key_is_asked_hidden_and_kept_where_only_this_user_reads_it() {
    let b = a_box();
    let key = a_key();
    let mut ask = Answers::new(&["Business", ID, &format!("{key} ")]);
    // The stand-in scheduler starts nothing, so the tunnel is never called running.
    let err = set_up_in(&b, &mut ask).unwrap_err();
    assert!(err.to_string().contains("did not start"), "{err}");
    assert!(ask.1[2].starts_with("hidden: "), "{:?}", ask.1);
    assert_eq!(std::fs::read_to_string(b.folder.join(KEY)).unwrap(), key);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&b.folder.join(KEY)), 0o600);
        assert_eq!(mode(&b.folder), 0o700);
    }
    let settings = read_settings(&b.folder).unwrap().unwrap();
    assert_eq!(settings.tunnel_id, ID);
    assert!(
        !std::fs::read_to_string(b.folder.join(SETTINGS))
            .unwrap()
            .contains(&key)
    );
    // Registered and started under its name, from a definition that is gone again.
    let said = calls(&b.tools);
    assert!(
        said.contains("/Create /TN brain ChatGPT tunnel test /XML"),
        "{said}"
    );
    assert!(
        said.contains("/Run /TN brain ChatGPT tunnel test"),
        "{said}"
    );
    assert!(!said.contains(&key));
    assert!(!b.folder.join("task.xml").exists());
    // A second run keeps what was saved, with return pressed at each question, and asks no
    // plan.
    let mut ask = Answers::new(&["", ""]);
    let _ = set_up_in(&b, &mut ask);
    assert_eq!(ask.1.len(), 2, "{:?}", ask.1);
    assert_eq!(std::fs::read_to_string(b.folder.join(KEY)).unwrap(), key);
    assert_eq!(read_settings(&b.folder).unwrap().unwrap().tunnel_id, ID);
}

#[test]
fn the_task_runs_the_supervisor_with_the_folder_and_never_the_key() {
    let key = a_key();
    let d = task::definition(
        "d",
        Path::new(r"C:\brain\brain-current\brain.exe"),
        &[
            "chatgpt-tunnel".to_string(),
            r"C:\Users\O Brien\data\chatgpt".to_string(),
        ],
        "S-1-5-21-1",
    );
    assert!(d.contains(r"<Command>C:\brain\brain-current\brain.exe</Command>"));
    assert!(d.contains(
        r"<Arguments>chatgpt-tunnel &quot;C:\Users\O Brien\data\chatgpt&quot;</Arguments>"
    ));
    assert!(!d.contains(&key));
}

#[test]
fn remove_undoes_everything_and_is_safe_to_run_twice() {
    let b = a_box();
    let mut ask = Answers::new(&["Business", ID, &a_key()]);
    let _ = set_up_in(&b, &mut ask);
    assert!(b.folder.join(KEY).exists());
    let said = remove(&b.folder, "brain ChatGPT tunnel test", &b.scheduler).unwrap();
    assert!(said.contains("stopped"), "{said}");
    assert!(!b.folder.exists());
    let made = calls(&b.tools);
    assert!(
        made.contains("/End /TN brain ChatGPT tunnel test"),
        "{made}"
    );
    assert!(
        made.contains("/Delete /TN brain ChatGPT tunnel test /F"),
        "{made}"
    );
    let before = calls(&b.tools).lines().count();
    let said = remove(&b.folder, "brain ChatGPT tunnel test", &b.scheduler).unwrap();
    assert!(said.contains("nothing to remove"), "{said}");
    let after = calls(&b.tools);
    assert!(
        !after.lines().skip(before).any(|l| l.starts_with("/Delete")),
        "{after}"
    );
}

fn settings_in(folder: &Path, client: PathBuf) -> String {
    let key = a_key();
    write_user_only(folder, KEY, key.as_bytes()).unwrap();
    let settings = Settings {
        tunnel_id: ID.into(),
        client,
        brain: PathBuf::from("/opt/O'Brien brain/brain"),
        task: "brain ChatGPT tunnel test".into(),
        brain_home: None,
    };
    write_user_only(
        folder,
        SETTINGS,
        toml::to_string(&settings).unwrap().as_bytes(),
    )
    .unwrap();
    key
}

/// A stand-in `tunnel-client` that notes each start, says its arguments, and ends with `code`.
fn quitter(tools: &Path, code: u8) -> PathBuf {
    let starts = tools.join("starts");
    script(
        tools,
        "quitter",
        &format!(
            "echo started >> '{}'\necho \"$*\"\nexit {code}\n",
            starts.display()
        ),
        &format!(
            ">>\"{}\" echo started\necho %*\nexit /b {code}\n",
            starts.display()
        ),
    )
}

fn starts(tools: &Path) -> usize {
    std::fs::read_to_string(tools.join("starts"))
        .unwrap_or_default()
        .lines()
        .count()
}

#[test]
fn a_client_that_ends_is_started_again_with_a_growing_wait_until_the_bound() {
    let b = a_box();
    let key = settings_in(&b.folder, quitter(&b.tools, 3));
    // A run left the socket behind.
    write_atomic(&b.folder, Path::new(SOCKET), b"", Privacy::Private).unwrap();
    let backoff = Backoff {
        first: Duration::from_secs(5),
        most: Duration::from_secs(15),
        tries: 4,
        healthy: Duration::from_secs(3600),
    };
    let slept = RefCell::new(Vec::new());
    let ended = supervise(&b.folder, &backoff, &|d| slept.borrow_mut().push(d)).unwrap();
    assert_eq!(ended, Ended::Bound(4));
    assert_eq!(starts(&b.tools), 4);
    assert_eq!(
        *slept.borrow(),
        [5, 10, 15].map(Duration::from_secs).to_vec(),
        "doubling, to at most the cap, and none after the last"
    );
    assert!(
        !b.folder.join(SOCKET).exists(),
        "the socket a run left is cleared"
    );
    let state = read_state(&b.folder).unwrap();
    assert_eq!((state.state.as_str(), state.tries), ("stopped", 4));
    let status = status_line(&b.folder).unwrap();
    assert!(
        status.contains("stopped after ending early 4 times"),
        "{status}"
    );
    // The key is in no command line, log or status, only its file.
    let log = std::fs::read_to_string(b.folder.join(LOG)).unwrap();
    assert!(log.contains("--control-plane.api-key file:"), "{log}");
    assert!(log.contains("--health.unix-socket"), "{log}");
    assert!(!log.contains(&key));
    assert!(!status.contains(&key));
    assert!(
        !client_args(&b.folder, &read_settings(&b.folder).unwrap().unwrap())
            .concat()
            .contains(&key)
    );
    assert!(log.contains("starting it again in 5 seconds"), "{log}");
    assert!(log.contains("left stopped"), "{log}");
}

#[test]
fn a_running_client_is_left_alone() {
    let b = a_box();
    let go = b.tools.join("go");
    let starts_file = b.tools.join("starts");
    let client = script(
        &b.tools,
        "stayer",
        &format!(
            "echo started >> '{s}'\nwhile [ ! -e '{go}' ]; do sleep 0.1; done\nexit 0\n",
            s = starts_file.display(),
            go = go.display()
        ),
        &format!(
            ">>\"{s}\" echo started\n:wait\nif exist \"{go}\" exit /b 0\nping -n 2 127.0.0.1 >nul\ngoto wait\n",
            s = starts_file.display(),
            go = go.display()
        ),
    );
    settings_in(&b.folder, client);
    let folder = b.folder.clone();
    let runner = std::thread::spawn(move || {
        let backoff = Backoff {
            first: Duration::from_millis(1),
            most: Duration::from_millis(1),
            tries: 1,
            healthy: Duration::from_secs(3600),
        };
        supervise(&folder, &backoff, &|_| {}).unwrap()
    });
    let until = Instant::now() + Duration::from_secs(20);
    while starts(&b.tools) == 0 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!(starts(&b.tools), 1);
    assert_eq!(read_state(&b.folder).unwrap().state, "running");
    assert_eq!(
        status_line(&b.folder).unwrap(),
        "the ChatGPT tunnel is running"
    );
    // A second supervisor finds the first and leaves.
    assert_eq!(
        supervise(&b.folder, &BACKOFF, &|_| {}).unwrap(),
        Ended::Already
    );
    assert_eq!(starts(&b.tools), 1);
    write_atomic(&b.tools, Path::new("go"), b"", Privacy::Normal).unwrap();
    assert_eq!(runner.join().unwrap(), Ended::Bound(1));
}

#[test]
fn nothing_set_up_says_nothing_and_holds_nothing() {
    let b = a_box();
    assert_eq!(status_line(&b.folder), None);
    assert!(hold(&b.folder).unwrap().is_none());
    settings_in(&b.folder, quitter(&b.tools, 0));
    let status = status_line(&b.folder).unwrap();
    assert!(status.contains("is not running"), "{status}");
    // Nothing runs, so an update stops nothing and starts nothing.
    assert!(hold(&b.folder).unwrap().is_none());
    assert_eq!(calls(&b.tools), "");
}

#[test]
fn the_mcp_command_keeps_backslashes_spaces_and_quotes() {
    assert_eq!(
        mcp_command(Path::new(r"C:\Users\O'Brien x\brain.exe")),
        r"C:\\Users\\O\'Brien\ x\\brain.exe mcp --door other"
    );
}

#[test]
fn the_client_is_installed_only_from_an_archive_matching_its_pin() {
    let b = a_box();
    // A zip of one file, as the release's archive holds tunnel-client and its companions.
    let mut bytes = Vec::new();
    {
        let mut zip = zip::ZipWriter::new(io::Cursor::new(&mut bytes));
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file(
            format!("tunnel-client{}", std::env::consts::EXE_SUFFIX),
            options,
        )
        .unwrap();
        zip.write_all(b"client").unwrap();
        zip.start_file("LICENSE", options).unwrap();
        zip.write_all(b"license").unwrap();
        zip.finish().unwrap();
    }
    let sum: String = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let served = bytes.clone();
    let fetch = move |_: &str| Ok(served.clone());
    // PATH holds no tunnel-client.
    let wrong = Pin {
        url: "https://example.invalid/x.zip",
        sha256: "00",
    };
    if process::find_on_path("tunnel-client").is_some() {
        return;
    }
    let err = find_or_install(&b.folder, &wrong, &fetch, &mut Vec::new()).unwrap_err();
    assert!(!b.folder.join(CLIENT).exists());
    // brain pins an x64 archive alone, so elsewhere it refuses before downloading anything.
    if std::env::consts::ARCH != "x86_64" {
        assert!(err.to_string().contains("only on x64 Windows"), "{err}");
        return;
    }
    assert!(err.to_string().contains("not installed"), "{err}");
    let pin = Pin {
        url: "https://example.invalid/x.zip",
        sha256: Box::leak(sum.into_boxed_str()),
    };
    let exe = find_or_install(&b.folder, &pin, &fetch, &mut Vec::new()).unwrap();
    assert_eq!(std::fs::read(&exe).unwrap(), b"client");
    assert!(b.folder.join(CLIENT).join("LICENSE").is_file());
    // Installed once, then found.
    let again = find_or_install(&b.folder, &wrong, &fetch, &mut Vec::new()).unwrap();
    assert_eq!(again, exe);
}

#[test]
fn the_manual_steps_number_in_order_and_name_every_flag() {
    let steps = manual_steps();
    for n in 1..=5 {
        assert!(steps.contains(&format!("\n{n}. ")), "step {n}: {steps}");
    }
    for flag in [
        "--control-plane.tunnel-id",
        "--control-plane.api-key",
        "--mcp.command",
        "--health.unix-socket",
    ] {
        assert!(steps.contains(flag), "{flag}");
    }
    assert!(steps.contains("What is due in brain?"));
    assert!(steps.contains("step 4 is not done"));
}

/// Every file under `dir`, with its bytes.
#[cfg(not(windows))]
fn snapshot(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for entry in std::fs::read_dir(&d).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                todo.push(path.clone());
                out.push((path, Vec::new()));
            } else {
                let bytes = std::fs::read(&path).unwrap_or_default();
                out.push((path, bytes));
            }
        }
    }
    out.sort();
    out
}

/// Outside Windows brain sets nothing up: the command prints the steps by hand, exits 0 and
/// writes nothing, and `--remove` finds nothing of its own to remove.
#[cfg(not(windows))]
#[test]
fn outside_windows_the_steps_are_printed_and_nothing_is_written() {
    let h = super::Home::new();
    h.init();
    let before = snapshot(h.home.path());
    let out = h.brain().args(["connect", "chatgpt"]).output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let said = String::from_utf8(out.stdout).unwrap();
    assert!(
        said.starts_with("brain sets up ChatGPT's tunnel itself only on Windows"),
        "{said}"
    );
    assert!(said.contains("--control-plane.api-key \"file:$HOME/.openai-tunnel-key\""));
    assert!(said.contains("What is due in brain?"));
    let out = h
        .brain()
        .args(["connect", "chatgpt", "--remove"])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("nothing of it to remove"));
    assert_eq!(snapshot(h.home.path()), before);
    assert!(!h.home.path().join("data").join(FOLDER).exists());
    // Nor does the status speak of a tunnel that is not there.
    assert!(!h.run(&["status"]).contains("ChatGPT tunnel"));
}

#[test]
fn chatgpt_takes_no_option_of_the_other_tools() {
    let h = super::Home::new();
    let out = h
        .brain()
        .args(["connect", "chatgpt", "--as", "riley"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("takes no other option"));
}

/// The whole setup on a Windows runner, with the real Task Scheduler and a stand-in
/// `tunnel-client`: the task registers, runs the supervisor from the install, an update and an
/// `install.ps1` run over it replace the install and leave it running, and `--remove` takes it
/// all out, twice. No tunnel to OpenAI is made.
#[cfg(windows)]
#[test]
fn on_windows_the_task_runs_the_tunnel_through_an_update_and_an_install_and_is_removed() {
    use std::process::Stdio;

    use super::update::{archive_of, key, public};

    let h = super::Home::new();
    h.init();
    let data = h.home.path().join("data");
    let folder = data.join(FOLDER);
    let current = data.join("bin").join("brain-current");
    std::fs::create_dir_all(&current).unwrap();
    let installed = current.join("brain.exe");
    std::fs::copy(super::built(), &installed).unwrap();
    let tools = tempfile::tempdir().unwrap();
    let argv = tools.path().join("argv");
    // Stays up, as tunnel-client does, until its group is ended.
    std::fs::write(
        tools.path().join("tunnel-client.cmd"),
        format!(
            "@echo off\r\n>>\"{}\" echo %*\r\n:loop\r\nping -n 30 127.0.0.1 >nul\r\ngoto loop\r\n",
            argv.display()
        ),
    )
    .unwrap();
    let path = std::env::join_paths(
        std::iter::once(tools.path().to_path_buf())
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let hex: String = public(&key(7)).iter().map(|b| format!("{b:02x}")).collect();
    let brain = |exe: &Path| {
        let mut c = super::confined(exe, h.user.path());
        c.env("BRAIN_HOME", h.home.path())
            .env_remove("BRAIN_SCHTASKS")
            .env("PATH", &path)
            .env("BRAIN_TEST_RELEASE_KEY", &hex);
        c
    };
    let task = task_name(&folder, true);
    // Whatever happens, the runner is left with no task and no stand-in running.
    struct Cleanup(String, PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::process::Command::new(task::system_scheduler())
                .args(["/Delete", "/TN", &self.0, "/F"])
                .output();
            let _ = process::end_group(&group_name(&self.1), Duration::from_secs(10));
        }
    }
    let _cleanup = Cleanup(task.clone(), folder.clone());
    let key_text = a_key();

    let mut child = brain(&installed)
        .args(["connect", "chatgpt"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(format!("Business\n{ID}\n{key_text}\n").as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    let said = String::from_utf8_lossy(&out.stdout).into_owned();
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(out.status.success(), "{said}\n{err}");
    assert!(
        said.trim_end().ends_with("The tunnel is running."),
        "{said}"
    );
    assert!(!said.contains(&key_text) && !err.contains(&key_text));

    let ps = |script: &str| {
        let out = std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", script])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    let shown = ps(&format!(
        "$t = Get-ScheduledTask -TaskName '{task}'; $a = $t.Actions[0]; \
         $a.Execute; $a.Arguments; $t.Principal.LogonType; $t.Principal.RunLevel; \
         $t.Principal.UserId; $t.Settings.RestartCount; $t.Settings.ExecutionTimeLimit; \
         ($t.Triggers | ForEach-Object {{ $_.CimClass.CimClassName }}) -join ','; \
         [Security.Principal.WindowsIdentity]::GetCurrent().User.Value; \
         [Environment]::UserName"
    ));
    let lines: Vec<&str> = shown.lines().map(str::trim).collect();
    assert_eq!(lines[0], installed.display().to_string(), "{shown}");
    assert_eq!(
        lines[1],
        format!(
            "chatgpt-tunnel {}",
            task::quote(&folder.display().to_string())
        ),
        "{shown}"
    );
    assert_eq!(lines[2], "Interactive", "{shown}");
    assert_eq!(lines[3], "Limited", "{shown}");
    // Task Scheduler shows the principal by its account name.
    assert!(lines[4].ends_with(lines[9]), "{shown}");
    assert_eq!(lines[5], task::RESTARTS.to_string(), "{shown}");
    assert_eq!(lines[6], "PT0S", "{shown}");
    assert_eq!(lines[7], "MSFT_TaskLogonTrigger", "{shown}");
    assert!(!shown.contains(&key_text));

    // The key is in a file only this user can read, and in no command line.
    let rules = ps(&format!(
        "$acl = Get-Acl -LiteralPath '{}'; $r = @($acl.GetAccessRules($true, $true, \
         [Security.Principal.SecurityIdentifier])); $r.Count; $r[0].IdentityReference.Value; \
         $acl.AreAccessRulesProtected",
        folder.join(KEY).display()
    ));
    let me = lines[8];
    assert_eq!(
        rules.lines().map(str::trim).collect::<Vec<_>>(),
        ["1", me, "True"],
        "{rules}"
    );
    let started = || {
        std::fs::read_to_string(&argv)
            .unwrap_or_default()
            .lines()
            .count()
    };
    let args = std::fs::read_to_string(&argv).unwrap();
    assert!(
        args.contains(&format!("file:{}", folder.join(KEY).display())),
        "{args}"
    );
    assert!(!args.contains(&key_text));
    let status = h.run(&["status"]);
    assert!(status.contains("the ChatGPT tunnel is running"), "{status}");
    assert!(!status.contains(&key_text));

    let running_again = |after: usize| {
        let until = Instant::now() + Duration::from_secs(90);
        while Instant::now() < until {
            if started() > after
                && status_line(&folder).as_deref() == Some("the ChatGPT tunnel is running")
            {
                return true;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        false
    };

    // `brain update` over the running task: the install is replaced, and the task runs again.
    let releases = tempfile::tempdir().unwrap();
    let exe = std::fs::read(super::built()).unwrap();
    archive_of(releases.path(), "99.0.0", &[key(7)], &exe, b"runtime");
    std::fs::write(current.join("old-marker"), "old").unwrap();
    let before = started();
    let out = brain(&super::built())
        .args(["update", "--from-dir"])
        .arg(releases.path())
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");
    assert!(err.contains("Stopping the ChatGPT tunnel"), "{err}");
    assert!(
        !current.join("old-marker").exists(),
        "the install was not replaced"
    );
    assert!(installed.is_file());
    assert!(
        running_again(before),
        "the task did not run again after the update"
    );

    // `install.ps1` over the running task, as a person reinstalls.
    let serve = tempfile::tempdir().unwrap();
    let name = archive_of(serve.path(), "99.0.1", &[key(7)], &exe, b"runtime");
    let sum: String = Sha256::digest(std::fs::read(&name).unwrap())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    std::fs::write(
        serve.path().join("SHA256SUMS"),
        format!("{sum}  {}\n", name.file_name().unwrap().to_string_lossy()),
    )
    .unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/install.ps1");
    let asked = tools.path().join("asked");
    let connected = tools.path().join("connected");
    // Runs install.ps1 from `serve`, with `stubs` defined over its own functions.
    let install = |stubs: &str| {
        let wrapper = tools.path().join("install-here.ps1");
        std::fs::write(
            &wrapper,
            format!(
                "$ErrorActionPreference = 'Stop'\r\n\
                 $key = Get-Item 'HKCU:\\Environment'\r\n\
                 $was = $key.GetValue('Path', $null, 'DoNotExpandEnvironmentNames')\r\n\
                 try {{\r\n\
                   . '{script}'\r\n\
                   function Fetch($Url, $Out) {{ Copy-Item (Join-Path '{serve}' (Split-Path $Url -Leaf)) $Out }}\r\n\
                   function Get-Size($Url) {{ 0 }}\r\n\
                   function Read-Host($Prompt) {{ Add-Content -LiteralPath '{asked}' $Prompt; 'yes' }}\r\n\
                   function Connect-ChatGPT($Exe) {{ Set-Content -LiteralPath '{connected}' $Exe; $global:LASTEXITCODE = 0 }}\r\n\
                   {stubs}\r\n\
                   Install-Brain '99.0.1'\r\n\
                 }} finally {{\r\n\
                   if ($null -eq $was) {{ Remove-ItemProperty -Path 'HKCU:\\Environment' -Name Path -ErrorAction SilentlyContinue }}\r\n\
                   else {{ Set-ItemProperty -Path 'HKCU:\\Environment' -Name Path -Type ExpandString -Value $was }}\r\n\
                 }}\r\n",
                script = script.display(),
                serve = serve.path().display(),
                asked = asked.display(),
                connected = connected.display(),
            ),
        )
        .unwrap();
        let out = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(&wrapper)
            .env("BRAIN_HOME", h.home.path())
            .env("BRAIN_TEST_RELEASE_KEY", &hex)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    };
    std::fs::write(current.join("old-marker"), "old").unwrap();
    let before = started();
    // At a console, with ChatGPT already connected: nothing is asked.
    install("function Test-Interactive { $true }");
    assert!(!asked.exists(), "asked about ChatGPT when it was connected");
    assert!(
        !current.join("old-marker").exists(),
        "install.ps1 did not replace the install"
    );
    assert!(
        running_again(before),
        "the task did not run again after install.ps1"
    );

    // `brain uninstall` takes the running task and every file out; `--remove` after it, and
    // `uninstall` again, find nothing.
    for (n, args) in [
        &["uninstall"][..],
        &["connect", "chatgpt", "--remove"],
        &["uninstall"],
    ]
    .into_iter()
    .enumerate()
    {
        let out = brain(&installed).args(args).output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let said = String::from_utf8_lossy(&out.stdout);
        if n == 0 {
            assert!(
                said.contains(&format!("removed the scheduled task \"{task}\"")),
                "{said}"
            );
            assert!(
                said.contains(&format!("removed {}", folder.display())),
                "{said}"
            );
        } else {
            assert!(!said.contains("removed the scheduled task"), "{said}");
        }
    }
    assert!(!folder.exists());
    let gone = std::process::Command::new(task::system_scheduler())
        .args(["/Query", "/TN", &task])
        .output()
        .unwrap();
    assert!(!gone.status.success(), "the task is still registered");
    assert!(!process::group_exists(&group_name(&folder)));
    let after = started();
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(
        started(),
        after,
        "the stand-in started again after the removal"
    );

    // With ChatGPT not connected, install.ps1 asks once at a console and a yes connects it with
    // the brain it installed; with no console it asks nothing.
    install("");
    assert!(!asked.exists(), "asked about ChatGPT with no console");
    assert!(!connected.exists());
    install("function Test-Interactive { $true }");
    let question = std::fs::read_to_string(&asked).unwrap();
    assert_eq!(question.lines().count(), 1, "{question}");
    assert!(
        question.contains("Connect ChatGPT to brain now"),
        "{question}"
    );
    assert_eq!(
        std::fs::read_to_string(&connected).unwrap().trim(),
        installed.display().to_string()
    );
}

/// `brain uninstall` after a setup: the login task, the key, the settings and every file of the
/// tunnel's are gone, it says what it removed, and a second run finds nothing and says so.
#[test]
fn uninstall_takes_out_the_login_task_and_every_file_of_the_tunnel() {
    let h = super::Home::new();
    let tools = tempfile::tempdir().unwrap();
    let scheduler = scheduler_stub(tools.path());
    let folder = h.home.path().join("data").join(FOLDER);
    let client = tools.path().join("tunnel-client");
    let find = move |_: &Path, _: &mut dyn Write| Ok(client.clone());
    let task = task_name(&folder, true);
    let setup = Setup {
        folder: folder.clone(),
        brain: PathBuf::from("/opt/brain/brain"),
        brain_home: Some(h.home.path().to_path_buf()),
        task: task.clone(),
        user: "S-1-5-21-1-2-3-1001".into(),
        scheduler: &scheduler,
        client: &find,
        wait: Duration::from_millis(300),
    };
    // The stand-in scheduler starts nothing, so the setup ends saying the tunnel did not start.
    let _ = set_up(
        &setup,
        &mut Answers::new(&["Business", ID, &a_key()]),
        &mut Vec::new(),
    );
    write_atomic(&folder, Path::new(LOG), b"a log", Privacy::Private).unwrap();
    assert!(folder.join(KEY).exists());
    assert!(scheduler.exists(&task).unwrap());

    let uninstall = || {
        let out = h
            .brain()
            .arg("uninstall")
            .env("BRAIN_SCHTASKS", &scheduler.program)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    };
    let said = uninstall();
    assert!(
        said.contains(&format!("removed the scheduled task \"{task}\"")),
        "{said}"
    );
    assert!(
        said.contains(&format!("removed {}", folder.display())),
        "{said}"
    );
    assert!(said.contains("left as they are"), "{said}");
    assert!(!said.contains(&a_key()));
    // Nothing left: no task, no folder, nothing of the tunnel's in the data folder.
    assert!(!scheduler.exists(&task).unwrap());
    assert!(!folder.exists());
    assert!(calls(tools.path()).contains(&format!("/Delete /TN {task} /F")));
    let said = uninstall();
    assert!(
        said.starts_with("Nothing brain set up to start at login was here"),
        "{said}"
    );
}

/// A computer with no Task Scheduler and nothing set up: uninstall removes nothing and says so.
#[test]
fn uninstall_with_nothing_set_up_removes_nothing() {
    let h = super::Home::new();
    let out = h.brain().arg("uninstall").output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let said = String::from_utf8(out.stdout).unwrap();
    assert!(
        said.starts_with("Nothing brain set up to start at login was here"),
        "{said}"
    );
}
