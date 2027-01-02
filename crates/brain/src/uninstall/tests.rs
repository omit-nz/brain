use std::cell::Cell;

use super::feed::forget_key;
use super::*;
use crate::zernio::{Key, Secrets};

struct Kept(Cell<bool>);

impl Secrets for Kept {
    fn store(&self, _: &Key) -> std::io::Result<()> {
        Ok(())
    }
    fn load(&self) -> std::io::Result<Option<Key>> {
        Ok(self.0.get().then(|| Key::parse("k").unwrap()))
    }
    fn forget(&self) -> std::io::Result<bool> {
        Ok(self.0.replace(false))
    }
}

/// A store that forgets nothing; with `true` it can still be read, and holds a key.
struct Stuck(bool);

impl Secrets for Stuck {
    fn store(&self, _: &Key) -> std::io::Result<()> {
        Ok(())
    }
    fn load(&self) -> std::io::Result<Option<Key>> {
        if self.0 {
            return Ok(Some(Key::parse("k").unwrap()));
        }
        Err(std::io::Error::other("locked"))
    }
    fn forget(&self) -> std::io::Result<bool> {
        Err(std::io::Error::other("locked"))
    }
}

/// A store whose key nothing may read.
struct Unread;

impl Secrets for Unread {
    fn store(&self, _: &Key) -> std::io::Result<()> {
        Ok(())
    }
    fn load(&self) -> std::io::Result<Option<Key>> {
        panic!("the key was read")
    }
    fn forget(&self) -> std::io::Result<bool> {
        Ok(true)
    }
}

fn config(accounts: &[&str]) -> anyhow::Result<Option<Config>> {
    let mut config = Config::new("/notes".into(), "me".into());
    config.feed.zernio.accounts = accounts.iter().map(|a| a.to_string()).collect();
    Ok(Some(config))
}

fn feed(config: anyhow::Result<Option<Config>>, secrets: &dyn Secrets) -> anyhow::Result<()> {
    forget_key(config, secrets, "the item of this brain")
}

#[test]
fn a_connected_feed_has_its_key_forgotten() {
    let kept = Kept(Cell::new(true));
    feed(config(&[]), &kept).unwrap();
    assert!(
        !kept.0.get(),
        "a connect that stopped part way keeps a key and no account"
    );
    kept.0.set(true);
    feed(Ok(None), &kept).unwrap();
    assert!(!kept.0.get(), "a config made again may have had an account");
    kept.0.set(true);
    feed(config(&["one"]), &kept).unwrap();
    assert!(!kept.0.get());
    feed(config(&["one"]), &kept).unwrap();
    kept.0.set(true);
    feed(Err(anyhow::anyhow!("not toml")), &kept).unwrap();
    assert!(
        !kept.0.get(),
        "an unreadable config may have had an account"
    );
}

#[test]
fn a_key_is_forgotten_without_being_read() {
    feed(config(&[]), &Unread).unwrap();
    feed(config(&["one"]), &Unread).unwrap();
}

#[test]
fn a_key_that_cannot_be_forgotten_is_a_failed_step() {
    assert!(feed(config(&[]), &Stuck(true)).is_err());
    assert!(feed(Ok(None), &Stuck(true)).is_err());
    assert!(feed(config(&["one"]), &Stuck(false)).is_err());
    assert!(feed(Err(anyhow::anyhow!("not toml")), &Stuck(false)).is_err());
    // With no account and no key to be seen, a store that fails stops nothing.
    feed(config(&[]), &Stuck(false)).unwrap();
    feed(Ok(None), &Stuck(false)).unwrap();
}

#[test]
fn a_key_that_cannot_be_forgotten_is_named_in_full() {
    let failed = feed(config(&[]), &Stuck(true)).unwrap_err();
    assert!(
        format!("{failed:#}").contains("delete the item of this brain"),
        "{failed:#}"
    );
}

/// The section of docs/install.md on removing brain, up to the next heading of its level.
fn removal_steps() -> &'static str {
    section(
        include_str!("../../../../docs/install.md"),
        "## Removing brain\n",
    )
}

fn section<'a>(text: &'a str, heading: &str) -> &'a str {
    let (_, rest) = text.split_once(heading).unwrap();
    rest.split("\n## ").next().unwrap()
}

#[test]
fn a_section_ends_at_the_next_heading() {
    let text = "## One\na\n## Two\nb\n### Part\nc\n## Three\nd\n";
    assert_eq!(section(text, "## Two\n"), "b\n### Part\nc");
}

#[test]
fn the_removal_steps_say_to_write_the_data_folder_out() {
    let steps = removal_steps();
    assert!(steps.contains("with `$HOME` and never `~`"));
}

/// The guard is the plugin's hook, so it goes however brain does.
#[test]
fn the_removal_steps_say_a_pasted_secret_is_no_longer_stopped() {
    let steps = removal_steps();
    assert!(steps.contains("no longer stops a secret you paste into Claude Code"));
}

/// Each system's own way to the key's account, and every folder `brain connect` writes there.
#[test]
fn the_removal_steps_name_what_each_system_has() {
    let steps = removal_steps();
    let line = |start: &str| steps.lines().find(|line| line.starts_with(start)).unwrap();
    let key = line("- A Zernio key");
    for way in ["shasum -a 256", "sha256sum", "SHA256", "$env:LOCALAPPDATA"] {
        assert!(key.contains(way), "{way}");
    }
    for system in ["- Mac:", "- Linux:", "- Windows:"] {
        for folder in ["`claude-plugin`", "`agy-plugin`"] {
            assert!(line(system).contains(folder), "{system} {folder}");
        }
    }
}

#[test]
fn the_path_line_is_the_one_the_installer_adds() {
    assert!(include_str!("../../../../pkg/scripts/postinstall").contains(PATH_LINES[0]));
}
