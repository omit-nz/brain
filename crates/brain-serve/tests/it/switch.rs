use std::fs;
use std::path::Path;
use std::sync::atomic::Ordering;

use brain_release::{Release, Verified, check};
use brain_serve::{Refused, Service, Settings, TakeError, Taken};

use crate::{SERVICE, Watching, at, follow, key, models, release, today};

const ASK: &str = "what is the capital of France";
const OLD: &str = "# France\n\nParis is the capital and largest city of France.\n";
const NEW: &str =
    "# France\n\nLyon was once the capital of Gaul, and Paris is the capital of France.\n";

fn settings(folder: &Path) -> Settings {
    Settings {
        folder: folder.to_path_buf(),
        service: SERVICE.to_string(),
        key: key().verifying_key(),
    }
}

fn words(service: &Service) -> String {
    let answer = service.ask(ASK, 5, today()).unwrap();
    answer
        .passages
        .iter()
        .map(|p| p.text.clone())
        .collect::<String>()
}

fn builds(folder: &Path) -> usize {
    fs::read_dir(folder.join("builds")).unwrap().count()
}

/// A service holding the one-note release `OLD`, as released first.
fn first(folder: &Path) -> (Service, brain_release::Verified) {
    let service = Service::open(settings(folder), models(), at(1500)).unwrap();
    let first = release(&[("france.md", OLD)]);
    service.take(first.release().clone(), at(2000)).unwrap();
    (service, first)
}

#[test]
fn a_corrected_note_is_gone_after_the_switch() {
    let dir = tempfile::tempdir().unwrap();
    let (service, first) = first(dir.path());
    assert!(words(&service).contains("largest city"));
    let second = follow(&first, &[("france.md", NEW)], 3000);
    assert_eq!(service.take(second, at(3000)).unwrap(), Taken::Switched(2));
    let now = words(&service);
    assert!(
        now.contains("Gaul") && !now.contains("largest city"),
        "{now}"
    );
    assert_eq!(builds(dir.path()), 1);
    assert_eq!(
        fs::read_dir(dir.path().join("manifests")).unwrap().count(),
        2
    );
}

#[test]
fn unchanged_passages_keep_their_vectors() {
    let dir = tempfile::tempdir().unwrap();
    let (watched, seen, _) = Watching::models();
    let service = Service::open(settings(dir.path()), watched, at(1500)).unwrap();
    let first = release(&[
        ("a.md", OLD),
        ("b.md", "# Rivers\n\nThe Seine runs through Paris.\n"),
    ]);
    service.take(first.release().clone(), at(2000)).unwrap();
    seen.lock().unwrap().clear();
    let second = follow(
        &first,
        &[
            ("a.md", NEW),
            ("b.md", "# Rivers\n\nThe Seine runs through Paris.\n"),
        ],
        3000,
    );
    service.take(second, at(3000)).unwrap();
    let embedded = seen.lock().unwrap().len();
    assert_eq!(embedded, 1, "{:?}", seen.lock().unwrap());
}

#[test]
fn the_release_served_sent_again_is_current() {
    let dir = tempfile::tempdir().unwrap();
    let (service, first) = first(dir.path());
    let again = service.take(first.release().clone(), at(2500)).unwrap();
    assert_eq!(again, Taken::Current);
    assert_eq!(builds(dir.path()), 1);
}

#[test]
fn a_release_that_does_not_verify_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (service, first) = first(dir.path());
    let mut second = follow(&first, &[("france.md", NEW)], 3000);
    second
        .notes
        .insert("france.md".into(), "changed after signing".into());
    let refused = service.take(second, at(3000)).unwrap_err();
    assert!(matches!(
        refused,
        TakeError::Refused(brain_release::Refused::Notes)
    ));
    assert!(!dir.path().join("next.json").exists());
    assert!(words(&service).contains("largest city"));
}

