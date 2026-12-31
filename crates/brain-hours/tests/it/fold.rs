//! What a name is found beside, held as it was before the word rules moved.

use brain_hours::{AppType, Directory, Rule, Signals, classify};

use crate::classify::{client, placed, seg};

/// A sign typed against a name is read as part of the word or dropped as an accent is, and no
/// second reading is tried.
#[test]
fn a_sign_beside_a_name_matches_as_it_did() {
    let dir = Directory {
        clients: vec![
            client("a", "Acme"),
            client("s", "Studio"),
            client("s5", "Studio 5"),
        ],
        projects: Vec::new(),
    };
    for (title, client) in [
        ("Acme\u{2122} plan", None),
        ("Studio\u{2464}", None),
        ("Studio5\u{fe0f}\u{20e3}", None),
        ("Acme\u{20e3} plan", Some("a")),
    ] {
        let seg = seg(AppType::Other, title, "", 0, 1);
        let want = client
            .map(|c| placed(c, None, Rule::Title))
            .unwrap_or_default();
        assert_eq!(classify(&seg, &dir, &Signals::default()), want, "{title}");
    }
}
