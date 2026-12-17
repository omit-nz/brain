use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail, ensure};
use brain_index::rerank::Reranker;
use brain_index::{Found, Index, Query, Scope, TokenCount, upgrade};
use brain_note::Vault;
use brain_platform::fs::{Privacy, create_dir_private, remove_any, write_atomic};
use brain_release::Verified;
use jiff::Timestamp;
use jiff::civil::Date;
use ll_core::embed::EmbeddingProvider;

pub const QUESTION_TOKENS: usize = 120;
pub const LIMITS: RangeInclusive<usize> = 1..=10;

pub struct Models {
    pub embedder: Box<dyn EmbeddingProvider + Send + Sync>,
    pub reranker: Box<dyn Reranker>,
    pub tokens: TokenCount,
}

#[derive(Clone)]
pub struct Served {
    pub note: String,
    pub title: String,
    pub heading: String,
    pub text: String,
    pub note_sha256: String,
    pub approved_at: Timestamp,
}

pub struct Answer {
    pub number: u64,
    pub approved_at: Timestamp,
    pub answered: bool,
    pub passages: Vec<Served>,
}

#[derive(Debug, thiserror::Error)]
pub enum Refused {
    #[error("no release is served")]
    NoRelease,
    #[error("the question is empty or too long")]
    Question,
    #[error("the limit is from {} to {}", LIMITS.start(), LIMITS.end())]
    Limit,
    #[error("the search could not judge the question")]
    Unjudged,
    #[error("the search failed")]
    Failed(#[from] anyhow::Error),
}

/// One release, built: its passages indexed in a folder of its own.
pub struct Built {
    number: u64,
    approved_at: Timestamp,
    passages: Vec<Served>,
    index: Index,
    data: PathBuf,
}

/// Clears `folder` and builds `release` in it: one note a passage in `notes/`, indexed in `data/`.
/// `from` is the data folder of an earlier build whose vectors are taken over; `folder` is cleared first, so a `from` inside it gives nothing.
pub fn build(
    folder: &Path,
    release: &Verified,
    models: &Models,
    from: Option<&Path>,
    now: Timestamp,
) -> anyhow::Result<Built> {
    let manifest = release.manifest();
    let mut passages = Vec::new();
    let mut headlines = Vec::new();
    for (path, raw) in &release.release().notes {
        let entry = manifest
            .notes
            .get(path)
            .context("a note the manifest does not name")?;
        let cut = brain_release::cut(path, raw, &*models.tokens)?;
        headlines.extend(cut.iter().map(|p| p.headline()));
        passages.extend(cut.into_iter().map(|p| Served {
            note: path.clone(),
            title: p.title,
            heading: p.heading,
            text: p.text.to_string(),
            note_sha256: entry.sha256.clone(),
            approved_at: entry.approved_at,
        }));
    }
    remove_any(folder)?;
    let (notes, data) = (folder.join("notes"), data_of(folder));
    for dir in [folder, &notes, &data] {
        create_dir_private(dir)?;
    }
    let vault = Vault::open(&notes)?;
    upgrade::ready(&data, &vault, now)?;
    let mut index = Index::open_as_owner(&data)?;
    for (n, (p, headline)) in passages.iter().zip(&headlines).enumerate() {
        let file = format!("---\ntitle: {}\n---\n{}", quoted(headline), p.text);
        write_atomic(
            &notes,
            Path::new(&passage_file(n)),
            file.as_bytes(),
            Privacy::Normal,
        )?;
    }
    let pass = index.reindex(&vault, now)?;
    ensure!(
        pass.skipped.is_empty() && pass.added == passages.len(),
        "the index took {} of {} passages",
        pass.added,
        passages.len()
    );
    if let Some(from) = from {
        // Only a saving: vectors that cannot be taken are embedded again.
        let _ = index.take_vectors(from, &models.embedder.config().model_id);
    }
    let today = now.to_zoned(jiff::tz::TimeZone::UTC).date();
    let embedded = index.embed_pending(&*models.embedder, 32, today)?;
    if let Some(why) = embedded.stopped {
        bail!("the embedder stopped: {why}");
    }
    ensure!(
        embedded.failed == 0,
        "{} passages could not be embedded",
        embedded.failed
    );
    Ok(Built {
        number: manifest.number,
        approved_at: manifest.approved_at,
        passages,
        index,
        data,
    })
}

/// Where a build keeps its index and its vectors.
pub fn data_of(folder: &Path) -> PathBuf {
    folder.join("data")
}

/// The file the n-th passage is indexed as; the name and the place in the cut are one thing.
fn passage_file(n: usize) -> String {
    format!("{n}.md")
}

fn passage_of(path: &str) -> Option<usize> {
    path.strip_suffix(".md")?.parse().ok()
}

fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// A search the cross-encoder did not judge is no answer, and never an empty one.
fn judged(found: Found) -> Result<Found, Refused> {
    if found.reranked {
        Ok(found)
    } else {
        Err(Refused::Unjudged)
    }
}

impl Built {
    pub fn data(&self) -> &Path {
        &self.data
    }

