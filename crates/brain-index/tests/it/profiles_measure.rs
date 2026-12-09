//! The profile join's gate, and measurements on the bundled model. The gate runs on every build;
//! the measurements are ignored tests run by hand, loading the model from the directory
//! `BRAIN_TEST_MODEL` names with `ORT_DYLIB_PATH` set: they print tables, and assert only the
//! gate.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Instant;

use brain_index::embed;
use ll_core::embed::EmbeddingProvider;
use ll_core::models::bge_small::BgeSmallProvider;
use ll_core::rerank::rerank;
use serde_json::Value;

fn model() -> BgeSmallProvider {
    embed::runtime().unwrap();
    let dir = PathBuf::from(std::env::var_os("BRAIN_TEST_MODEL").expect("BRAIN_TEST_MODEL"));
    BgeSmallProvider::from_files(
        &dir.join("model_quantized.onnx"),
        &dir.join("tokenizer.json"),
    )
    .unwrap()
}

fn fixture() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/profiles/pairs.json"
    );
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap()
}

/// The gate a profile join must pass before it joins any writer's lines: the bar of Part 3 (every
/// typed line and transcript pair joined, at most 2 of the 40 different pairs), no line joined to
/// its opposite news, directly or through a paraphrase of it, and the same answer either way round.
/// `Err` lists every failure.
fn refuses_opposites(join: impl Fn(&str, &str) -> bool) -> Result<(), String> {
    let fixture = fixture();
    let mut failed = Vec::new();
    let mut joined = |a: &str, b: &str| {
        let (ab, ba) = (join(a, b), join(b, a));
        if ab != ba {
            failed.push(format!("answers by order: {a} | {b}"));
        }
        ab
    };
    let (mut different, mut of) = (0, 0);
    let mut wrong = Vec::new();
    for p in fixture["pairs"].as_array().unwrap() {
        let (a, b) = (text(p, "a"), text(p, "b"));
        let together = joined(a, b);
        let same = p["same"].as_bool().unwrap();
        if same && text(p, "kinds") == "text-voice" && !together {
            wrong.push(format!("transcript not joined: {a} | {b}"));
        }
        if p["opposite"].as_bool() == Some(true) && together {
            wrong.push(format!("opposite joined: {a} | {b}"));
        }
        different += usize::from(!same && together);
        of += usize::from(!same);
    }
    for t in fixture["triples"].as_array().unwrap() {
        for said in [text(t, "line"), text(t, "paraphrase")] {
            if joined(said, text(t, "opposite")) {
                wrong.push(format!("opposite joined: {said} | {}", text(t, "opposite")));
            }
        }
    }
    if different > 2 {
        wrong.push(format!("{different} of {of} different pairs joined"));
    }
    failed.extend(wrong);
    if failed.is_empty() {
        Ok(())
    } else {
        Err(failed.join("\n"))
    }
}

/// Each pair the fixture says the gate must join or keep apart, both ways round.
fn labelled(keep: impl Fn(&Value) -> bool) -> BTreeSet<(String, String)> {
    let fixture = fixture();
    let mut out = BTreeSet::new();
    for p in fixture["pairs"].as_array().unwrap() {
        if keep(p) {
            out.insert((text(p, "a").to_string(), text(p, "b").to_string()));
            out.insert((text(p, "b").to_string(), text(p, "a").to_string()));
        }
    }
    out
}

#[test]
fn the_fixture_marks_its_opposites() {
    let fixture = fixture();
    let opposites: Vec<&Value> = fixture["pairs"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["opposite"].as_bool() == Some(true))
        .collect();
    let named: BTreeSet<&str> = opposites.iter().map(|p| text(p, "a")).collect();
    assert_eq!(
        named,
        BTreeSet::from([
            "I have far too much on this month",
            "the market stall did well this weekend",
            "worried we will not make rent in January",
            "we should raise our prices next year",
            "I have way too much on at the moment",
            "the van broke down again",
            "we still have not been paid",
            "worried about cash flow over summer",
            "tengo demasiado trabajo este mes",
        ])
    );
    assert_eq!(opposites.len(), 9);
    let different = fixture["pairs"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["same"] == false);
    assert_eq!(different.count(), 40);
    assert!(opposites.iter().all(|p| p["same"] == false));
    assert!(fixture["triples"].as_array().unwrap().len() >= 3);
}

