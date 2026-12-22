//! Signed releases: finding, checking and installing the next one.
//!
//! A release archive is `brain-<version>-<target>.tar.gz` holding one folder, `brain-<version>/`,
//! with the binary and `lib/` beside it. The folder replaces the install's `brain-current` folder
//! whole, so the binary and the runtime library it loads always come from one release. Nothing is
//! replaced until the archive's zipsign signature checks against a key this build was shipped with
//! and, on macOS, the binary and the library inside it are signed by omit's Apple team.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::env::consts::{ARCH, DLL_PREFIX, DLL_SUFFIX, EXE_SUFFIX, OS};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use brain_platform::fs::Lock;
use jiff::civil::Date;
use self_update::http::HeaderMap;
use self_update::http_client::{HttpClient, HttpResponse};
use self_update::version::{bump_is_compatible, bump_is_greater, cmp_versions};
use self_update::{Release, ReleaseAsset, ReleaseSource};

use crate::status_profile;

mod bundle;

/// The macOS app bundle a release folder may hold.
const BUNDLE: &str = "Brain.app";

/// The protocol a release speaks; it changes when two brains of different releases can no longer
/// work together, never with an ordinary version bump.
pub const PROTOCOL: u32 = 1;

const RELEASE_KEY: [u8; 32] = *include_bytes!("keys/release.pub");

/// omit's Apple Developer team, whose Developer ID signs every macOS release.
const TEAM_ID: &str = include_str!("keys/team_id").trim_ascii();

/// brain's code signing identifier, fixed so macOS's privacy grants to brain survive updates, and
/// so no other program signed by the team passes as brain.
const IDENTIFIER: &str = "nz.omit.brain";

/// A release archive is tens of megabytes; five minutes is under 1 Mbit/s for it.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);

/// The release listing is a few kilobytes.
const LIST_TIMEOUT: Duration = Duration::from_secs(30);

/// Held beside `brain-current` (never inside it: the swap renames that folder) for a whole
/// install, so the daemon's own update and a `brain update` run by hand never swap at once.
const UPDATE_LOCK: &str = "update.lock";

/// The target triple this machine's releases are built for.
pub fn host_target() -> anyhow::Result<&'static str> {
    match (ARCH, OS) {
        ("aarch64", "macos") => Ok("aarch64-apple-darwin"),
        ("x86_64", "linux") => Ok("x86_64-unknown-linux-gnu"),
        ("x86_64", "windows") => Ok("x86_64-pc-windows-msvc"),
        _ => anyhow::bail!("brain publishes no release for {ARCH} {OS}"),
    }
}

/// The install: one release folder, replaced whole by each update.
pub fn install_dir(bin: &Path) -> PathBuf {
    bin.join("brain-current")
}

/// The installed brain: the app bundle's binary when the install holds one, else the one at its
/// root. Every path brain writes or runs for itself comes from here.
pub fn program(bin: &Path) -> PathBuf {
    installed_binary(bin, exe_name())
}

/// `program`, or the root brain where the bundle's profile has lapsed by `today`: the brain that
/// can start.
pub fn startable(bin: &Path, today: Date) -> PathBuf {
    let install = install_dir(bin);
    if status_profile::lapsed(&install, today) {
        install.join(exe_name())
    } else {
        program(bin)
    }
}

/// The installed tray, beside `program`.
pub fn tray_program(bin: &Path) -> PathBuf {
    installed_binary(bin, format!("brain-tray{EXE_SUFFIX}"))
}

fn installed_binary(bin: &Path, name: String) -> PathBuf {
    let install = install_dir(bin);
    let bundle = install.join(BUNDLE);
    if bundle.is_dir() {
        bundle.join("Contents/MacOS").join(name)
    } else {
        install.join(name)
    }
}

/// Whether this process runs the brain inside `install`. Both paths are canonicalized, so a link
/// into the install (install.sh's `~/.local/bin/brain`) counts; a path that cannot be resolved
/// does not.
pub fn runs_from(install: &Path) -> bool {
    std::env::current_exe()
        .and_then(|exe| exe.canonicalize())
        .ok()
        .zip(install.canonicalize().ok())
        .is_some_and(|(exe, install)| exe.starts_with(install))
}

