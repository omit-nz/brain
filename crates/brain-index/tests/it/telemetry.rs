//! ONNX Runtime's telemetry is off before any model loads. Only Microsoft's Windows builds report,
//! so no behaviour shows it elsewhere; the table of C functions the ort crate calls does. These
//! count the two telemetry calls in it, and need ONNX Runtime.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use brain_index::rerank::{CoreMlReranker, LocalReranker};
use ort::sys::{ORT_API_VERSION, OrtApi, OrtApiBase, OrtEnv, OrtStatusPtr};

type Telemetry = unsafe extern "system" fn(*const OrtEnv) -> OrtStatusPtr;

static DISABLE: OnceLock<Telemetry> = OnceLock::new();
static TURNED_OFF: AtomicUsize = AtomicUsize::new(0);
static TURNED_ON: AtomicUsize = AtomicUsize::new(0);

unsafe extern "system" fn off(env: *const OrtEnv) -> OrtStatusPtr {
    TURNED_OFF.fetch_add(1, Ordering::SeqCst);
    // SAFETY: the runtime's own function, given what it was called with.
    unsafe { DISABLE.get().unwrap()(env) }
}

/// Counts the call and turns telemetry off all the same, so no test run turns it on.
unsafe extern "system" fn on(env: *const OrtEnv) -> OrtStatusPtr {
    TURNED_ON.fetch_add(1, Ordering::SeqCst);
    // SAFETY: as `off`.
    unsafe { DISABLE.get().unwrap()(env) }
}

/// Gives the ort crate the runtime's table with the telemetry calls counted. Takes effect only
/// before anything else in this process uses ONNX Runtime; nextest gives each test its own.
fn watch() {
    let path = std::env::var_os("ORT_DYLIB_PATH")
        .expect("set ORT_DYLIB_PATH (scripts/fetch-ort.sh); CI does");
    // SAFETY: the library `embed::runtime` and the ort crate load from the same path.
    let lib = unsafe { libloading::Library::new(path) }.unwrap();
    // SAFETY: `OrtGetApiBase` and `GetApi` are ONNX Runtime's C entry points, as the ort crate
    // calls them.
    let mut api: OrtApi = unsafe {
        let base = lib
            .get::<unsafe extern "C" fn() -> *const OrtApiBase>(b"OrtGetApiBase")
            .unwrap()();
        (*((*base).GetApi)(ORT_API_VERSION)).clone()
    };
    // The table points into the library, so it stays loaded.
    std::mem::forget(lib);
    DISABLE.set(api.DisableTelemetryEvents).unwrap();
    api.DisableTelemetryEvents = off;
    api.EnableTelemetryEvents = on;
    assert!(ort::set_api(api), "ONNX Runtime was used before the watch");
}

/// How often telemetry was turned off, and on.
fn calls() -> (usize, usize) {
    (
        TURNED_OFF.load(Ordering::SeqCst),
        TURNED_ON.load(Ordering::SeqCst),
    )
}

#[test]
fn the_reranker_loads_with_telemetry_off() {
    watch();
    LocalReranker::load(1).unwrap();
    assert_eq!(calls(), (1, 0));
}

/// The environment is made by the first session, so the Core ML load has its own way to make it
/// before brain has said how.
#[test]
fn the_core_ml_reranker_loads_with_telemetry_off() {
    watch();
    let dir = tempfile::tempdir().unwrap();
    // No model is there: the environment is made before the file is read.
    let loaded = CoreMlReranker::load(&dir.path().join("none.onnx"), &dir.path().join("cache"));
    assert!(loaded.is_err());
    assert_eq!(calls(), (1, 0));
}
