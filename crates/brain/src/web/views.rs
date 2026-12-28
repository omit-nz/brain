//! The view table and the control endpoint's answers: what the daemon serves, the launch codes it
//! gives over its private channel, and the launch files that carry them to the browser.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use brain_platform::fs::{Privacy, create_dir_user_only, remove, write_atomic};
use serde_json::{Value, json};

use super::session::{Store, random_hex};
use super::{Response, Route};

/// The views, by the path each is served at: a launch code opens one by that path without its
/// `/`. The one list; the status view fills its shell page in task 4.
const VIEWS: &[(&str, &[u8])] = &[("/status", include_bytes!("../../web/status.html"))];

const SESSION_JS: &[u8] = include_bytes!("../../web/session.js");

/// Where launch files are written, in the data folder.
const LAUNCH_DIR: &str = "web";

/// The view table: every view, `session.js`, the route that spends a launch code for a session,
/// and the one that proves the daemon to a live session.
pub fn table(store: &Arc<Store>) -> Vec<Route> {
    let mut routes: Vec<Route> = VIEWS
        .iter()
        .map(|(path, page)| Route::file(path, "text/html; charset=utf-8", page))
        .collect();
    routes.push(Route::file(
        "/session.js",
        "text/javascript; charset=utf-8",
        SESSION_JS,
    ));
    let spender = Arc::clone(store);
    routes.push(Route::launch("/session", move |code| {
        let code = std::str::from_utf8(code).unwrap_or_default().trim();
        match spender.session(code) {
            Some((token, proof)) => Response::ok(
                "application/json",
                json!({ "token": token, "proof": proof })
                    .to_string()
                    .into_bytes(),
            ),
            None => Response::refused(401),
        }
    }));
    routes.push(Route::alive("/alive"));
    routes
}

/// The session check the host is given: a live token's proof.
pub fn sessions(store: &Arc<Store>) -> super::Sessions {
    let store = Arc::clone(store);
    Box::new(move |token| store.check(token))
}

/// Whether views are served, and on which port, or why not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Views {
    On(u16),
    Off(String),
}

/// What the control endpoint answers from: the views, the store their codes go in, and the data
/// folder their launch files are written in.
pub struct Launcher {
    pub views: Views,
    pub store: Arc<Store>,
    pub data: PathBuf,
}

/// The answer to one control message, a JSON object each way.
pub fn answer(message: &[u8], launcher: &Launcher) -> Vec<u8> {
    let asked: Option<Value> = serde_json::from_slice(message).ok();
    let one = asked
        .as_ref()
        .and_then(Value::as_object)
        .filter(|asked| asked.len() == 1)
        .and_then(|asked| asked.iter().next());
    let answer = match one {
        Some((kind, Value::Null)) if kind == "views" => match &launcher.views {
            Views::On(port) => json!({ "port": port }),
            Views::Off(why) => json!({ "off": why }),
        },
        Some((kind, Value::String(id))) if kind == "spent" => {
            json!({ "spent": launcher.store.spent(id) })
        }
        Some((kind, Value::String(view))) if kind == "open" || kind == "code" => {
            launch(launcher, view, kind == "open")
        }
        _ => json!({ "error": "not a message this daemon knows" }),
    };
    answer.to_string().into_bytes()
}

/// A fresh code for `view`: in a launch file with `file`, else given whole, for a terminal.
fn launch(launcher: &Launcher, view: &str, file: bool) -> Value {
    let port = match &launcher.views {
        Views::On(port) => *port,
        Views::Off(why) => return json!({ "off": why }),
    };
    if !VIEWS
        .iter()
        .any(|(path, _)| path.strip_prefix('/') == Some(view))
    {
        return json!({ "unknown": view });
    }
    // The answer names the file, which a path that is not UTF-8 cannot be in JSON.
    if file && launcher.data.to_str().is_none() {
        return json!({ "failed": "the data folder's path is not UTF-8" });
    }
    let code = random_hex(32);
    if !file {
        let id = launcher.store.hold(&code, None);
        return json!({ "port": port, "code": code, "id": id });
    }
    let address = format!("http://127.0.0.1:{port}/{view}#c={code}");
    // The code is held only once its file is written, so an open that fails changes nothing.
    match write_launch_file(&launcher.data, &address) {
        Ok(path) => {
            let id = launcher.store.hold(&code, Some(path.clone()));
            json!({ "port": port, "file": path, "id": id })
        }
        // The views are on: this one open failed, and says where.
        Err(e) => json!({
            "failed": format!(
                "its launch file could not be written in {}: {e}",
                launcher.data.join(LAUNCH_DIR).display()
            )
        }),
    }
}

/// Writes the one line page that sends the browser to `address`, in a file this user's alone from
/// its first byte: the folder is locked to the user first, and the file is made private, never
/// changed to private after.
fn write_launch_file(data: &Path, address: &str) -> io::Result<PathBuf> {
    let dir = data.join(LAUNCH_DIR);
    create_dir_user_only(&dir)?;
    let name = format!("open-{}.html", random_hex(16));
    let page =
        format!("<!doctype html><meta http-equiv=\"refresh\" content=\"0; url={address}\">\n");
    write_atomic(&dir, Path::new(&name), page.as_bytes(), Privacy::Private)?;
    Ok(dir.join(name))
}