#[test]
fn a_failed_build_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (watched, _, broken) = Watching::models();
    let service = Service::open(settings(dir.path()), watched, at(1500)).unwrap();
    let first = release(&[("france.md", OLD)]);
    service.take(first.release().clone(), at(2000)).unwrap();
    let served = fs::read(dir.path().join("served.json")).unwrap();
    broken.store(true, Ordering::SeqCst);
    let second = follow(&first, &[("france.md", NEW)], 3000);
    assert!(matches!(
        service.take(second, at(3000)),
        Err(TakeError::Failed(_))
    ));
    broken.store(false, Ordering::SeqCst);
    assert_eq!(fs::read(dir.path().join("served.json")).unwrap(), served);
    assert_eq!(service.serving(), Some(1));
    assert_eq!(builds(dir.path()), 1);
}

#[test]
fn a_restart_checks_the_saved_release_again() {
    let dir = tempfile::tempdir().unwrap();
    drop(first(dir.path()));
    let again = Service::open(settings(dir.path()), models(), at(4000)).unwrap();
    assert!(words(&again).contains("largest city"));
    drop(again);
    let served = dir.path().join("served.json");
    let mut bytes = fs::read(&served).unwrap();
    let at_note = String::from_utf8_lossy(&bytes).find("largest").unwrap();
    bytes[at_note] = b'L';
    fs::write(&served, bytes).unwrap();
    let tampered = Service::open(settings(dir.path()), models(), at(5000)).unwrap();
    assert!(matches!(
        tampered.ask(ASK, 5, today()),
        Err(Refused::NoRelease)
    ));
}

#[test]
fn a_build_cut_short_serves_the_old_release_then_finishes() {
    let dir = tempfile::tempdir().unwrap();
    let (service, first) = first(dir.path());
    drop(service);
    let second = follow(&first, &[("france.md", NEW)], 3000);
    fs::write(
        dir.path().join("next.json"),
        serde_json::to_vec(&second).unwrap(),
    )
    .unwrap();
    fs::create_dir_all(dir.path().join("builds").join("junk")).unwrap();
    let service = Service::open(settings(dir.path()), models(), at(4000)).unwrap();
    assert!(words(&service).contains("largest city"));
    assert_eq!(builds(dir.path()), 1, "the junk build is swept");
    assert_eq!(service.finish(at(4500)).unwrap(), Some(2));
    assert!(words(&service).contains("Gaul"));
    assert_eq!(service.finish(at(4600)).unwrap(), None);
}

#[test]
fn a_release_of_no_notes_leaves_nothing_answered() {
    let dir = tempfile::tempdir().unwrap();
    let service = Service::open(settings(dir.path()), models(), at(1500)).unwrap();
    let empty = release(&[]);
    service.take(empty.release().clone(), at(2000)).unwrap();
    let answer = service.ask(ASK, 5, today()).unwrap();
    assert!(!answer.answered && answer.passages.is_empty());
}

#[test]
fn a_new_key_and_id_take_a_first_release() {
    let dir = tempfile::tempdir().unwrap();
    drop(first(dir.path()));
    let mut other = settings(dir.path());
    other.service = "svc2".into();
    let service = Service::open(other, models(), at(4000)).unwrap();
    assert!(matches!(
        service.ask(ASK, 5, today()),
        Err(Refused::NoRelease)
    ));
    let notes = [("france.md".to_string(), OLD.to_string())]
        .into_iter()
        .collect();
    let first = brain_release::sign(None, "svc2", notes, at(4100), &key());
    assert_eq!(service.take(first, at(4200)).unwrap(), Taken::Switched(1));
}

#[test]
fn a_release_that_cannot_be_cut_is_refused_and_not_saved() {
    let dir = tempfile::tempdir().unwrap();
    // Counting characters, a word of 5000 is too long for any passage.
    let models = brain_serve::Models {
        embedder: Box::new(brain_index::HashEmbedder::new(8)),
        reranker: Box::new(brain_index::rerank::WordOverlap),
        tokens: Box::new(|text| text.len()),
    };
    let service = Service::open(settings(dir.path()), models, at(1500)).unwrap();
    let huge = format!("# T\n\n{}\n", "y".repeat(5000));
    let release = release(&[("t.md", &huge)]);
    let refused = service
        .take(release.release().clone(), at(2000))
        .unwrap_err();
    assert!(matches!(&refused, TakeError::Cut(_)));
    assert!(refused.to_string().contains("t.md line 3"), "{refused}");
    assert!(!dir.path().join("next.json").exists());
}

