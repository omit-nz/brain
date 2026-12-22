//! What one pass of hours reads besides the screen: the person's decisions quoted in rooms, and
//! where they last typed into a session. `brain-hours` reads neither; it is handed them here.

use brain_hours::{Lines, SIGNAL_WINDOW_MS, Signals, client_line, lines};
use brain_index::sessions::Sessions;
use brain_note::Vault;
use jiff::tz::TimeZone;

use crate::room;

/// The lines quoting `me` by first name in any room, with every room's client lines, and how
/// many posts or rooms could not be read. Every post is read: a room's client line may be its
/// oldest. One tagged `no-ai` gives neither line: hours are kept once for whoever asks, so what a
/// model reads of them would say something of the post.
pub fn read(vault: &Vault, me: &str, tz: &TimeZone) -> anyhow::Result<(Lines, usize)> {
    let name = me.split_whitespace().next().unwrap_or_default();
    let mut all = room::all_posts(vault)?;
    all.posts.retain(|(_, post)| !post.no_ai);
    let posts: Vec<_> = all
        .posts
        .iter()
        .map(|(at, post)| (*at, post.room.as_str(), post.body.as_str()))
        .collect();
    let clients = all.posts.iter().filter_map(|(at, post)| {
        let value = client_line(&post.body)?;
        Some((post.room.clone(), at.as_millisecond(), value.to_string()))
    });
    let lines = Lines::new(lines(&posts, name, tz), clients.collect());
    Ok((lines, all.unreadable))
}