/// The app bundle's brain, when this process is the root brain of the install beside it. Only the
/// bundle's may read the keychain, and a login item or a command link made before the bundle, or
/// by the package, names the root one. None where the bundle cannot start.
pub fn bundle_beside(bin: &Path, today: Date) -> Option<PathBuf> {
    let root = install_dir(bin).join(exe_name());
    let program = startable(bin, today);
    if program == root {
        return None;
    }
    let real = |path: &Path| path.canonicalize().ok();
    let this = std::env::current_exe().ok().and_then(|exe| real(&exe))?;
    // A bundle whose brain is this same file has nothing to hand over to.
    (Some(&this) == real(&root).as_ref() && real(&program).is_some_and(|p| p != this))
        .then_some(program)
}

/// The binary's file name inside a release folder.
pub fn exe_name() -> String {
    format!("brain{EXE_SUFFIX}")
}

/// The ONNX Runtime library's file name inside a release folder's `lib/`.
pub fn runtime_name() -> String {
    format!("{DLL_PREFIX}onnxruntime{DLL_SUFFIX}")
}

/// What a release must carry before it is installed: a zipsign signature by one of `keys`, and,
/// when `code` is set, code signatures on its binary and runtime library meeting those code
/// requirements (`codesign -R`).
pub struct Trust {
    pub keys: Vec<[u8; 32]>,
    pub code: Option<Code>,
}

/// The code requirement each file of a release must meet.
#[derive(Clone)]
pub struct Code {
    pub brain: String,
    pub runtime: String,
    /// The two files of code an app bundle holds beside `brain`.
    pub tray: String,
    pub library: String,
}

/// The trust this build checks releases against: the shipped trust, or a test's key alone.
pub fn release_trust() -> Trust {
    match test_key() {
        Some(key) => Trust {
            keys: vec![key],
            code: None,
        },
        None => shipped_trust(),
    }
}

/// The trust this build was shipped with. The committed key placeholder (all zero bytes) ships no
/// key, so a build made before the release key existed can check nothing and installs nothing. On
/// macOS a release is also signed with omit's Developer ID, so holding the release key alone
/// cannot put code on a Mac.
pub fn shipped_trust() -> Trust {
    Trust {
        keys: if RELEASE_KEY == [0; 32] {
            Vec::new()
        } else {
            vec![RELEASE_KEY]
        },
        code: brain_platform::codesign::CHECKS_RELEASES.then(|| {
            let team = brain_platform::codesign::developer_id(TEAM_ID);
            let named = |id: &str| format!(r#"identifier "{id}" and {team}"#);
            Code {
                brain: named(IDENTIFIER),
                tray: named(&format!("{IDENTIFIER}.tray")),
                library: named(&format!("{IDENTIFIER}.runtime")),
                runtime: team,
            }
        }),
    }
}

/// The key a test signs its releases with, in hex in `BRAIN_TEST_RELEASE_KEY`, so the commands
/// that install can be tested whole; release builds never read it. A test release is checked
/// against that key alone: no test can sign with omit's Developer ID.
fn test_key() -> Option<[u8; 32]> {
    if !cfg!(debug_assertions) {
        return None;
    }
    let hex = std::env::var("BRAIN_TEST_RELEASE_KEY").ok()?;
    let bytes: Vec<u8> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok())
        .collect::<Option<_>>()?;
    bytes.try_into().ok()
}

/// self_update skips the signature check when it is given no key, so an empty key list stops
/// here instead.
fn require(keys: &[[u8; 32]]) -> anyhow::Result<()> {
    anyhow::ensure!(
        !keys.is_empty(),
        "this build has no release key, so it cannot check a release"
    );
    Ok(())
}

/// Checks `archive`'s signature, with its file name as the signing context.
pub fn verify(archive: &Path, keys: &[[u8; 32]]) -> anyhow::Result<()> {
    require(keys)?;
    self_update::verify_signature(archive, keys)
        .with_context(|| format!("{} is not signed by a brain release key", archive.display()))
}