#[test]
fn a_resend_of_the_release_being_built_is_building() {
    let dir = tempfile::tempdir().unwrap();
    let (watched, _, _, (hold, entered)) = Watching::gated();
    let service = Service::open(settings(dir.path()), watched, at(1500)).unwrap();
    let first = release(&[("france.md", OLD)]);
    service.take(first.release().clone(), at(2000)).unwrap();
    let second = follow(&first, &[("france.md", NEW)], 3000);
    let other = follow(
        &first,
        &[("france.md", "# Other\n\nSomething else.\n")],
        3100,
    );
    entered.store(false, std::sync::atomic::Ordering::SeqCst);
    hold.store(true, std::sync::atomic::Ordering::SeqCst);
    std::thread::scope(|scope| {
        let taking = scope.spawn(|| service.take(second.clone(), at(3000)));
        while !entered.load(std::sync::atomic::Ordering::SeqCst) {
            std::thread::yield_now();
        }
        let again = service.take(second.clone(), at(3010)).unwrap_err();
        let another = service.take(other, at(3110)).unwrap_err();
        hold.store(false, std::sync::atomic::Ordering::SeqCst);
        assert!(matches!(again, TakeError::Busy { same: true }));
        assert!(matches!(another, TakeError::Busy { same: false }));
        assert_eq!(taking.join().unwrap().unwrap(), Taken::Switched(2));
    });
}

#[test]
fn a_corrupt_served_file_does_not_let_an_older_release_in() {
    let dir = tempfile::tempdir().unwrap();
    let (service, first) = first(dir.path());
    let second = follow(&first, &[("france.md", NEW)], 3000);
    service.take(second, at(3000)).unwrap();
    drop(service);
    fs::write(dir.path().join("served.json"), b"not json").unwrap();
    let service = Service::open(settings(dir.path()), models(), at(4000)).unwrap();
    assert!(matches!(
        service.ask(ASK, 5, today()),
        Err(Refused::NoRelease)
    ));
    let replay = first.release().clone();
    assert!(matches!(
        service.take(replay, at(4100)),
        Err(TakeError::Refused(brain_release::Refused::Order))
    ));
}

#[test]
fn questions_across_a_switch_each_match_one_release() {
    let dir = tempfile::tempdir().unwrap();
    let (service, first) = first(dir.path());
    let second = follow(&first, &[("france.md", NEW)], 3000);
    std::thread::scope(|scope| {
        let asker = scope.spawn(|| {
            for _ in 0..40 {
                let answer = service.ask(ASK, 5, today()).unwrap();
                let text: String = answer.passages.iter().map(|p| p.text.clone()).collect();
                let old = text.contains("largest city");
                let new = text.contains("Gaul");
                assert!(old != new, "{text}");
                assert_eq!(new, answer.number == 2, "{text} {}", answer.number);
            }
        });
        service.take(second, at(3000)).unwrap();
        asker.join().unwrap();
    });
}

/// What a kill between the kept manifest and the served file leaves: the manifest and `next.json`
/// of the second release, `served.json` still the first.
fn killed_mid_switch(dir: &Path) -> (Verified, Release) {
    let (service, first) = first(dir);
    drop(service);
    let second = follow(&first, &[("france.md", NEW)], 3000);
    let kept = check(second.clone(), &key().verifying_key(), SERVICE).unwrap();
    fs::write(
        dir.join("manifests")
            .join(format!("2-{}.json", kept.hash())),
        &second.manifest,
    )
    .unwrap();
    fs::write(dir.join("next.json"), serde_json::to_vec(&second).unwrap()).unwrap();
    (first, second)
}

#[test]
fn a_resend_after_a_kill_between_manifest_and_switch_is_taken() {
    let dir = tempfile::tempdir().unwrap();
    let (_, second) = killed_mid_switch(dir.path());
    let service = Service::open(settings(dir.path()), models(), at(4000)).unwrap();
    assert_eq!(service.take(second, at(4100)).unwrap(), Taken::Switched(2));
    assert!(words(&service).contains("Gaul"));
}