/// Whether `name` is a launch file's: `open-`, 32 lowercase hex digits, `.html`.
fn is_launch_name(name: &str) -> bool {
    name.strip_prefix("open-")
        .and_then(|rest| rest.strip_suffix(".html"))
        .is_some_and(|hex| {
            hex.len() == 32
                && hex
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
}

/// Removes the launch files an earlier daemon left, and nothing else: only plain files whose name
/// has a launch file's exact shape, in a launch folder that is no link. Called once the daemon
/// holds `daemon.lock`, so no other daemon's file is taken.
pub fn clear_launch_files(data: &Path) {
    let dir = data.join(LAUNCH_DIR);
    if !std::fs::symlink_metadata(&dir).is_ok_and(|meta| meta.is_dir()) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    for entry in entries.flatten() {
        let plain = entry.file_type().is_ok_and(|kind| kind.is_file());
        if plain && entry.file_name().to_str().is_some_and(is_launch_name) {
            let _ = remove(&entry.path());
        }
    }
}

/// What an answer to `views` says, for the asker.
pub fn read_answer(answer: &[u8]) -> Option<Views> {
    let answer: Value = serde_json::from_slice(answer).ok()?;
    if let Some(port) = answer.get("port").and_then(Value::as_u64) {
        return u16::try_from(port).ok().map(Views::On);
    }
    answer
        .get("off")
        .and_then(Value::as_str)
        .map(|why| Views::Off(why.into()))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use brain_platform::clock::SystemClock;
    use serde_json::Value;

    use super::{Launcher, Views, answer, is_launch_name, read_answer};
    use crate::web::session::Store;

    fn launcher(views: Views, data: &std::path::Path) -> Launcher {
        Launcher {
            views,
            store: Arc::new(Store::new(Arc::new(SystemClock))),
            data: data.to_path_buf(),
        }
    }

    fn ask(launcher: &Launcher, message: &str) -> Value {
        serde_json::from_slice(&answer(message.as_bytes(), launcher)).unwrap()
    }

    #[test]
    fn views_is_answered_and_read_back() {
        let dir = tempfile::tempdir().unwrap();
        for views in [Views::On(4321), Views::Off("no listener".into())] {
            let said = answer(br#"{"views":null}"#, &launcher(views.clone(), dir.path()));
            assert_eq!(read_answer(&said), Some(views));
        }
        let on = launcher(Views::On(1), dir.path());
        for asked in [
            "{}",
            "not json",
            r#"{"views":1,"x":2}"#,
            r#"{"views":1}"#,
            r#"{"open":1}"#,
            r#"{"spent":null}"#,
            r#"{"close":"status"}"#,
        ] {
            assert!(ask(&on, asked).get("error").is_some(), "{asked}");
        }
    }

    #[test]
    fn open_spent_and_code_answer_as_the_spec_says() {
        let dir = tempfile::tempdir().unwrap();
        let on = launcher(Views::On(4321), dir.path());
        let opened = ask(&on, r#"{"open":"status"}"#);
        assert_eq!(opened["port"], 4321);
        let file = opened["file"].as_str().unwrap();
        let page = std::fs::read_to_string(file).unwrap();
        assert!(page.contains("http://127.0.0.1:4321/status#c="), "{page}");
        let id = opened["id"].as_str().unwrap();
        assert_eq!(ask(&on, &format!(r#"{{"spent":"{id}"}}"#))["spent"], false);
        let code = page.split("#c=").nth(1).unwrap().split('"').next().unwrap();
        assert!(on.store.session(code).is_some());
        assert_eq!(ask(&on, &format!(r#"{{"spent":"{id}"}}"#))["spent"], true);
        let fresh = ask(&on, r#"{"code":"status"}"#);
        assert_eq!(fresh["port"], 4321);
        assert_eq!(fresh["code"].as_str().unwrap().len(), 64);
        assert!(fresh.get("file").is_none());
        for kind in ["open", "code"] {
            let unknown = ask(&on, &format!(r#"{{"{kind}":"nowhere"}}"#));
            assert_eq!(unknown["unknown"], "nowhere");
            let off = launcher(Views::Off("no listener".into()), dir.path());
            assert_eq!(
                ask(&off, &format!(r#"{{"{kind}":"status"}}"#))["off"],
                "no listener"
            );
        }
    }

    #[test]
    fn every_view_is_served_where_its_launch_file_points() {
        use std::io::{Read, Write};
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::new(Arc::new(SystemClock)));
        let host = crate::web::serve(
            brain_platform::web::listen().unwrap(),
            super::table(&store),
            super::sessions(&store),
            crate::web::Limits::default(),
        )
        .unwrap();
        let port = host.port();
        let on = Launcher {
            views: Views::On(port),
            store,
            data: dir.path().to_path_buf(),
        };
        for (path, _) in super::VIEWS {
            let view = path.strip_prefix('/').unwrap();
            let opened = ask(&on, &format!(r#"{{"open":"{view}"}}"#));
            let page = std::fs::read_to_string(opened["file"].as_str().unwrap()).unwrap();
            let address = page
                .split("url=")
                .nth(1)
                .unwrap()
                .split('#')
                .next()
                .unwrap();
            let pointed = address
                .strip_prefix(&format!("http://127.0.0.1:{port}"))
                .unwrap();
            let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            write!(
                stream,
                "GET {pointed} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n"
            )
            .unwrap();
            let mut answer = String::new();
            let _ = stream.read_to_string(&mut answer);
            assert!(answer.starts_with("HTTP/1.1 200"), "{view}: {answer}");
        }
    }

    #[test]
    fn a_launch_name_has_one_shape() {
        assert!(is_launch_name(&format!("open-{}.html", "0a".repeat(16))));
        for other in [
            "open-.html".to_string(),
            format!("open-{}.html", "0A".repeat(16)),
            format!("open-{}.htm", "0a".repeat(16)),
            format!("open-{}.html", "0a".repeat(17)),
            format!("xopen-{}.html", "0a".repeat(16)),
            format!("open-{}.html.bak", "0a".repeat(16)),
        ] {
            assert!(!is_launch_name(&other), "{other}");
        }
    }
}