/// The release an update from `version` would install, if there is one to install.
pub fn check(source: impl Source, version: &str) -> anyhow::Result<Option<String>> {
    let nothing = Trust {
        keys: Vec::new(),
        code: None,
    };
    let newer = configure(source, &nothing, Path::new("."), version)?.is_update_available()?;
    Ok(newer.map(|r| r.version().to_string()))
}

/// The version installed over `current`, when a newer one was out.
pub fn newer<S: Source>(
    source: impl Fn() -> S,
    trust: &Trust,
    current: &Path,
    version: &str,
) -> anyhow::Result<Option<String>> {
    // A build that can check nothing says so before it asks anyone anything.
    require(&trust.keys)?;
    if check(source(), version)?.is_none() {
        return Ok(None);
    }
    let v = run(source(), trust, current, version)?;
    Ok((v != version).then_some(v))
}

/// Installs the release `check` names over `current`, the install's `brain-current`
/// folder, once it meets `trust`. Returns the version now installed.
pub fn run(
    source: impl Source,
    trust: &Trust,
    current: &Path,
    version: &str,
) -> anyhow::Result<String> {
    require(&trust.keys)?;
    let install = current
        .parent()
        .context("the install folder has no parent")?;
    let lock = install.join(UPDATE_LOCK);
    let held = Lock::try_acquire(&lock).with_context(|| format!("locking {}", lock.display()))?;
    let _lock = match held {
        Some(held) => held,
        None => {
            eprintln!("Waiting for another update to finish...");
            Lock::acquire(&lock).context("waiting for another update")?
        }
    };
    // Said once the lock is held, so a wait is never called a download.
    eprintln!("Downloading the newer release and checking it...");
    let status = configure(source, trust, current, version)?.update()?;
    Ok(status.version().to_string())
}

/// Whether the binary and the runtime library in the release folder `release`, unpacked and not
/// yet installed, and the app bundle when there is one, are signed as `code` asks. Each must be a
/// plain file along a path of plain folders: codesign follows a link, but the swap installs the
/// link itself.
fn meets(release: &Path, code: &Code) -> self_update::errors::Result<()> {
    let plain = |inside: &Path| {
        std::fs::symlink_metadata(release.join(inside)).is_ok_and(|m| !m.file_type().is_symlink())
    };
    for (inside, requirement) in [
        (PathBuf::from(exe_name()), &code.brain),
        (Path::new("lib").join(runtime_name()), &code.runtime),
    ] {
        let file = release.join(&inside);
        if !inside
            .ancestors()
            .filter(|p| !p.as_os_str().is_empty())
            .all(plain)
        {
            return Err(self_update::errors::Error::verification_rejected(format!(
                "{} is not a plain file in the release",
                file.display()
            )));
        }
        signed(&file, requirement)?;
    }
    for (file, requirement) in bundle::signed(release, code, &exe_name(), &runtime_name())
        .map_err(self_update::errors::Error::verification_rejected)?
    {
        signed(&file, requirement)?;
    }
    Ok(())
}

fn signed(file: &Path, requirement: &str) -> self_update::errors::Result<()> {
    brain_platform::codesign::check(file, requirement).map_err(|why| {
        self_update::errors::Error::verification_rejected(format!(
            "{} does not carry brain's Developer ID signature (team {TEAM_ID}): {why}",
            file.display()
        ))
    })
}

fn configure(
    source: impl Source,
    trust: &Trust,
    current: &Path,
    version: &str,
) -> anyhow::Result<self_update::backends::custom::Update> {
    let mut b = self_update::backends::custom::Update::configure();
    if let Some(client) = source.client() {
        b.http_client(client);
    }
    if let Some(code) = trust.code.clone() {
        b.verify_binary(move |release| meets(release, &code));
    }
    b.timeout(source.timeout());
    Ok(b.source(Offered {
        source,
        version: version.to_string(),
    })
    .bin_name("brain")
    .target(host_target()?)
    .current_version(version)
    .bundle_path_in_archive("brain-{{ version }}")
    .bundle_install_path(current)
    .verifying_keys(trust.keys.clone())
    .no_confirm(true)
    .show_output(false)
    // Drawn on a terminal's stderr only, so a daemon's log holds none of it.
    .show_download_progress(true)
    .build()?)
}