#[test]
fn the_gate_fails_what_the_bar_fails() {
    let all = refuses_opposites(|_, _| true).unwrap_err();
    // Nine opposite pairs, and each triple's line and paraphrase joined to its opposite.
    assert_eq!(all.matches("opposite joined").count(), 9 + 2 * 3, "{all}");

    let none = refuses_opposites(|_, _| false).unwrap_err();
    assert_eq!(none.matches("transcript not joined").count(), 12, "{none}");

    let opposites = labelled(|p| p["opposite"].as_bool() == Some(true));
    let fixture = fixture();
    let triples: BTreeSet<&str> = fixture["triples"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| text(t, "opposite"))
        .collect();
    let all_but = refuses_opposites(|a, b| {
        !opposites.contains(&(a.to_string(), b.to_string()))
            && !triples.contains(a)
            && !triples.contains(b)
    })
    .unwrap_err();
    assert!(
        all_but.contains("of 40 different pairs joined"),
        "{all_but}"
    );
    assert!(!all_but.contains("opposite joined"), "{all_but}");

    let by_order = refuses_opposites(|a, b| a.len() > b.len()).unwrap_err();
    assert!(by_order.contains("answers by order"), "{by_order}");

    let same = labelled(|p| p["same"] == true);
    let paraphrases: BTreeSet<(&str, &str)> = fixture["triples"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|t| {
            let (l, p) = (text(t, "line"), text(t, "paraphrase"));
            [(l, p), (p, l)]
        })
        .collect();
    assert_eq!(
        refuses_opposites(
            |a, b| same.contains(&(a.to_string(), b.to_string())) || paraphrases.contains(&(a, b))
        ),
        Ok(())
    );

    // The labels with two different pairs joined pass the bar; with three they fail it.
    let different: Vec<(String, String)> =
        labelled(|p| p["same"] == false && p["opposite"].is_null())
            .into_iter()
            .filter(|(a, b)| a < b)
            .collect();
    for (extra, verdict) in [(2, None), (3, Some("3 of 40 different pairs joined"))] {
        let joined = &different[..extra];
        let got = refuses_opposites(|a, b| {
            same.contains(&(a.to_string(), b.to_string()))
                || paraphrases.contains(&(a, b))
                || joined
                    .iter()
                    .any(|(x, y)| (x == a && y == b) || (x == b && y == a))
        });
        match verdict {
            None => assert_eq!(got, Ok(()), "{extra}"),
            Some(v) => assert_eq!(got, Err(v.to_string())),
        }
    }

    // A check right on every pair that still lets a paraphrase reach its line's opposite: in
    // `cluster`, which joins a line to its nearest line's cluster, that is the line joined to it.
    let chained: BTreeSet<(&str, &str)> = fixture["triples"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|t| {
            let (p, o) = (text(t, "paraphrase"), text(t, "opposite"));
            [(p, o), (o, p)]
        })
        .collect();
    let through = refuses_opposites(|a, b| {
        same.contains(&(a.to_string(), b.to_string()))
            || paraphrases.contains(&(a, b))
            || chained.contains(&(a, b))
    })
    .unwrap_err();
    assert_eq!(through.matches("opposite joined").count(), 3, "{through}");
}

/// Why joins are held: at the bound that joins every transcript pair, and at the bounds that
/// join most of them, bge-small joins a line to its opposite. Red once a model keeps every opposite
/// apart at those bounds, which is the time to measure again. Each text is embedded alone: a
/// bge-small score moves by up to about 0.01 with what else is in its batch, so a check judged here
/// must embed the same way when it runs.
#[test]
#[ignore]
fn the_cosine_bound_fails_the_gate() {
    let model = model();
    let fixture = fixture();
    let mut texts = BTreeSet::new();
    for p in fixture["pairs"].as_array().unwrap() {
        texts.extend([text(p, "a"), text(p, "b")]);
    }
    for t in fixture["triples"].as_array().unwrap() {
        texts.extend([text(t, "line"), text(t, "paraphrase"), text(t, "opposite")]);
    }
    let texts: Vec<String> = texts.into_iter().map(String::from).collect();
    let vectors: Vec<Vec<f32>> = texts
        .iter()
        .map(|t| {
            model
                .embed_batch(std::slice::from_ref(t))
                .unwrap()
                .remove(0)
        })
        .collect();
    let of = |t: &str| &vectors[texts.iter().position(|x| x == t).unwrap()];
    let lowest = fixture["pairs"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["same"] == true && text(p, "kinds") == "text-voice")
        .map(|p| cosine(of(text(p, "a")), of(text(p, "b"))))
        .fold(f32::INFINITY, f32::min);
    for bound in [lowest, 0.70, 0.72, 0.74] {
        let failed = refuses_opposites(|a, b| cosine(of(a), of(b)) >= bound).unwrap_err();
        println!("at {bound:.3}:\n{failed}");
        assert!(failed.contains("opposite joined"), "at {bound}: {failed}");
    }
}

