use std::fs;
use std::sync::Mutex;

use brain_index::{HashEmbedder, Index, embed};

use crate::Fixture;
use ll_core::embed::{EmbeddingProvider, ModelConfig};

impl Fixture {
    fn with_notes(n: usize) -> Fixture {
        let f = Fixture::new();
        for i in 0..n {
            f.put(&format!("n{i:03}.md"), &format!("note number {i}\n"));
        }
        f
    }

    fn indexed(&self) -> Index {
        let mut idx = self.index();
        self.pass(&mut idx);
        idx
    }
}

/// Fails every batch that holds a text containing `poison`, and records every batch it is given.
struct Picky {
    poison: &'static str,
    always: bool,
    batches: Mutex<Vec<Vec<String>>>,
    inner: HashEmbedder,
    config: ModelConfig,
}

impl Picky {
    fn new(poison: &'static str, always: bool) -> Picky {
        let inner = HashEmbedder::new(8);
        Picky {
            poison,
            always,
            batches: Mutex::new(Vec::new()),
            config: inner.config().clone(),
            inner,
        }
    }
}

impl EmbeddingProvider for Picky {
    fn embed_batch(&self, texts: &[String]) -> anyhow::Result<Vec<Vec<f32>>> {
        self.batches.lock().unwrap().push(texts.to_vec());
        if self.always {
            anyhow::bail!("the runtime is gone");
        }
        if texts.iter().any(|t| t.contains(self.poison)) {
            anyhow::bail!("cannot embed {}", self.poison);
        }
        self.inner.embed_batch(texts)
    }

    fn config(&self) -> &ModelConfig {
        &self.config
    }
}

#[test]
fn pending_notes_are_embedded_in_batches() {
    let f = Fixture::with_notes(25);
    let mut idx = f.indexed();
    let p = Picky::new("never", false);
    let e = idx.embed_pending(&p, 10, crate::today()).unwrap();
    assert_eq!((e.done, e.failed, e.pending, e.stopped), (25, 0, 0, None));
    let sizes: Vec<usize> = p.batches.lock().unwrap().iter().map(Vec::len).collect();
    assert_eq!(sizes, vec![10, 10, 5]);
    assert_eq!(f.count("SELECT count(*) FROM vectors"), 25);
    assert_eq!(f.count("SELECT count(*) FROM notes WHERE embedded = 1"), 25);
    let e = idx.embed_pending(&p, 10, crate::today()).unwrap();
    assert_eq!((e.done, e.pending), (0, 0));
}

#[test]
fn embed_batch_embeds_one_batch_and_counts_the_rest() {
    let f = Fixture::with_notes(25);
    let mut idx = f.indexed();
    let p = Picky::new("never", false);
    let e = idx.embed_batch(&p, 10, crate::today()).unwrap();
    assert_eq!((e.done, e.failed, e.pending), (10, 0, 15));
    let sizes: Vec<usize> = p.batches.lock().unwrap().iter().map(Vec::len).collect();
    assert_eq!(sizes, vec![10]);
}

/// A model pads every text of a run to the longest, so one long note among short ones made a run
/// of 32 take 2 GB. A run is bounded by its texts times the longest, whatever `batch` is.
#[test]
fn a_run_is_bounded_by_its_padded_size() {
    let f = Fixture::with_notes(30);
    for i in 0..10 {
        // Every byte a token, as punctuation is: an estimate that counts fewer is too low.
        f.put(&format!("long{i}.md"), &"!".repeat(600));
    }
    let mut idx = f.indexed();
    let mut p = Picky::new("never", false);
    p.config.max_tokens = 512;
    let e = idx.embed_pending(&p, 32, crate::today()).unwrap();
    assert_eq!((e.done, e.failed, e.pending), (40, 0, 0));
    let batches = p.batches.lock().unwrap();
    for run in batches.iter() {
        let longest = run.iter().map(|t| (t.len() + 2).min(512)).max().unwrap();
        assert!(run.len() * longest <= 2048, "{} x {longest}", run.len());
    }
    assert!(
        batches.iter().any(|run| run.len() > 4),
        "short notes share a run"
    );
    assert!(
        batches
            .iter()
            .any(|run| run.len() == 4 && run.iter().all(|t| t.len() > 600)),
        "a note past the model's window counts as the window, so four share a run"
    );
}

