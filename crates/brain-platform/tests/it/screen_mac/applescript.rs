//! What a Chromium browser says through AppleScript, from stand-in scripts.

use super::*;

#[test]
fn a_chrome_family_address_comes_from_applescript() {
    let dir = tempfile::tempdir().unwrap();
    let args = dir.path().join("args");
    let script = stub(
        dir.path(),
        "osascript",
        &format!(
            "printf '%s\\n' \"$@\" >> '{}'\necho 'https://example.com/a/page'",
            args.display()
        ),
    );
    let chrome = app("com.google.Chrome");
    let mac = FakeMac {
        front: Some(chrome.clone()),
        ..FakeMac::default()
    };
    let mut p = MacProbe::with(mac, Osascript::at(script.clone())).unwrap();
    assert_eq!(
        p.browser_url(&chrome).as_deref(),
        Some("https://example.com/a/page")
    );
    let said = fs::read_to_string(&args).unwrap();
    assert!(
        said.contains("tell application id \"com.google.Chrome\""),
        "{said}"
    );
    assert!(said.contains("URL of active tab of front window"), "{said}");
    // A browser that has just quit is not started again to be asked.
    assert!(
        said.contains("if application id \"com.google.Chrome\" is running then"),
        "{said}"
    );

    // In a debug build the probe runs the stub `BRAIN_OSASCRIPT` names. That a release build
    // ignores it is not run here, since CI tests debug builds: the source scan
    // `new_tool_stubs_are_debug_only` (Task 2a, not on main yet) is to pin it.
    let named = Osascript::from_var(|name| {
        (name == "BRAIN_OSASCRIPT").then(|| script.clone().into_os_string())
    });
    let mac = FakeMac {
        front: Some(chrome.clone()),
        ..FakeMac::default()
    };
    let mut p = MacProbe::with(mac, named).unwrap();
    assert_eq!(
        p.browser_url(&chrome).as_deref(),
        Some("https://example.com/a/page")
    );

    // An address AppleScript cannot give, as when Automation is not allowed, gates the window.
    let refused = stub(dir.path(), "refused", "echo 'not allowed' >&2\nexit 1");
    let mac = FakeMac {
        front: Some(chrome.clone()),
        ..FakeMac::default()
    };
    let mut p = MacProbe::with(mac, Osascript::at(refused)).unwrap();
    assert_eq!(p.browser_url(&chrome), None);

    // AppleScript says `missing value` for a tab with no page: no address, so the window gates.
    let missing = stub(dir.path(), "missing", "echo 'missing value'");
    let mac = FakeMac {
        front: Some(chrome.clone()),
        ..FakeMac::default()
    };
    let mut p = MacProbe::with(mac, Osascript::at(missing)).unwrap();
    assert_eq!(p.browser_url(&chrome), None);

    // Only Chromium browsers are asked; an app that is no browser has no address.
    let writer = app("com.example.Writer");
    let mut p = MacProbe::with(FakeMac::default(), Osascript::at(script)).unwrap();
    assert_eq!(p.browser_url(&writer), None);
}

#[test]
fn a_chrome_family_window_says_whether_it_is_private() {
    let dir = tempfile::tempdir().unwrap();
    let chrome = app("com.google.Chrome");
    for (said, want) in [
        ("incognito", Privacy::Private),
        ("normal", Privacy::Normal),
        ("", Privacy::Unknown),
    ] {
        let script = stub(
            dir.path(),
            &format!("mode-{said}"),
            &format!("echo '{said}'"),
        );
        let mut p = MacProbe::with(FakeMac::default(), Osascript::at(script)).unwrap();
        assert_eq!(p.privacy(&chrome), want, "{said}");
    }
    // A browser with no known signal cannot be told; an app that is none is normal.
    let mut p = probe(FakeMac::default());
    assert_eq!(p.privacy(&app("com.apple.Safari")), Privacy::Unknown);
    assert_eq!(p.privacy(&app("com.example.Writer")), Privacy::Normal);
}

#[test]
fn a_channel_is_asked_by_its_own_id() {
    let dir = tempfile::tempdir().unwrap();
    let args = dir.path().join("args");
    let script = stub(
        dir.path(),
        "osascript",
        &format!("printf '%s\\n' \"$@\" > '{}'", args.display()),
    );
    // Chrome may run beside its channel, so asking Chrome would answer for the wrong window.
    let dev = app("com.google.Chrome.dev");
    let mut p = MacProbe::with(FakeMac::default(), Osascript::at(script)).unwrap();
    let asked = |what: &str| {
        let said = fs::read_to_string(&args).unwrap();
        let ask = format!("tell application id \"com.google.Chrome.dev\" to get {what}");
        assert!(said.contains(&ask), "{said}");
    };
    p.privacy(&dev);
    asked("mode of front window");
    p.browser_url(&dev);
    asked("URL of active tab of front window");
}

#[test]
fn an_ask_sends_exactly_its_one_line() {
    let dir = tempfile::tempdir().unwrap();
    let args = dir.path().join("args");
    let script = stub(
        dir.path(),
        "osascript",
        &format!("printf '%s\\n' \"$@\" > '{}'", args.display()),
    );
    let chrome = app("com.google.Chrome");
    let mut p = MacProbe::with(FakeMac::default(), Osascript::at(script)).unwrap();
    let sent = |what: &str| {
        let line = format!(
            "if application id \"com.google.Chrome\" is running then \
             tell application id \"com.google.Chrome\" to get {what}"
        );
        let said = fs::read_to_string(&args).unwrap();
        assert_eq!(said, format!("-e\n{line}\n"));
    };
    p.privacy(&chrome);
    sent("mode of front window");
    p.browser_url(&chrome);
    sent("URL of active tab of front window");
}

