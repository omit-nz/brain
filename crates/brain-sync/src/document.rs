//! A note as one Automerge document, so two computers that change it at once keep both changes.
//!
//! The root holds `open`, `close` and `path` (text), `modified` (the file's time, nanoseconds),
//! `front` (a map from each top-level frontmatter key to its lines, written with the clock that
//! wrote them), `order` (a list of those keys) and `body` (text). Frontmatter keys are separate
//! entries so changes to different keys both survive; for one key the later clock wins; a removed
//! key keeps its entry with no lines, so a later change to it is not lost with the removal.

use std::collections::HashSet;

use anyhow::{Context, Result, anyhow};
use automerge::transaction::Transactable;
use automerge::{
    ActorId, AutoCommit, Change, ChangeHash, ObjId, ObjType, ROOT, ReadDoc, ScalarValue, Value,
};
use brain_note::{Blocks, blocks};

/// A document, and the note as it renders.
pub struct NoteDoc {
    doc: AutoCommit,
}

/// What a note renders to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rendered {
    pub text: String,
    pub path: String,
    pub modified_ns: i64,
}

/// One local edit: the change to send (empty when nothing differed), and the heads of exactly the
/// text that was given, which is what the next edit of the same file is measured against.
#[derive(Debug, Clone)]
pub struct Edit {
    pub changes: Vec<u8>,
    pub base: Vec<ChangeHash>,
}

fn cut(text: &str) -> Blocks {
    blocks(text).unwrap_or_else(|| Blocks {
        open: String::new(),
        items: Vec::new(),
        close: String::new(),
        body: text.to_string(),
    })
}

/// A key's lines as stored: the clock as 16 hex digits, a newline, the lines.
fn stored(clock: u64, lines: &str) -> String {
    format!("{clock:016x}\n{lines}")
}

fn unstored(value: &str) -> (&str, &str) {
    value.split_once('\n').unwrap_or((value, ""))
}

impl NoteDoc {
    pub fn create(
        text: &str,
        path: &str,
        modified_ns: i64,
        actor: &[u8],
        clock: u64,
    ) -> Result<NoteDoc> {
        let mut doc = AutoCommit::new().with_actor(ActorId::from(actor));
        let b = cut(text);
        doc.put(ROOT, "open", b.open.as_str())?;
        doc.put(ROOT, "close", b.close.as_str())?;
        doc.put(ROOT, "path", path)?;
        doc.put(ROOT, "modified", modified_ns)?;
        let front = doc.put_object(ROOT, "front", ObjType::Map)?;
        let order = doc.put_object(ROOT, "order", ObjType::List)?;
        for (key, lines) in &b.items {
            doc.put(&front, key.as_str(), stored(clock, lines))?;
            doc.insert(&order, doc.length(&order), key.as_str())?;
        }
        let body = doc.put_object(ROOT, "body", ObjType::Text)?;
        doc.update_text(&body, &b.body)?;
        doc.commit();
        Ok(NoteDoc { doc })
    }

    pub fn load(bytes: &[u8], actor: &[u8]) -> Result<NoteDoc> {
        let doc = AutoCommit::load(bytes)?.with_actor(ActorId::from(actor));
        Ok(NoteDoc { doc })
    }

    pub fn save(&mut self) -> Vec<u8> {
        self.doc.save()
    }

    pub fn heads(&mut self) -> Vec<ChangeHash> {
        self.doc.get_heads()
    }

    /// The change another computer sent. One whose earlier change has not arrived waits inside the
    /// document until it does; `missing` says so.
    pub fn apply(&mut self, change: &[u8]) -> Result<()> {
        let change = Change::from_bytes(change.to_vec()).context("a change that cannot be read")?;
        self.doc.apply_changes([change])?;
        Ok(())
    }

    /// Whether a change is waiting for one that has not arrived.
    pub fn missing(&mut self) -> bool {
        let heads = self.doc.get_heads();
        !self.doc.get_missing_deps(&heads).is_empty()
    }

    fn obj(&self, key: &str) -> Result<ObjId> {
        match self.doc.get(ROOT, key)? {
            Some((Value::Object(_), id)) => Ok(id),
            _ => Err(anyhow!("a note document with no {key}")),
        }
    }

    fn text_of(&self, key: &str) -> String {
        match self.doc.get(ROOT, key) {
            Ok(Some((Value::Scalar(s), _))) => match s.as_ref() {
                ScalarValue::Str(s) => s.to_string(),
                _ => String::new(),
            },
            _ => String::new(),
        }
    }

    /// The winning lines of each key, in order: the value with the greatest clock among those
    /// written without seeing each other. A key listed twice, or with no lines, is not written.
    fn items(&self) -> Result<Vec<(String, String, u64)>> {
        let front = self.obj("front")?;
        let order = self.obj("order")?;
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for i in 0..self.doc.length(&order) {
            let Some((Value::Scalar(k), _)) = self.doc.get(&order, i)? else {
                continue;
            };
            let ScalarValue::Str(key) = k.as_ref() else {
                continue;
            };
            let key = key.to_string();
            if !seen.insert(key.clone()) {
                continue;
            }
            let best = self
                .doc
                .get_all(&front, key.as_str())?
                .into_iter()
                .filter_map(|(v, _)| match v {
                    Value::Scalar(s) => match s.as_ref() {
                        ScalarValue::Str(s) => Some(s.to_string()),
                        _ => None,
                    },
                    _ => None,
                })
                .max_by_key(|v| unstored(v).0.to_string());
            if let Some(v) = best {
                let (clock, lines) = unstored(&v);
                let clock = u64::from_str_radix(clock, 16).unwrap_or(0);
                if !lines.is_empty() {
                    out.push((key, lines.to_string(), clock));
                }
            }
        }
        Ok(out)
    }