/// What `brain_hours::record` asks of each piece's end: the lines at that minute, and where the
/// person last typed. `sessions` is `None` while reading sessions is off or paused.
pub fn signals<'a>(
    lines: &'a Lines,
    sessions: Option<&'a Sessions>,
) -> impl Fn(i64) -> anyhow::Result<Signals> + 'a {
    move |at_ms| {
        let (lines, room_clients) = lines.at(at_ms);
        let typed = match sessions {
            Some(sessions) => sessions.typed_before(at_ms, SIGNAL_WINDOW_MS)?,
            None => None,
        };
        Ok(Signals {
            lines,
            room_clients,
            typed,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use brain_hours::{AppType, Client, Hours, Recorded, Segment, SignKind, Switch, record};
    use brain_index::sessions::{Exchange, Parsed, Taken};
    use brain_platform::dirs::Dirs;
    use brain_platform::fs::create_dir_private;
    use jiff::{Timestamp, Zoned};

    use super::*;
    use crate::sessions;

    fn tz() -> TimeZone {
        TimeZone::get("Pacific/Auckland").unwrap()
    }

    /// A time of day on 7 December 2026 in Auckland.
    fn at(time: &str) -> Timestamp {
        let zoned: Zoned = format!("2026-12-07T{time}[Pacific/Auckland]")
            .parse()
            .unwrap();
        zoned.timestamp()
    }

    /// Hours switched on for Acme, whose project Kiln is kept in the folder `kiln`, and a
    /// terminal in front from 09:10 to 09:14.
    struct Home {
        dir: tempfile::TempDir,
        dirs: Dirs,
        vault: Vault,
        hours: Hours,
    }

    impl Home {
        fn new() -> Home {
            let dir = tempfile::tempdir().unwrap();
            let dirs = Dirs::from_home(&dir.path().join("home"));
            create_dir_private(&dir.path().join("vault")).unwrap();
            create_dir_private(&dir.path().join("kiln")).unwrap();
            let vault = Vault::open(&dir.path().join("vault")).unwrap();
            crate::usage::make(&dirs.data);
            let hours = Hours::open_in(&dirs.data, tz()).unwrap();
            hours.set_switch(Switch::On).unwrap();
            let acme = Client {
                id: "a".into(),
                name: "Acme".into(),
                active: true,
            };
            hours.client_add(&acme).unwrap();
            hours.project_add("kiln", "a", "Kiln").unwrap();
            let folder = dir.path().join("kiln").canonicalize().unwrap();
            let sign = folder.to_string_lossy();
            hours.sign_add("kiln", SignKind::Repo, &sign).unwrap();
            Home {
                dir,
                dirs,
                vault,
                hours,
            }
        }

        fn now(&self) -> Timestamp {
            at("10:30")
        }

        /// Reading sessions switched on.
        fn sessions_on(&self) -> Sessions {
            let mut store = sessions::open(&self.dirs, self.now()).unwrap();
            store.set_switch(brain_index::sessions::Switch::On).unwrap();
            store
        }

        /// The person typed into a session in the Kiln folder at `time`.
        fn typed(&self, time: &str) {
            let mut store = self.sessions_on();
            let folder = self.dir.path().join("kiln").canonicalize().unwrap();
            let said = Exchange {
                uuid: "u1".into(),
                records: vec!["u1".into()],
                session: "s1".into(),
                cwd: Some(folder.to_string_lossy().into_owned()),
                branch: None,
                at: at(time),
                until: at(time),
                agent: false,
                typed: true,
                text: "words".into(),
                title: None,
            };
            let read = Parsed {
                exchanges: vec![said],
                agents: store.settings().unwrap().agents,
                ..Parsed::default()
            };
            let taken = store.take_file(Path::new("a.jsonl"), (1, 1), &read);
            assert!(matches!(taken.unwrap(), Taken::Read { stored: 1, .. }));
        }

        fn post(&self, room: &str, time: &str, text: &str) {
            room::write(
                &self.vault,
                &Default::default(),
                room,
                "manager",
                at(time),
                text,
                None,
                &[],
            )
            .unwrap();
        }

        /// One pass over the terminal segment: what it wrote, and the client its span was
        /// first placed on.
        fn pass(&self) -> (Recorded, Option<String>) {
            let segment = Segment {
                uid: "s1".into(),
                bundle_id: "test.terminal".into(),
                title: "zsh".into(),
                url: String::new(),
                started_at_ms: at("09:10").as_millisecond(),
                ended_at_ms: at("09:14").as_millisecond(),
                private: false,
                app_type: AppType::Terminal,
            };
            let (lines, unreadable) = read(&self.vault, "Ana Example", &tz()).unwrap();
            assert_eq!(unreadable, 0);
            let sessions = sessions::typing(&self.dirs, self.now()).unwrap();
            let signals = signals(&lines, sessions.as_ref());
            let directory = self.hours.directory().unwrap();
            let now_ms = self.now().as_millisecond();
            let wrote = record(&segment, "seg", &directory, &self.hours, now_ms, signals).unwrap();
            let key = format!("seg:s1:{}", segment.started_at_ms);
            (wrote, self.hours.first_client(&key).unwrap())
        }
    }

    const PLACED: Recorded = Recorded {
        pieces: 1,
        placed: 1,
    };
    const UNPLACED: Recorded = Recorded {
        pieces: 1,
        placed: 0,
    };

    #[test]
    fn repo_rule_off_when_sessions_off() {
        let h = Home::new();
        h.typed("09:12");
        let off = brain_index::sessions::Switch::Off;
        h.sessions_on().set_switch(off).unwrap();
        assert_eq!(h.pass(), (UNPLACED, None));
    }

    #[test]
    fn repo_rule_off_when_paused() {
        let h = Home::new();
        h.typed("09:12");
        h.sessions_on().set_paused(true).unwrap();
        assert_eq!(h.pass().0, UNPLACED);
    }

    #[test]
    fn hours_never_records_a_session_choice() {
        let h = Home::new();
        assert_eq!(h.pass().0, UNPLACED);
        let switch = crate::sessions::recorded(&h.dirs)
            .unwrap()
            .and_then(|s| s.switch);
        assert_eq!(switch, None, "hours switched sessions");
    }

    #[test]
    fn late_line_reclassifies_on_next_pass() {
        let h = Home::new();
        assert_eq!(h.pass(), (UNPLACED, None));
        // Quoted seven minutes after it was said, by a full name the first word of which is read.
        h.post(
            "squads",
            "09:20",
            "From the manager, Ana 09:13: the Acme invoice goes out.",
        );
        assert_eq!(h.pass(), (PLACED, Some("a".into())));
    }

    #[test]
    fn a_room_client_line_places_its_lines() {
        let h = Home::new();
        h.post("lane-kiln", "08:00", "client: a");
        h.post("lane-kiln", "09:20", "Ana 09:13: yes, ship it.");
        h.post(
            "lane-other",
            "09:21",
            "Ana 09:20: too late for this segment.",
        );
        assert_eq!(h.pass(), (PLACED, Some("a".into())));
    }

    /// A post tagged `no-ai` places nothing, by its client line or a line it quotes, since what a
    /// model reads of the hours would then say something of it.
    #[test]
    fn a_no_ai_post_places_no_line() {
        let h = Home::new();
        h.post("lane-kiln", "08:00", "client: a\n#no-ai");
        h.post("lane-kiln", "09:20", "Ana 09:13: yes, ship it.");
        assert_eq!(h.pass(), (UNPLACED, None));

        let h = Home::new();
        h.post(
            "squads",
            "09:20",
            "Ana 09:13: the Acme invoice goes out. #no-ai",
        );
        assert_eq!(h.pass(), (UNPLACED, None));
        // The positive control: the same line in an untagged post places it.
        h.post("squads", "09:21", "Ana 09:13: the Acme invoice goes out.");
        assert_eq!(h.pass(), (PLACED, Some("a".into())));
    }

    #[test]
    fn typed_exchange_read_late_reclassifies() {
        let h = Home::new();
        h.sessions_on();
        assert_eq!(h.pass(), (UNPLACED, None));
        h.typed("09:12");
        assert_eq!(h.pass(), (PLACED, Some("a".into())));
    }
}