#[test]
fn a_changed_note_is_embedded_again() {
    let f = Fixture::with_notes(3);
    let mut idx = f.indexed();
    idx.embed_pending(&HashEmbedder::new(8), 10, crate::today())
        .unwrap();
    let before: Vec<u8> = f
        .sql()
        .query_row(
            "SELECT v.data FROM vectors v JOIN notes n ON n.text_hash = v.text_hash WHERE n.path = 'n001.md'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let raw = fs::read_to_string(f.vault.path().join("n001.md")).unwrap();
    f.put(
        "n001.md",
        &raw.replace("note number 1", "an entirely new subject"),
    );
    f.pass(&mut idx);
    assert_eq!(f.count("SELECT count(*) FROM notes WHERE embedded = 0"), 1);
    let e = idx
        .embed_pending(&HashEmbedder::new(8), 10, crate::today())
        .unwrap();
    assert_eq!(e.done, 1);
    let after: Vec<u8> = f
        .sql()
        .query_row(
            "SELECT v.data FROM vectors v JOIN notes n ON n.text_hash = v.text_hash WHERE n.path = 'n001.md'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_ne!(before, after);
}

#[test]
fn a_failed_embedder_marks_no_note() {
    let f = Fixture::with_notes(5);
    let mut idx = f.indexed();
    let e = idx
        .embed_pending(&Picky::new("", true), 2, crate::today())
        .unwrap();
    assert_eq!((e.done, e.failed, e.pending), (0, 0, 5));
    assert!(e.stopped.unwrap().contains("the runtime is gone"));
    assert_eq!(f.count("SELECT count(*) FROM notes WHERE embedded != 0"), 0);
    assert_eq!(f.count("SELECT count(*) FROM skipped"), 0);
    let e = idx
        .embed_pending(&HashEmbedder::new(8), 2, crate::today())
        .unwrap();
    assert_eq!((e.done, e.pending, e.stopped), (5, 0, None));
}

#[test]
fn a_note_that_fails_alone_is_marked_and_the_rest_embed() {
    let f = Fixture::with_notes(300);
    let mut idx = f.indexed();
    let e = idx
        .embed_pending(&Picky::new("note number 137\n", false), 64, crate::today())
        .unwrap();
    assert_eq!((e.done, e.failed, e.pending, e.stopped), (299, 1, 0, None));
    assert_eq!(
        f.count("SELECT count(*) FROM notes WHERE embedded = 1"),
        299
    );
    let (path, why): (String, String) = f
        .sql()
        .query_row(
            "SELECT path, why FROM skipped JOIN notes USING (path) WHERE embedded = -1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(path, "n137.md");
    assert!(why.contains("cannot embed"), "{why}");
}

/// A bad note alone in the last batch is the note's failure when the embedder still takes a
/// known-good text, so it is marked once instead of stopping every later run.
#[test]
fn a_bad_note_alone_in_the_last_batch_is_marked_not_blamed_on_the_embedder() {
    let f = Fixture::with_notes(33);
    let mut idx = f.indexed();
    let picky = Picky::new("note number 32\n", false);
    let e = idx.embed_pending(&picky, 32, crate::today()).unwrap();
    assert_eq!((e.done, e.failed, e.pending, e.stopped), (32, 1, 0, None));
    let again = idx.embed_pending(&picky, 32, crate::today()).unwrap();
    assert_eq!(
        (again.done, again.failed, again.pending, again.stopped),
        (0, 0, 0, None)
    );
}

#[test]
fn the_index_never_byte_cuts_embed_input() {
    let f = Fixture::with_notes(0);
    let body = "ü€😀 ".repeat(5000);
    f.put(
        "wide.md",
        &format!("---\ntitle: Wïde\ntags: [a, b]\n---\n{body}"),
    );
    let mut idx = f.indexed();
    let p = Picky::new("never", false);
    idx.embed_pending(&p, 10, crate::today()).unwrap();
    let batches = p.batches.lock().unwrap();
    assert_eq!(batches[0], vec![format!("Wïde\na b\n{body}")]);
}

/// The tokenizer reads all it is given before it cuts to the model's window, so a few notes of
/// megabytes took gigabytes. It is given far more than the window holds, and no more.
#[test]
fn a_very_large_note_is_read_only_far_past_the_window() {
    let f = Fixture::with_notes(0);
    // The four bytes put the limit inside a character.
    let body = format!("aaaa{}", "ü€😀 ".repeat(20_000));
    f.put("huge.md", &body);
    let mut idx = f.indexed();
    let p = Picky::new("never", false);
    let e = idx.embed_pending(&p, 10, crate::today()).unwrap();
    assert_eq!((e.done, e.pending), (1, 0));
    let batches = p.batches.lock().unwrap();
    let given = &batches[0][0];
    // The cut falls on a character, at most three bytes short of the limit.
    assert!(
        (64 * 1024 - 3..=64 * 1024).contains(&given.len()),
        "{}",
        given.len()
    );
    assert!(body.starts_with(given.split_once("\n\n").unwrap().1));
}

#[test]
fn load_without_a_runtime_names_the_missing_file() {
    let missing = tempfile::tempdir()
        .unwrap()
        .path()
        .join("libonnxruntime.dylib");
    // SAFETY: nextest runs each test in its own process, so no other thread reads the env.
    unsafe { std::env::set_var("ORT_DYLIB_PATH", &missing) };
    let err = format!("{:#}", embed::load().err().unwrap());
    assert!(err.contains(&missing.display().to_string()), "{err}");
    unsafe { std::env::remove_var("ORT_DYLIB_PATH") };
    let err = format!("{:#}", embed::load().err().unwrap());
    assert!(err.contains("ORT_DYLIB_PATH"), "{err}");
}

/// A runtime file that cannot be loaded (truncated, the wrong platform, not a library) is named
/// at once; handed to the ort crate it would park the process for good.
#[test]
fn a_runtime_that_cannot_be_loaded_is_named_not_waited_on() {
    let dir = tempfile::tempdir().unwrap();
    let bogus = dir.path().join("libonnxruntime.dylib");
    fs::write(&bogus, "not a library").unwrap();
    // SAFETY: nextest runs each test in its own process, so no other thread reads the env.
    unsafe { std::env::set_var("ORT_DYLIB_PATH", &bogus) };
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(embed::load().err().map(|e| format!("{e:#}")));
    });
    let err = rx
        .recv_timeout(std::time::Duration::from_secs(20))
        .expect("embed::load waited on a runtime it cannot load")
        .expect("embed::load accepted a file that is not a library");
    assert!(err.contains("cannot be loaded"), "{err}");
    assert!(err.contains(&bogus.display().to_string()), "{err}");
}

/// A library that loads, built with the system's C compiler, that says `reported` as its ONNX
/// Runtime version, or has no ONNX Runtime entry point at all when it says none.
#[cfg(unix)]
fn fake_runtime(dir: &std::path::Path, reported: Option<&str>) -> std::path::PathBuf {
    let source = match reported {
        Some(v) => format!(
            "#include <stddef.h>\n\
             typedef struct {{ const void *(*GetApi)(unsigned); const char *(*GetVersionString)(void); }} Base;\n\
             static const void *api(unsigned v) {{ (void)v; return NULL; }}\n\
             static const char *version(void) {{ return \"{v}\"; }}\n\
             static const Base base = {{api, version}};\n\
             const Base *OrtGetApiBase(void) {{ return &base; }}\n"
        ),
        None => "int not_onnx_runtime(void) { return 0; }\n".to_string(),
    };
    let c = dir.join("fake.c");
    fs::write(&c, source).unwrap();
    let lib = dir.join(format!(
        "libonnxruntime-{}.dylib",
        reported.unwrap_or("none")
    ));
    let built = std::process::Command::new("cc")
        .args(["-shared", "-o"])
        .arg(&lib)
        .arg(&c)
        .status()
        .unwrap();
    assert!(built.success());
    lib
}

/// The ort crate builds its error inside its own one-time setup and waits on itself, so a runtime
/// older than it takes, or one that is not ONNX Runtime at all, is refused here by name.
#[cfg(unix)]
#[test]
fn a_runtime_the_ort_crate_cannot_take_is_named_not_waited_on() {
    let dir = tempfile::tempdir().unwrap();
    for (reported, said) in [
        (Some("1.20.0"), "version \"1.20.0\""),
        (Some("2.0.0"), "version \"2.0.0\""),
        // Newer than 1.28 sends telemetry before brain can ask it not to.
        (Some("1.29.0"), "version \"1.29.0\""),
        (Some("2.25.0"), "version \"2.25.0\""),
        (Some(""), "version \"\""),
        (None, "not ONNX Runtime"),
    ] {
        let lib = fake_runtime(dir.path(), reported);
        // SAFETY: nextest runs each test in its own process, so no other thread reads the env.
        unsafe { std::env::set_var("ORT_DYLIB_PATH", &lib) };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(embed::runtime().err().map(|e| format!("{e:#}")));
        });
        let err = rx
            .recv_timeout(std::time::Duration::from_secs(20))
            .unwrap_or_else(|_| panic!("embed::runtime waited on {said}"))
            .unwrap_or_else(|| panic!("embed::runtime accepted {said}"));
        assert!(err.contains(said), "{err}");
        assert!(err.contains(&lib.display().to_string()), "{err}");
    }
}

