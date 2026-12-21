use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use brain_hours::Directory;
use brain_index::files;
use brain_platform::dirs::Dirs;
use brain_platform::fs::Lock;
use brain_platform::screen::{FakeProbe, Frontmost, Privacy, Probe};
use brain_screen::{Capturer, KEEP_SECS, Keys, Store};
use zeroize::Zeroizing;

use super::Job;

const NOW: i64 = 2_000_000_000;

/// A key a test keeps itself.
struct TestKey;

impl Keys for TestKey {
    fn load(&self) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        Ok(Some(Zeroizing::new(vec![3; 32])))
    }
}

/// A key the system's store refuses, as it can after an update.
struct Refused;

impl Keys for Refused {
    fn load(&self) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
        Err(io::Error::other("the item was refused"))
    }
}

fn directory() -> anyhow::Result<Directory> {
    Ok(Directory::default())
}

/// A brain home whose screen record is on, as the person's yes leaves it.
fn on() -> (tempfile::TempDir, Dirs) {
    let dir = tempfile::tempdir().unwrap();
    let dirs = Dirs::from_home(dir.path());
    Store::open(&dirs, &TestKey)
        .unwrap()
        .set_enabled(true)
        .unwrap();
    (dir, dirs)
}

fn tray(dirs: &Dirs) -> Lock {
    Lock::try_acquire(&dirs.data.join(files::TRAY_LOCK))
        .unwrap()
        .unwrap()
}

fn segments(dirs: &Dirs) -> i64 {
    let conn = brain_index::db::open_read_only(&dirs.data.join(files::SCREEN))
        .unwrap()
        .unwrap();
    conn.query_row("SELECT count(*) FROM screen_segments", [], |r| r.get(0))
        .unwrap()
}

fn app() -> Frontmost {
    Frontmost {
        bundle_id: "org.example.Notes".into(),
        name: "Notes".into(),
        pid: 7,
    }
}

fn window() -> FakeProbe {
    FakeProbe {
        frontmost: [Some(app()), Some(app())].into(),
        window_id: [Some(1), Some(1)].into(),
        window_title: [Some("Plan".to_string())].into(),
        privacy: [Privacy::Normal].into(),
        web_area: [false].into(),
        ..FakeProbe::default()
    }
}

fn job(dirs: &Dirs, probes: Vec<Box<dyn Probe>>) -> (Job<'_>, Arc<AtomicUsize>) {
    let opened = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&opened);
    let mut probes = probes.into_iter();
    let job = Job::new(
        dirs,
        Box::new(TestKey),
        Box::new(move || {
            count.fetch_add(1, Ordering::SeqCst);
            probes.next().ok_or_else(|| "no probe left".to_string())
        }),
        Box::new(directory),
    );
    (job, opened)
}

/// A probe whose first question never comes back.
struct Stuck;

impl Probe for Stuck {
    fn frontmost(&mut self) -> Option<Frontmost> {
        None
    }
    fn secure_input(&self) -> bool {
        false
    }
    fn idle_secs(&self) -> u64 {
        0
    }
    fn screen_locked(&self) -> bool {
        std::thread::sleep(Duration::from_secs(600));
        false
    }
    fn privacy(&mut self, _: &Frontmost) -> Privacy {
        Privacy::Unknown
    }
    fn web_area(&mut self, _: &Frontmost) -> bool {
        true
    }
    fn window_title(&mut self, _: &Frontmost) -> Option<String> {
        None
    }
    fn browser_url(&mut self, _: &Frontmost) -> Option<String> {
        None
    }
    fn password_present(&mut self, _: &Frontmost) -> bool {
        false
    }
    fn window_id(&mut self, _: &Frontmost) -> Option<u64> {
        None
    }
    fn document(&mut self, _: &Frontmost) -> Option<PathBuf> {
        None
    }
}

#[test]
fn a_stuck_probe_does_not_stop_the_daemon() {
    let (_dir, dirs) = on();
    let _tray = tray(&dirs);
    let (mut job, opened) = job(&dirs, vec![Box::new(Stuck), Box::new(window())]);
    job.timeout = Duration::from_millis(200);
    let started = Instant::now();
    let said = job.sample(NOW).unwrap_err();
    assert!(started.elapsed() < Duration::from_secs(5), "{said}");
    assert!(said.contains("dropped"), "{said}");
    assert_eq!(segments(&dirs), 0);
    // The stuck probe stays with its thread; the next sample opens another and captures.
    job.sample(NOW + 10).unwrap();
    assert_eq!(opened.load(Ordering::SeqCst), 2);
    assert_eq!(segments(&dirs), 1);
}

#[test]
fn the_job_expires_old_segments() {
    let (_dir, dirs) = on();
    let old = NOW - KEEP_SECS - 3_600;
    let mut capturer = Capturer::new(Store::open(&dirs, &TestKey).unwrap());
    let mut tick = |at: i64, tray: bool| {
        let read = capturer.tick(&mut window(), at, tray, &directory());
        read.unwrap()
    };
    tick(old, true);
    tick(old + 10, false);
    tick(NOW - 60, true);
    tick(NOW - 50, false);
    assert_eq!(segments(&dirs), 2);
    let (mut job, _) = job(&dirs, Vec::new());
    job.sample(NOW).unwrap();
    assert_eq!(
        segments(&dirs),
        1,
        "the segment past its keep went, the recent one stayed"
    );
    // Once a day: a sample later the same day does not look again.
    tick(old + 20, true);
    tick(old + 30, false);
    job.sample(NOW + 10).unwrap();
    assert_eq!(segments(&dirs), 2);
}

#[test]
fn an_unreadable_key_keeps_capture_off() {
    let (_dir, dirs) = on();
    let _tray = tray(&dirs);
    let (mut job, opened) = job(&dirs, vec![Box::new(window())]);
    job.keys = Box::new(Refused);
    let said = job.sample(NOW).unwrap_err();
    assert!(said.contains("key cannot be read"), "{said}");
    assert!(said.contains("the item was refused"), "{said}");
    assert_eq!(segments(&dirs), 0);
    assert_eq!(opened.load(Ordering::SeqCst), 0, "no probe is opened");
}