    fn blocks(&self) -> Result<Blocks> {
        Ok(Blocks {
            open: self.text_of("open"),
            items: self.items()?.into_iter().map(|(k, l, _)| (k, l)).collect(),
            close: self.text_of("close"),
            body: self.doc.text(self.obj("body")?)?,
        })
    }

    pub fn render(&self) -> Rendered {
        let modified = self
            .doc
            .get_all(ROOT, "modified")
            .map(|all| {
                all.into_iter()
                    .filter_map(|(v, _)| match v {
                        Value::Scalar(s) => match s.as_ref() {
                            ScalarValue::Int(i) => Some(*i),
                            _ => None,
                        },
                        _ => None,
                    })
                    .max()
                    .unwrap_or(0)
            })
            .unwrap_or(0);
        Rendered {
            text: self.blocks().map(|b| b.render()).unwrap_or_default(),
            path: self.text_of("path"),
            modified_ns: modified,
        }
    }

    /// The edit that turns what the document was at `at` into `text`, made at those heads and
    /// merged into the document. `at` is the heads of the bytes the file held when it was last
    /// read or written, so a change that has arrived since, and is not on disk, is kept.
    pub fn edit(
        &mut self,
        at: &[ChangeHash],
        text: &str,
        path: &str,
        modified_ns: i64,
        clock: u64,
    ) -> Result<Edit> {
        self.doc.isolate(at);
        let made = self.edit_isolated(at, text, path, modified_ns, clock);
        self.doc.integrate();
        made
    }

    fn edit_isolated(
        &mut self,
        at: &[ChangeHash],
        text: &str,
        path: &str,
        modified_ns: i64,
        clock: u64,
    ) -> Result<Edit> {
        let now = self.blocks()?;
        let new = cut(text);
        let same_path = self.text_of("path") == path;
        let same_time = self.render().modified_ns == modified_ns;
        if now == new && same_path && same_time {
            return Ok(Edit {
                changes: Vec::new(),
                base: at.to_vec(),
            });
        }
        if now.open != new.open {
            self.doc.put(ROOT, "open", new.open.as_str())?;
        }
        if now.close != new.close {
            self.doc.put(ROOT, "close", new.close.as_str())?;
        }
        if !same_path {
            self.doc.put(ROOT, "path", path)?;
        }
        if !same_time {
            self.doc.put(ROOT, "modified", modified_ns)?;
        }
        let front = self.obj("front")?;
        let order = self.obj("order")?;
        let listed: HashSet<String> = (0..self.doc.length(&order))
            .filter_map(|i| match self.doc.get(&order, i).ok()?? {
                (Value::Scalar(k), _) => match k.as_ref() {
                    ScalarValue::Str(s) => Some(s.to_string()),
                    _ => None,
                },
                _ => None,
            })
            .collect();
        for (key, lines) in &new.items {
            let held = now.items.iter().find(|(k, _)| k == key).map(|(_, l)| l);
            if held != Some(lines) {
                self.doc.put(&front, key.as_str(), stored(clock, lines))?;
            }
            if !listed.contains(key) {
                self.doc
                    .insert(&order, self.doc.length(&order), key.as_str())?;
            }
        }
        for (key, _) in &now.items {
            if !new.items.iter().any(|(k, _)| k == key) {
                self.doc.put(&front, key.as_str(), stored(clock, ""))?;
            }
        }
        if now.body != new.body {
            let body = self.obj("body")?;
            self.doc.update_text(&body, &new.body)?;
        }
        let hash = self
            .doc
            .commit()
            .ok_or_else(|| anyhow!("nothing was changed"))?;
        let change = self
            .doc
            .get_change_by_hash(&hash)
            .ok_or_else(|| anyhow!("the change just made is missing"))?;
        Ok(Edit {
            changes: change.raw_bytes().to_vec(),
            base: vec![hash],
        })
    }

    /// Whether the body at `ours` and at `theirs` each changed one paragraph the body at `base`
    /// held, paragraphs being cut at blank lines.
    pub fn overlap(&self, base: &[ChangeHash], ours: &[ChangeHash], theirs: &[ChangeHash]) -> bool {
        let Ok(body) = self.obj("body") else {
            return false;
        };
        let at = |heads: &[ChangeHash]| self.doc.text_at(&body, heads).unwrap_or_default();
        let paragraphs = |t: &str| -> Vec<String> {
            t.split("\n\n").map(|p| p.trim_end().to_string()).collect()
        };
        let (base, ours, theirs) = (
            paragraphs(&at(base)),
            paragraphs(&at(ours)),
            paragraphs(&at(theirs)),
        );
        base.iter()
            .any(|p| !p.is_empty() && !ours.contains(p) && !theirs.contains(p))
    }
}