    pub fn ask(
        &self,
        models: &Models,
        question: &str,
        limit: usize,
        today: Date,
    ) -> Result<Answer, Refused> {
        if question
            .split(|c: char| c.is_whitespace() || c == '\0')
            .all(str::is_empty)
            || (models.tokens)(question) > QUESTION_TOKENS
        {
            return Err(Refused::Question);
        }
        if !LIMITS.contains(&limit) {
            return Err(Refused::Limit);
        }
        let query = Query {
            text: question,
            limit,
            kinds: None,
            scope: Scope::Mine,
            rerank: true,
            include_rooms: false,
            today,
        };
        let found = judged(self.index.search(
            &query,
            Some(&*models.embedder),
            Some(&*models.reranker),
        )?)?;
        let passages = found
            .hits
            .iter()
            .map(|hit| {
                passage_of(&hit.path)
                    .and_then(|n| self.passages.get(n))
                    .cloned()
                    .with_context(|| format!("the index named {}, which is no passage", hit.path))
            })
            .collect::<anyhow::Result<Vec<Served>>>()?;
        Ok(Answer {
            number: self.number,
            approved_at: self.approved_at,
            answered: !passages.is_empty(),
            passages,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unjudged_search_is_refused() {
        let found = Found {
            hits: Vec::new(),
            near: Vec::new(),
            words: false,
            reranked: false,
        };
        assert!(matches!(judged(found), Err(Refused::Unjudged)));
    }

    #[test]
    fn an_index_naming_no_passage_fails_the_question() {
        let dir = tempfile::tempdir().unwrap();
        let notes = [(
            "a.md".to_string(),
            "# A\n\nParis is the capital of France.\n".to_string(),
        )];
        let key = ed25519_dalek::SigningKey::from_bytes(&[7; 32]);
        let at = |n| Timestamp::from_second(n).unwrap();
        let signed = brain_release::sign(None, "svc", notes.into_iter().collect(), at(1000), &key);
        let release = brain_release::check(signed, &key.verifying_key(), "svc").unwrap();
        let models = Models {
            embedder: Box::new(brain_index::HashEmbedder::new(64)),
            reranker: Box::new(brain_index::rerank::WordOverlap),
            tokens: Box::new(|text| text.split_whitespace().count()),
        };
        let mut built = build(dir.path(), &release, &models, None, at(2000)).unwrap();
        built.passages.clear();
        let asked = built.ask(&models, "capital of France", 5, Date::constant(2026, 12, 6));
        assert!(
            matches!(asked, Err(Refused::Failed(_))),
            "{:?}",
            asked.map(|a| a.answered)
        );
    }

    #[test]
    fn a_passage_file_names_its_place() {
        assert_eq!(passage_of(&passage_file(7)), Some(7));
        assert_eq!(passage_of("x.md"), None);
    }
}