#[test]
fn another_release_of_a_kept_number_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (first, _) = killed_mid_switch(dir.path());
    let service = Service::open(settings(dir.path()), models(), at(4000)).unwrap();
    let sibling = follow(
        &first,
        &[("france.md", "# Other\n\nSomething else.\n")],
        3100,
    );
    assert!(matches!(
        service.take(sibling, at(4100)),
        Err(TakeError::Refused(brain_release::Refused::Order))
    ));
}

#[test]
fn damaged_kept_manifests_still_hold_the_floor() {
    let dir = tempfile::tempdir().unwrap();
    let (service, first) = first(dir.path());
    let second = follow(&first, &[("france.md", NEW)], 3000);
    service.take(second, at(3000)).unwrap();
    drop(service);
    for entry in fs::read_dir(dir.path().join("manifests")).unwrap() {
        fs::write(entry.unwrap().path(), b"not json").unwrap();
    }
    fs::write(dir.path().join("served.json"), b"not json").unwrap();
    let service = Service::open(settings(dir.path()), models(), at(4000)).unwrap();
    assert!(matches!(
        service.take(first.release().clone(), at(4100)),
        Err(TakeError::Refused(brain_release::Refused::Order))
    ));
}

#[test]
fn finishing_while_a_release_is_taken_builds_nothing_more() {
    let dir = tempfile::tempdir().unwrap();
    let (watched, _, _, (hold, entered)) = Watching::gated();
    let service = Service::open(settings(dir.path()), watched, at(1500)).unwrap();
    let first = release(&[("france.md", OLD)]);
    service.take(first.release().clone(), at(2000)).unwrap();
    let second = follow(&first, &[("france.md", NEW)], 3000);
    entered.store(false, Ordering::SeqCst);
    hold.store(true, Ordering::SeqCst);
    let service = &service;
    std::thread::scope(|scope| {
        let second = &second;
        let taking = scope.spawn(move || service.take(second.clone(), at(3000)));
        while !entered.load(Ordering::SeqCst) {
            std::thread::yield_now();
        }
        let (told, heard) = std::sync::mpsc::channel();
        let finishing = scope.spawn(move || {
            let done = service.finish(at(3010));
            told.send(()).unwrap();
            done
        });
        let finished = heard
            .recv_timeout(std::time::Duration::from_secs(2))
            .is_ok();
        hold.store(false, Ordering::SeqCst);
        assert!(finished, "finish waited on a build of its own");
        assert_eq!(finishing.join().unwrap().unwrap(), None);
        assert_eq!(taking.join().unwrap().unwrap(), Taken::Switched(2));
    });
}

#[test]
fn a_resend_while_the_release_is_being_switched_is_never_refused_as_old() {
    let dir = tempfile::tempdir().unwrap();
    let (watched, _, _, (hold, entered)) = Watching::gated();
    let service = Service::open(settings(dir.path()), watched, at(1500)).unwrap();
    let first = release(&[("france.md", OLD)]);
    service.take(first.release().clone(), at(2000)).unwrap();
    let second = follow(&first, &[("france.md", NEW)], 3000);
    entered.store(false, Ordering::SeqCst);
    hold.store(true, Ordering::SeqCst);
    std::thread::scope(|scope| {
        let taking = scope.spawn(|| service.take(second.clone(), at(3000)));
        while !entered.load(Ordering::SeqCst) {
            std::thread::yield_now();
        }
        // The manifest of the release being built is kept before it is served.
        let kept = check(second.clone(), &key().verifying_key(), SERVICE).unwrap();
        fs::write(
            dir.path()
                .join("manifests")
                .join(format!("2-{}.json", kept.hash())),
            &second.manifest,
        )
        .unwrap();
        let again = service.take(second.clone(), at(3010)).unwrap_err();
        hold.store(false, Ordering::SeqCst);
        assert!(matches!(again, TakeError::Busy { same: true }), "{again:?}");
        taking.join().unwrap().unwrap();
    });
}

#[test]
fn a_service_that_cannot_read_the_vectors_of_an_earlier_build_still_opens() {
    let dir = tempfile::tempdir().unwrap();
    drop(first(dir.path()));
    for build in fs::read_dir(dir.path().join("builds")).unwrap() {
        for file in fs::read_dir(build.unwrap().path().join("data")).unwrap() {
            fs::write(file.unwrap().path(), b"not a database").unwrap();
        }
    }
    let service = Service::open(settings(dir.path()), models(), at(4000)).unwrap();
    assert!(words(&service).contains("largest city"));
}