#[test]
fn an_answer_another_instance_could_give_is_none() {
    let dir = tempfile::tempdir().unwrap();
    let other = dir.path().join("other");
    let chrome = app("com.google.Chrome");
    // The other instance runs throughout, ends during the ask, or starts during it; with none,
    // the answers count.
    for (case, before, during, counts) in [
        ("alone", false, ":", true),
        ("throughout", true, ":", false),
        ("ends", true, "rm", false),
        ("starts", false, "touch", false),
    ] {
        let read = |said: &str| {
            let _ = fs::remove_file(&other);
            if before {
                fs::write(&other, "").unwrap();
            }
            let body = format!("{during} '{}'\necho '{said}'", other.display());
            let script = stub(dir.path(), &format!("{case}-{}", said.len()), &body);
            let mac = FakeMac {
                other: Some(other.clone()),
                ..FakeMac::default()
            };
            MacProbe::with(mac, Osascript::at(script)).unwrap()
        };
        let mode = read("normal").privacy(&chrome);
        assert_eq!(mode == Privacy::Normal, counts, "{case}");
        assert_eq!(mode == Privacy::Unknown, !counts, "{case}");
        let address = read("https://example.com/a").browser_url(&chrome);
        assert_eq!(address.is_some(), counts, "{case}");
    }
}

#[test]
fn a_hung_applescript_is_killed_and_gates() {
    let dir = tempfile::tempdir().unwrap();
    let [never, gone] = ["never", "gone"].map(|name| {
        let at = dir.path().join(name);
        let made = std::process::Command::new("mkfifo").arg(&at).status();
        assert!(made.unwrap().success());
        at
    });
    // Nothing is written to it, so what reads it hangs.
    let _open = fs::File::options().read(true).write(true).open(&never);
    // Its end comes once every process holding its other end is gone.
    let ended = std::thread::spawn({
        let gone = gone.clone();
        move || std::io::Read::read_to_end(&mut fs::File::open(gone).unwrap(), &mut Vec::new())
    });
    // A stub that never answers, with a child of its own that must die with it.
    let script = stub(
        dir.path(),
        "osascript",
        &format!(
            "exec 3>'{}'\ncat '{}' &\nwait",
            gone.display(),
            never.display()
        ),
    );
    let chrome = app("com.google.Chrome");
    let mac = FakeMac {
        front: Some(chrome.clone()),
        ..FakeMac::default()
    };
    let mut p = MacProbe::with(mac, Osascript::at(script)).unwrap();
    let started = Instant::now();
    assert_eq!(p.browser_url(&chrome), None);
    let took = started.elapsed();
    assert!(took >= Duration::from_secs(2), "{took:?}");
    assert!(took < Duration::from_secs(5), "{took:?}");

    // The stub and its child both die, or this never returns.
    ended.join().unwrap().unwrap();
}

#[test]
fn a_long_answer_from_applescript_is_read_whole() {
    let dir = tempfile::tempdir().unwrap();
    // More than a pipe holds before its reader takes any.
    let long = stub(
        dir.path(),
        "osascript",
        "printf 'https://example.com/'\nhead -c 200000 /dev/zero | tr '\\0' a\necho",
    );
    let chrome = app("com.google.Chrome");
    let mac = FakeMac {
        front: Some(chrome.clone()),
        ..FakeMac::default()
    };
    let mut p = MacProbe::with(mac, Osascript::at(long)).unwrap();
    let started = Instant::now();
    let address = p.browser_url(&chrome).expect("the whole address");
    assert_eq!(address.len(), "https://example.com/".len() + 200_000);
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[test]
fn an_answer_past_the_cap_is_no_address() {
    let dir = tempfile::tempdir().unwrap();
    // Past the 4 MB brain reads of an answer.
    let long = stub(
        dir.path(),
        "osascript",
        "printf 'https://example.com/'\nhead -c 5000000 /dev/zero | tr '\\0' a\necho",
    );
    let chrome = app("com.google.Chrome");
    let mac = FakeMac {
        front: Some(chrome.clone()),
        ..FakeMac::default()
    };
    let mut p = MacProbe::with(mac, Osascript::at(long)).unwrap();
    let address = p.browser_url(&chrome).map(|a| a.len());
    assert_eq!(address, None, "an address this many bytes long");
}

#[test]
fn an_answer_one_byte_past_the_cap_is_no_address() {
    let dir = tempfile::tempdir().unwrap();
    // One byte past the 4 MB brain reads of an answer, from a script that then exits well.
    let cap = 4 << 20;
    let rest = cap + 1 - "https://example.com/".len();
    let long = stub(
        dir.path(),
        "osascript",
        &format!("printf 'https://example.com/'\nhead -c {rest} /dev/zero | tr '\\0' a\nexit 0"),
    );
    let chrome = app("com.google.Chrome");
    let mac = FakeMac {
        front: Some(chrome.clone()),
        ..FakeMac::default()
    };
    let mut p = MacProbe::with(mac, Osascript::at(long)).unwrap();
    let address = p.browser_url(&chrome).map(|a| a.len());
    assert_eq!(address, None, "an address this many bytes long");
}