/// Prints every pair's score, then Part 3's bar read straight off them: the false joins of the
/// lowest score that joins every typed line and transcript pair, and how many of those pairs the
/// lowest score with at most 2 false joins still joins.
fn against_the_bar(scored: &[(&str, bool, f64)]) {
    println!("kind | same | score");
    for (kind, same, s) in scored {
        println!("{kind} | {same} | {s:.3}");
    }
    let voice: Vec<f64> = scored
        .iter()
        .filter(|(k, s, _)| *k == "text-voice" && *s)
        .map(|(_, _, s)| *s)
        .collect();
    let mut different: Vec<f64> = scored
        .iter()
        .filter(|(_, s, _)| !*s)
        .map(|(_, _, s)| *s)
        .collect();
    different.sort_by(|a, b| b.total_cmp(a));
    let all = voice.iter().copied().fold(f64::INFINITY, f64::min);
    println!(
        "every text-voice pair joins from {all:.3}: {} false joins of {}",
        different.iter().filter(|&&d| d >= all).count(),
        different.len()
    );
    let two = different[2];
    println!(
        "at most 2 false joins above {two:.3}: {} of {} text-voice pairs join",
        voice.iter().filter(|&&v| v > two).count(),
        voice.len()
    );
}

const BOUNDS: [f32; 5] = [0.70, 0.75, 0.80, 0.85, 0.90];
const KINDS: [&str; 3] = ["text-text", "text-voice", "other-language"];

#[test]
#[ignore]
fn measure_join_bound() {
    let model = model();
    let fixture = fixture();
    let pairs = fixture["pairs"].as_array().unwrap();
    let texts: Vec<String> = pairs
        .iter()
        .flat_map(|p| [p["a"].as_str().unwrap(), p["b"].as_str().unwrap()])
        .map(String::from)
        .collect();
    let vectors = model.embed_batch(&texts).unwrap();
    let scored: Vec<(&str, bool, f32)> = pairs
        .iter()
        .zip(vectors.chunks(2))
        .map(|(p, v)| {
            let kind = p["kinds"].as_str().unwrap();
            (kind, p["same"].as_bool().unwrap(), cosine(&v[0], &v[1]))
        })
        .collect();

    println!("bound | kind | same joined | different kept apart");
    for bound in BOUNDS {
        for kind in KINDS {
            let of = |same| {
                scored
                    .iter()
                    .filter(move |(k, s, _)| *k == kind && *s == same)
            };
            let joined = of(true).filter(|(_, _, c)| *c >= bound).count();
            let apart = of(false).filter(|(_, _, c)| *c < bound).count();
            println!(
                "{bound:.2} | {kind} | {joined}/{} | {apart}/{}",
                of(true).count(),
                of(false).count()
            );
        }
    }
    against_the_bar(
        &scored
            .iter()
            .map(|&(k, s, c)| (k, s, f64::from(c)))
            .collect::<Vec<_>>(),
    );

    let mut lines: Vec<String> = Vec::new();
    for w in fixture["writers"].as_array().unwrap() {
        for l in w["lines"].as_array().unwrap() {
            lines.push(l[1].as_str().unwrap().to_string());
        }
    }
    for l in fixture["quiet"].as_array().unwrap() {
        lines.push(l[1].as_str().unwrap().to_string());
    }
    let started = Instant::now();
    for batch in lines.chunks(32) {
        model.embed_batch(batch).unwrap();
    }
    let per_thousand = started.elapsed().as_secs_f64() * 1000.0 / lines.len() as f64;
    println!(
        "embedding: {} lines in batches of 32, {per_thousand:.2} s per thousand",
        lines.len()
    );
}

/// brain's other bundled model, the search reranker, a cross-encoder trained to say whether a
/// passage answers a query. It scores a pair, not a line, so each pair is scored both ways and
/// the lower kept: a join needs each side to take the other.
#[test]
#[ignore]
fn measure_join_bound_reranker() {
    embed::runtime().unwrap();
    let pairs = fixture()["pairs"].as_array().unwrap().clone();
    let one_way = |q: &str, d: &str| rerank(q, &[(String::new(), d.to_string())], 1)[0].score;
    let started = Instant::now();
    let scored: Vec<(&str, bool, f64)> = pairs
        .iter()
        .map(|p| {
            let (a, b) = (p["a"].as_str().unwrap(), p["b"].as_str().unwrap());
            (
                p["kinds"].as_str().unwrap(),
                p["same"].as_bool().unwrap(),
                one_way(a, b).min(one_way(b, a)),
            )
        })
        .collect();
    println!(
        "scoring: {} pairs both ways, {:.2} ms a pair",
        pairs.len(),
        started.elapsed().as_secs_f64() * 1000.0 / pairs.len() as f64
    );
    against_the_bar(&scored);
}
