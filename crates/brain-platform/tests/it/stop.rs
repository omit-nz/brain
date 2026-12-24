//! The stop signals can be listened for on every system, and nothing is heard until one is sent.

use std::time::Duration;

#[test]
fn asked_listens_and_waits_until_something_asks() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .enable_time()
        .build()
        .unwrap();
    runtime.block_on(async {
        let asked = brain_platform::stop::asked().unwrap();
        let waited = tokio::time::timeout(Duration::from_millis(200), asked).await;
        assert!(waited.is_err(), "heard a stop nothing sent");
    });
}