/// Panics in an embedding while `panics` is set.
struct Panicking(
    brain_index::HashEmbedder,
    std::sync::Arc<std::sync::atomic::AtomicBool>,
);

impl ll_core::embed::EmbeddingProvider for Panicking {
    fn embed_batch(&self, texts: &[String]) -> anyhow::Result<Vec<Vec<f32>>> {
        assert!(!self.1.load(Ordering::SeqCst), "the embedder fell over");
        self.0.embed_batch(texts)
    }

    fn config(&self) -> &ll_core::embed::ModelConfig {
        self.0.config()
    }
}

#[test]
fn a_panic_in_a_build_or_a_question_wedges_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let panics = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let models = brain_serve::Models {
        embedder: Box::new(Panicking(
            brain_index::HashEmbedder::new(64),
            panics.clone(),
        )),
        reranker: Box::new(brain_index::rerank::WordOverlap),
        tokens: Box::new(|text| 2 * text.split_whitespace().count()),
    };
    let service = Service::open(settings(dir.path()), models, at(1500)).unwrap();
    let first = release(&[("france.md", OLD)]);
    service.take(first.release().clone(), at(2000)).unwrap();
    let second = follow(&first, &[("france.md", NEW)], 3000);
    let caught = |f: &dyn Fn()| std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).is_err();
    panics.store(true, Ordering::SeqCst);
    assert!(caught(&|| drop(service.take(second.clone(), at(3000)))));
    assert!(caught(&|| drop(service.ask(ASK, 5, today()))));
    panics.store(false, Ordering::SeqCst);
    assert!(words(&service).contains("largest city"));
    assert_eq!(service.take(second, at(3100)).unwrap(), Taken::Switched(2));
}

#[test]
fn the_served_release_sent_again_is_current_while_another_builds() {
    let dir = tempfile::tempdir().unwrap();
    let (watched, _, _, (hold, entered)) = Watching::gated();
    let service = Service::open(settings(dir.path()), watched, at(1500)).unwrap();
    let first = release(&[("france.md", OLD)]);
    service.take(first.release().clone(), at(2000)).unwrap();
    let second = follow(&first, &[("france.md", NEW)], 3000);
    entered.store(false, Ordering::SeqCst);
    hold.store(true, Ordering::SeqCst);
    let service = &service;
    std::thread::scope(|scope| {
        let second = &second;
        let taking = scope.spawn(move || service.take(second.clone(), at(3000)));
        while !entered.load(Ordering::SeqCst) {
            std::thread::yield_now();
        }
        let again = service.take(first.release().clone(), at(3010));
        hold.store(false, Ordering::SeqCst);
        assert_eq!(again.unwrap(), Taken::Current);
        taking.join().unwrap().unwrap();
    });
}

#[test]
fn a_resend_of_the_release_finish_is_building_is_building() {
    let dir = tempfile::tempdir().unwrap();
    let (watched, _, _, (hold, entered)) = Watching::gated();
    let service = Service::open(settings(dir.path()), watched, at(1500)).unwrap();
    let first = release(&[("france.md", OLD)]);
    service.take(first.release().clone(), at(2000)).unwrap();
    let second = follow(&first, &[("france.md", NEW)], 3000);
    fs::write(
        dir.path().join("next.json"),
        serde_json::to_vec(&second).unwrap(),
    )
    .unwrap();
    entered.store(false, Ordering::SeqCst);
    hold.store(true, Ordering::SeqCst);
    let service = &service;
    std::thread::scope(|scope| {
        let finishing = scope.spawn(move || service.finish(at(3000)));
        while !entered.load(Ordering::SeqCst) {
            std::thread::yield_now();
        }
        let again = service.take(second.clone(), at(3010));
        hold.store(false, Ordering::SeqCst);
        assert!(
            matches!(again, Err(TakeError::Busy { same: true })),
            "{again:?}"
        );
        assert_eq!(finishing.join().unwrap().unwrap(), Some(2));
    });
}