/// The one release of `source` an update from `version` takes: the newest that does not break
/// with it, else the newest of all. Checking and installing both see this list, so a check never
/// names a release an update would pass over.
struct Offered<S> {
    source: S,
    version: String,
}

impl<S: ReleaseSource> ReleaseSource for Offered<S> {
    fn get_releases(&self) -> self_update::errors::Result<Vec<Release>> {
        let from = &self.version;
        let compatible = |r: &Release| bump_is_compatible(from, r.version()).unwrap_or(false);
        // Backwards for `min_by`, which keeps the first listed of two equal releases.
        let taken = self
            .source
            .get_releases()?
            .into_iter()
            .filter(|r| bump_is_greater(from, r.version()).unwrap_or(false))
            .min_by(|a, b| {
                compatible(b)
                    .cmp(&compatible(a))
                    .then_with(|| cmp_versions(b.version(), a.version()).unwrap_or(Ordering::Equal))
            });
        Ok(taken.into_iter().collect())
    }
}

/// Where releases come from, and how their assets are fetched.
pub trait Source: ReleaseSource + 'static {
    /// The transport for this source's asset URLs; self_update's own HTTPS client when `None`.
    fn client(&self) -> Option<Arc<dyn HttpClient>> {
        None
    }

    /// The most one download may take, body included.
    fn timeout(&self) -> Duration {
        DOWNLOAD_TIMEOUT
    }
}

/// brain's releases on GitHub.
#[derive(Clone)]
pub struct GitHub;

impl Source for GitHub {}

/// A folder of release archives, named as a release names them, for tests and for installing
/// without the network. Its archives pass the same signature check as GitHub's.
#[derive(Clone)]
pub struct LocalDir(pub PathBuf);

const LOCAL: &str = "local:";

impl ReleaseSource for LocalDir {
    fn get_releases(&self) -> self_update::errors::Result<Vec<Release>> {
        let mut by_version: BTreeMap<String, Vec<ReleaseAsset>> = BTreeMap::new();
        for entry in std::fs::read_dir(&self.0)? {
            let path = entry?.path();
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let version = name
                .strip_prefix("brain-")
                .and_then(|n| n.strip_suffix(".tar.gz"))
                .and_then(|n| n.split_once('-'))
                .map(|(v, _target)| v.to_string());
            if let Some(v) = version {
                let url = format!("{LOCAL}{}", path.display());
                by_version
                    .entry(v)
                    .or_default()
                    .push(ReleaseAsset::new(&*name, &url));
            }
        }
        by_version
            .into_iter()
            .map(|(v, assets)| {
                Release::builder()
                    .name(format!("v{v}"))
                    .version(v)
                    .assets(assets)
                    .build()
            })
            .collect()
    }
}

impl Source for LocalDir {
    fn client(&self) -> Option<Arc<dyn HttpClient>> {
        Some(Arc::new(Files))
    }
}

/// Reads `local:` URLs from disk; it fetches nothing else.
struct Files;

struct FileBody(std::fs::File, HeaderMap);

impl HttpResponse for FileBody {
    fn headers(&self) -> &HeaderMap {
        &self.1
    }

    fn body(self: Box<Self>) -> Box<dyn std::io::Read> {
        Box::new(self.0)
    }
}

impl HttpClient for Files {
    fn get(
        &self,
        url: &str,
        _headers: &HeaderMap,
        _timeout: Option<std::time::Duration>,
    ) -> self_update::errors::Result<Box<dyn HttpResponse>> {
        let path = url.strip_prefix(LOCAL).ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("{url} is not a local release"),
            )
        })?;
        Ok(Box::new(FileBody(
            std::fs::File::open(path)?,
            HeaderMap::new(),
        )))
    }
}

impl ReleaseSource for GitHub {
    fn get_releases(&self) -> self_update::errors::Result<Vec<Release>> {
        self_update::backends::github::ReleaseList::configure()
            .repo_owner("omit-nz")
            .repo_name("brain")
            .timeout(LIST_TIMEOUT)
            .build()?
            .fetch()
            .map(|r| r.into_vec())
    }
}
