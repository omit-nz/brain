//! Measurements on the bundled model, run by hand: they load the model from the directory
//! `BRAIN_TEST_MODEL` names, with `ORT_DYLIB_PATH` set, and print tables; nothing is asserted.

use std::path::PathBuf;
use std::time::Instant;

use brain_index::embed;
use ll_core::embed::EmbeddingProvider;
use ll_core::models::bge_small::BgeSmallProvider;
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
    println!("kind | same | cosine");
    for (kind, same, c) in &scored {
        println!("{kind} | {same} | {c:.3}");
    }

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