#[test]
fn the_hash_embedder_is_deterministic_and_sized() {
    let h = HashEmbedder::new(16);
    let texts = vec![
        "alpha beta".to_string(),
        "alpha beta".to_string(),
        "gamma".to_string(),
    ];
    let v = h.embed_batch(&texts).unwrap();
    assert_eq!(v[0], v[1]);
    assert_ne!(v[0], v[2]);
    assert!(v.iter().all(|x| x.len() == 16));
}

fn embedded(f: &Fixture) -> Vec<String> {
    let c = f.sql();
    let mut st = c
        .prepare("SELECT DISTINCT n.path FROM notes n JOIN vectors v ON v.text_hash = n.text_hash ORDER BY n.path")
        .unwrap();
    st.query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// A release that changes the reading rules rereads every note. A vector is made from the title,
/// tags and body, so a note whose three read the same keeps it.
#[test]
fn a_reread_under_new_rules_keeps_the_vectors_of_unchanged_text() {
    let f = Fixture::with_notes(3);
    let mut idx = f.indexed();
    idx.embed_pending(&HashEmbedder::new(8), 10, crate::today())
        .unwrap();
    f.sql()
        .execute("UPDATE meta SET value = '0' WHERE key = 'rules'", [])
        .unwrap();
    // n001 read differently under the old rules, so its vector is of other text.
    let c = f.sql();
    c.execute(
        "UPDATE vectors SET text_hash = x'00'
         WHERE text_hash = (SELECT text_hash FROM notes WHERE path = 'n001.md')",
        [],
    )
    .unwrap();
    c.execute(
        "UPDATE notes SET text_hash = x'00' WHERE path = 'n001.md'",
        [],
    )
    .unwrap();
    f.pass(&mut idx);
    assert_eq!(embedded(&f), ["n000.md", "n002.md"]);
    assert_eq!(f.count("SELECT count(*) FROM notes WHERE embedded = 1"), 2);
    assert_eq!(f.count("SELECT count(*) FROM notes WHERE embedded = 0"), 1);
}

#[test]
fn an_edit_outside_the_embedded_text_keeps_the_vector() {
    let f = Fixture::with_notes(1);
    let mut idx = f.indexed();
    idx.embed_pending(&HashEmbedder::new(8), 10, crate::today())
        .unwrap();
    let raw = fs::read_to_string(f.vault.path().join("n000.md")).unwrap();
    f.put("n000.md", &format!("---\nowner: sam\n---\n{raw}"));
    f.pass(&mut idx);
    assert_eq!(f.count("SELECT count(*) FROM notes WHERE owner = 'sam'"), 1);
    assert_eq!(embedded(&f), ["n000.md"]);
    assert_eq!(f.count("SELECT count(*) FROM notes WHERE embedded = 1"), 1);
}

/// A note saved while thousands are pending is embedded in the next batch, and so is a note still
/// being typed, which is stored with no mtime.
#[test]
fn the_newest_notes_are_embedded_first() {
    let f = Fixture::with_notes(4);
    let mut idx = f.indexed();
    for (name, mtime_ns) in [
        ("n000.md", 1_000_i64),
        ("n001.md", 3_000),
        ("n002.md", 2_000),
        ("n003.md", -1),
    ] {
        f.sql()
            .execute(
                "UPDATE notes SET mtime_ns = ?1 WHERE path = ?2",
                rusqlite::params![mtime_ns, name],
            )
            .unwrap();
    }
    idx.embed_batch(&HashEmbedder::new(8), 2, crate::today())
        .unwrap();
    assert_eq!(embedded(&f), ["n001.md", "n003.md"]);
}

/// A note the embedder once failed on is tried again when its file changes, as before.
#[test]
fn a_failed_note_is_tried_again_after_any_edit() {
    let f = Fixture::with_notes(1);
    let mut idx = f.indexed();
    idx.embed_pending(&Picky::new("number", false), 10, crate::today())
        .unwrap();
    assert_eq!(f.count("SELECT count(*) FROM notes WHERE embedded = -1"), 1);
    let raw = fs::read_to_string(f.vault.path().join("n000.md")).unwrap();
    f.put("n000.md", &format!("---\nowner: sam\n---\n{raw}"));
    f.pass(&mut idx);
    let e = idx
        .embed_pending(&HashEmbedder::new(8), 10, crate::today())
        .unwrap();
    assert_eq!(e.done, 1);
}

/// A hash embedder under another model name.
struct Renamed(HashEmbedder, ModelConfig);

impl Renamed {
    fn new(model: &str) -> Renamed {
        let inner = HashEmbedder::new(8);
        let mut config = inner.config().clone();
        config.model_id = model.to_string();
        Renamed(inner, config)
    }
}

impl EmbeddingProvider for Renamed {
    fn embed_batch(&self, texts: &[String]) -> anyhow::Result<Vec<Vec<f32>>> {
        self.0.embed_batch(texts)
    }

    fn config(&self) -> &ModelConfig {
        &self.1
    }
}

/// Search reads only the running model's vectors, so a new model finds every note pending again.
#[test]
fn a_new_model_embeds_every_note_again() {
    let f = Fixture::with_notes(3);
    let mut idx = f.indexed();
    idx.embed_pending(&HashEmbedder::new(8), 10, crate::today())
        .unwrap();
    let newer = Renamed::new("a newer model");
    let e = idx.embed_batch(&newer, 2, crate::today()).unwrap();
    assert_eq!((e.done, e.pending), (2, 1));
    idx.embed_pending(&newer, 10, crate::today()).unwrap();
    assert_eq!(
        f.count("SELECT count(*) FROM vectors WHERE model = 'a newer model'"),
        3
    );
}

/// The sweep and the model it swept for are written together: a model named without the sweep
/// having committed, or the other way round, would leave a note marked done with no vector.
#[test]
fn a_model_that_cannot_be_written_sweeps_nothing() {
    let f = Fixture::with_notes(3);
    let mut idx = f.indexed();
    idx.embed_pending(&HashEmbedder::new(8), 10, crate::today())
        .unwrap();
    let swept = || -> String {
        f.sql()
            .query_row(
                "SELECT value FROM meta WHERE key = 'embedded_for'",
                [],
                |r| r.get(0),
            )
            .unwrap()
    };
    let before = swept();
    f.sql()
        .execute_batch(
            "CREATE TRIGGER no_model BEFORE INSERT ON meta WHEN NEW.key = 'model'
             BEGIN SELECT RAISE(ABORT, 'no model'); END",
        )
        .unwrap();
    let newer = Renamed::new("a newer model");
    assert!(idx.embed_batch(&newer, 10, crate::today()).is_err());
    assert_eq!(swept(), before);
    assert_eq!(f.count("SELECT count(*) FROM notes WHERE embedded = 1"), 3);
}

/// A round under the same model looks only at what is pending: the sweep over every note for one
/// with no vector runs when the model or the recipe changes, and at no other time.
#[test]
fn a_round_with_nothing_new_does_not_reset() {
    let f = Fixture::with_notes(3);
    let mut idx = f.indexed();
    idx.embed_pending(&HashEmbedder::new(8), 10, crate::today())
        .unwrap();
    f.sql().execute("DELETE FROM vectors", []).unwrap();
    let e = idx
        .embed_batch(&HashEmbedder::new(8), 10, crate::today())
        .unwrap();
    assert_eq!((e.done, e.pending), (0, 0));
}

/// The two statements every round runs read the pending notes by their index, never the table.
#[test]
fn the_pending_statements_use_the_index() {
    let f = Fixture::with_notes(3);
    let _idx = f.indexed();
    for sql in [embed::PENDING_SQL, embed::PENDING_COUNT_SQL] {
        let conn = f.sql();
        let mut st = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
        let params = rusqlite::params_from_iter(std::iter::repeat_n(10, st.parameter_count()));
        let plan: Vec<String> = st
            .query_map(params, |r| r.get(3))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert!(
            plan.iter().any(|line| line.contains("notes_pending")),
            "{sql}: {plan:?}"
        );
    }
}

fn copy_vault(from: &Fixture, to: &Fixture) {
    for entry in fs::read_dir(from.vault.path()).unwrap() {
        let p = entry.unwrap().path();
        fs::copy(&p, to.vault.path().join(p.file_name().unwrap())).unwrap();
    }
}

#[test]
fn vectors_taken_from_another_index_are_not_made_again() {
    let first = Fixture::with_notes(2);
    let mut idx = first.indexed();
    let hash = HashEmbedder::new(8);
    idx.embed_pending(&hash, 10, crate::today()).unwrap();

    let second = Fixture::new();
    copy_vault(&first, &second);
    second.put("n001.md", "note number 1 corrected\n");
    let mut other = second.index();
    second.pass(&mut other);
    let taken = other.take_vectors(first.data.path(), "hash").unwrap();
    assert_eq!(taken, 1);
    let e = other.embed_pending(&hash, 10, crate::today()).unwrap();
    assert_eq!((e.done, e.pending), (1, 0));
}

#[test]
fn a_retired_vector_is_not_taken() {
    let first = Fixture::with_notes(2);
    let mut idx = first.indexed();
    let hash = HashEmbedder::new(8);
    idx.embed_pending(&hash, 10, crate::today()).unwrap();

    let second = Fixture::new();
    copy_vault(&first, &second);
    second.put("n001.md", "note number 1 corrected\n");
    let mut other = second.index();
    second.pass(&mut other);
    other.take_vectors(first.data.path(), "hash").unwrap();
    let held: i64 = rusqlite::Connection::open(second.db())
        .unwrap()
        .query_row("SELECT count(*) FROM vectors", [], |r| r.get(0))
        .unwrap();
    assert_eq!(held, 1);
}

/// A `cache.db` that holds no vectors, such as one only another namespace has written, gives none.
#[test]
fn a_cache_with_no_vectors_gives_none() {
    let first = tempfile::tempdir().unwrap();
    drop(
        brain_index::db::open(
            &first.path().join(brain_index::files::CACHE),
            brain_index::sessions::CACHE_SESSIONS_MIGRATIONS,
            brain_index::db::Durability::Normal,
        )
        .unwrap(),
    );
    let second = Fixture::with_notes(1);
    let mut other = second.indexed();
    assert_eq!(other.take_vectors(first.path(), "hash").unwrap(), 0);
}

#[test]
fn a_counter_counts_past_the_models_window() {
    use tokenizers::models::wordlevel::WordLevel;
    use tokenizers::pre_tokenizers::whitespace::Whitespace;
    use tokenizers::{Tokenizer, TruncationParams};

    let vocab = (0..10).map(|i| (format!("w{i}"), i)).collect();
    let model = WordLevel::builder()
        .vocab(vocab)
        .unk_token("w0".into())
        .build()
        .unwrap();
    let mut tokenizer = Tokenizer::new(model);
    tokenizer.with_pre_tokenizer(Some(Whitespace {}));
    tokenizer
        .with_truncation(Some(TruncationParams {
            max_length: 4,
            ..Default::default()
        }))
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tokenizer.json");
    tokenizer.save(&path, false).unwrap();

    let count = embed::token_counter(&path).unwrap();
    assert_eq!(count("w1 w2 w3 w4 w5 w6 w7 w8 w9 w1"), 10);
    assert_eq!(count(""), 0);
}
