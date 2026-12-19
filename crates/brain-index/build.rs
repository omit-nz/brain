//! Fetches the cross-encoder that `src/rerank.rs` compiles in. The pins, the file names and the
//! environment variables are ll-core's, so one model cache and one override serve both builds.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

use sha2::{Digest, Sha256};

/// Xenova/ms-marco-MiniLM-L-6-v2 at one commit, since `main` can be exported again with other bytes.
const PINNED: &str = "https://huggingface.co/Xenova/ms-marco-MiniLM-L-6-v2/resolve/a09144355adeed5f58c8ed011d209bf8ee5a1fec";

fn main() {
    // What a static libcrypto takes from Windows, which libsqlite3-sys does not name.
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        for lib in ["crypt32", "user32", "advapi32", "ws2_32"] {
            println!("cargo:rustc-link-lib=dylib={lib}");
        }
    }
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-env-changed=LL_MODEL_CACHE_DIR");
    place(
        "onnx/model_quantized.onnx",
        "reranker.onnx",
        "LL_RERANKER_MODEL_PATH",
        "e9d8ebf845c413e981c175bfe49a3bfa9b3dcce2a3ba54875ee5df5a58639fbe",
    );
    place(
        "tokenizer.json",
        "reranker_tokenizer.json",
        "LL_RERANKER_TOKENIZER_PATH",
        "d241a60d5e8f04cc1b2b3e9ef7a4921b27bf526d9f6050ab90f9267a1f9e5c66",
    );
}

/// Puts `name` in `OUT_DIR`: the file the variable `named` names, taken as it is since the builder
/// chose those bytes, or else the pinned `remote`, kept in the model cache when there is one.
fn place(remote: &str, name: &str, named: &str, sha256: &str) {
    println!("cargo::rerun-if-env-changed={named}");
    let set = |var| {
        env::var_os(var)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));
    let from = set(named).unwrap_or_else(|| {
        let cache = set("LL_MODEL_CACHE_DIR").unwrap_or_else(|| out.join("models"));
        fs::create_dir_all(&cache).expect("make the model cache");
        let held = cache.join(name);
        if !is(&held, sha256) {
            download(&format!("{PINNED}/{remote}"), &held, sha256);
        }
        held
    });
    fs::copy(&from, out.join(name)).unwrap_or_else(|e| panic!("{}: {e}", from.display()));
}

fn download(url: &str, to: &Path, sha256: &str) {
    // A name of its own: ll-core's build script fetches the same file into the same cache, and
    // may run at the same time, as may another build.
    let part = to.with_extension(format!("brain-{}", std::process::id()));
    // HuggingFace answers 429 under many CI builds at once, which curl waits out.
    let status = Command::new("curl")
        .args(["-fsSL", "--retry", "8", "--retry-all-errors", "-o"])
        .arg(&part)
        .arg(url)
        .status()
        .expect("run curl");
    let pinned = status.success() && is(&part, sha256);
    if !pinned {
        let _ = fs::remove_file(&part);
    }
    assert!(status.success(), "curl could not fetch {url}: {status}");
    assert!(pinned, "{url} is not the pinned file");
    // Windows refuses to replace a file another build holds open: its copy serves as well.
    if let Err(e) = fs::rename(&part, to) {
        let _ = fs::remove_file(&part);
        assert!(is(to, sha256), "move the download into place: {e}");
    }
}

/// Whether the file at `path` holds the pinned bytes.
fn is(path: &Path, sha256: &str) -> bool {
    fs::read(path).is_ok_and(|bytes| {
        let digest: String = Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        digest == sha256
    })
}
