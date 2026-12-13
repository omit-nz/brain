//! The Claude Code plugin: a marketplace folder brain writes into its own data folder, holding
//! hooks that each make one `brain hook <point>` call. Claude Code reads the folder where it is,
//! so an update only has to rewrite it.

use std::path::{Path, PathBuf};

use anyhow::Context;
use brain_platform::dirs::Dirs;
use brain_platform::fs::{Privacy, create_dir_private, write_atomic};

use crate::connect;

const FOLDER: &str = "claude-plugin";

/// Each file's template and where it goes in the folder.
const FILES: [(&str, &str); 10] = [
    (
        ".claude-plugin/marketplace.json",
        include_str!("../../../plugin/marketplace.json"),
    ),
    (
        "brain/.claude-plugin/plugin.json",
        include_str!("../../../plugin/plugin.json"),
    ),
    (
        "brain/hooks/hooks.json",
        include_str!("../../../plugin/hooks.json"),
    ),
    (
        "brain/monitors/monitors.json",
        include_str!("../../../plugin/monitors.json"),
    ),
    (
        "brain/skills/brain/SKILL.md",
        include_str!("../../../plugin/SKILL.md"),
    ),
    (
        "brain/commands/setup.md",
        include_str!("../../../plugin/setup.md"),
    ),
    // One tutorial under its three names: the plugin has no alias to lean on.
    (
        "brain/commands/tutorial.md",
        include_str!("../../../plugin/tutorial.md"),
    ),
    (
        "brain/commands/walkthrough.md",
        include_str!("../../../plugin/tutorial.md"),
    ),
    (
        "brain/commands/guide.md",
        include_str!("../../../plugin/tutorial.md"),
    ),
    (
        "brain/commands/help.md",
        include_str!("../../../plugin/help.md"),
    ),
];

/// `exe` as a hook command can name it.
pub fn quotable(exe: &Path) -> anyhow::Result<&str> {
    let path = exe.to_str().context("brain's path is not UTF-8")?;
    // The hook command quotes the path for a shell, which a single quote would end.
    anyhow::ensure!(
        !path.contains('\''),
        "{path} holds a single quote, which a hook command cannot carry"
    );
    Ok(path)
}

/// Writes the plugin whose hooks call `exe`, and returns the marketplace folder.
pub fn write(dirs: &Dirs, exe: &Path) -> anyhow::Result<PathBuf> {
    let path = quotable(exe)?;
    let quoted = serde_json::to_string(path)?;
    let inside_json = &quoted[1..quoted.len() - 1];
    // A plugin may be written before anything else of brain's is.
    create_dir_private(&dirs.data)?;
    for (rel, template) in FILES {
        // A `.json` file takes the path as a string inside it; any other as it is.
        let exe = if rel.ends_with(".json") {
            inside_json
        } else {
            path
        };
        let text = template
            .replace("{{brain}}", exe)
            .replace("{{version}}", env!("CARGO_PKG_VERSION"));
        let rel = Path::new(FOLDER).join(rel);
        write_atomic(&dirs.data, &rel, text.as_bytes(), Privacy::Normal)
            .with_context(|| format!("writing {}", rel.display()))?;
    }
    Ok(dirs.data.join(FOLDER))
}

/// Whether `brain connect claude-code` has written the plugin.
pub fn written(dirs: &Dirs) -> bool {
    dirs.data.join(FOLDER).is_dir()
}

/// Whether Antigravity has brain's hooks installed and not switched off, for the home this
/// process runs in.
pub fn installed_antigravity() -> bool {
    std::env::home_dir().is_some_and(|home| installed_antigravity_in(&home))
}

pub fn installed_antigravity_in(home: &Path) -> bool {
    let config = home.join(".gemini/config");
    let off = std::fs::read(config.join("config.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .is_some_and(|c| c["plugins"]["brain"]["enabled"] == false);
    config.join("plugins/brain/hooks.json").is_file() && !off
}

/// Brings a plugin written before up to this release. Writes nothing where none was written.
pub fn refresh(dirs: &Dirs) -> anyhow::Result<()> {
    if written(dirs) {
        write(dirs, &connect::installed(dirs)?)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_file_names_the_exe_as_it_is() {
        let home = tempfile::tempdir().unwrap();
        let folder = write(&Dirs::from_home(home.path()), Path::new("/a\\b/brain")).unwrap();
        let read = |rel: &str| std::fs::read_to_string(folder.join(rel)).unwrap();
        let setup = read("brain/commands/setup.md");
        assert!(setup.contains(r"'/a\b/brain' setup"), "{setup}");
        let hooks: serde_json::Value =
            serde_json::from_str(&read("brain/hooks/hooks.json")).unwrap();
        let command = hooks["hooks"]["SessionStart"][0]["hooks"][0]["command"]
            .as_str()
            .unwrap();
        assert!(command.contains(r"'/a\b/brain'"), "{command}");
    }
}
