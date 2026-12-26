//! A text of Zernio's that looks like it holds a key costs its own cell of the note, never the
//! week. Every value is invented, as in `tests`; a key shape is put together at run time.

use brain_note::holds_secret;

use super::tests::{ACCOUNTS, Fake, NATIVE_IG, P1_NUMBERS, POSTS_1, chosen, fake, note_text, run};
use super::tests_run::Home;

const OUT: &str = "left out, it looks like it holds a key";

/// `fake()` with `content` as the text of booked p1, which is on Instagram and YouTube.
fn captioned(content: &str) -> Fake {
    let posts = POSTS_1.replace("Planting the | winter beds today", content);
    assert!(posts.contains(content));
    fake().on("/posts?limit=100&page=1&includeHidden=true", 200, &posts)
}

/// Pulls `t` as the command does and gives the note written and what was said.
fn written(t: &Fake) -> (String, String) {
    let home = Home::new(true);
    let ran = home.pull(t);
    ran.result.unwrap();
    assert!(ran.said.contains("2026-W51.md: written"), "{}", ran.said);
    assert_eq!(ran.indexed, [true]);
    (std::fs::read_to_string(home.note()).unwrap(), ran.said)
}

/// The rows of p1 have its caption left out and every number, and the other posts are whole.
fn only_the_caption_is_out(text: &str, said: &str) {
    for row in [
        format!("| instagram | booked | @garden.notes | {OUT} | 42 | 5 | no data | 610 | 7 |"),
        format!(
            "| youtube | booked | Garden Notes Video | {OUT} | 9 | 0 | 233 | no data | no data |"
        ),
        "| Seed swap this weekend | pending |".into(),
        "| Frost on the kale this morning | 30 | 2 |".into(),
    ] {
        assert!(text.contains(&row), "{row:?} not in {text}");
    }
    let line = "Left out of this pull's note: 2 text(s) from Zernio that look like they hold a \
                key. The numbers stay.";
    assert_eq!(said.lines().filter(|l| *l == line).count(), 1, "{said}");
}

#[test]
fn a_caption_that_opens_with_a_name_and_a_word_costs_its_cell_alone() {
    let (text, said) = written(&captioned("The secret: patience! And water, every day"));
    only_the_caption_is_out(&text, &said);
}

#[test]
fn a_caption_with_a_name_and_a_word_in_its_middle_costs_its_cell_alone() {
    let (text, said) = written(&captioned("Slow beds. The secret: patience! Then wait"));
    only_the_caption_is_out(&text, &said);
}

#[test]
fn a_caption_that_ends_in_a_name_and_a_word_costs_its_cell_alone() {
    let (text, said) = written(&captioned("What we learned. The secret: patience"));
    only_the_caption_is_out(&text, &said);
}

#[test]
fn a_caption_with_a_key_is_left_out_and_the_other_posts_stay() {
    let key = format!("sk-{}", "a1B2c3D4e5".repeat(4));
    let (text, said) = written(&captioned(&format!("my key is {key}")));
    only_the_caption_is_out(&text, &said);
    assert!(!text.contains("sk-") && !text.contains("a1B2"), "{text}");
}

#[test]
fn a_handle_that_ends_in_a_name_stands_beside_its_count() {
    for handle in ["@topsecret", "@garden_token", "@password", "@my.api_key"] {
        let accounts = ACCOUNTS.replace("@garden.notes", handle);
        let (text, said) = written(&fake().on("/accounts", 200, &accounts));
        assert!(
            text.contains(&format!("- instagram {handle}, followers 1520\n")),
            "{text}"
        );
        assert!(
            text.contains(&format!(
                "| {handle} | Planting the / winter beds today | 42 |"
            )),
            "{text}"
        );
        assert!(!text.contains(OUT) && !said.contains("Left out"), "{said}");
    }
}

#[test]
fn two_cells_that_look_harmless_alone_cost_one_of_them() {
    assert!(!holds_secret("- secret: Garden, followers no data"));
    assert!(!holds_secret("- youtube patience99, followers no data"));
    let accounts = ACCOUNTS
        .replace(
            r#""_id":"acc_yt","platform":"youtube""#,
            r#""_id":"acc_yt","platform":"secret:""#,
        )
        .replace("Garden Notes Video", "patience99");
    let (text, said) = written(&fake().on("/accounts", 200, &accounts));
    assert!(
        text.contains(&format!("- secret: {OUT}, followers no data\n")),
        "{text}"
    );
    // The name is left out where it stands beside the platform; its row holds it.
    assert!(text.contains("| patience99 | Planting the"), "{text}");
    assert!(
        said.contains("Left out of this pull's note: 1 text(s)"),
        "{said}"
    );
}

#[test]
fn a_reason_that_ends_in_a_name_is_not_joined_to_the_next_line() {
    // Alone on its line the reason is harmless: the line under it opens with a date.
    let reason = "Reconnect with a new token:";
    assert!(!holds_secret(&format!("Zernio says: {reason}")));
    let numbers = P1_NUMBERS
        .replace(r#""syncStatus":"synced""#, r#""syncStatus":"unavailable""#)
        .replace(
            r#""errorMessage":null"#,
            &format!(r#""errorMessage":"{reason}""#),
        );
    let (text, _) = written(&fake().on("/analytics?postId=p1", 200, &numbers));
    assert!(text.contains(&format!("Zernio says: {OUT}\n")), "{text}");
    assert!(text.contains("| 30 | 2 |"), "{text}");
}

#[test]
fn an_id_that_looks_like_a_key_is_left_out_of_the_list_it_is_in() {
    let mut ticked = chosen();
    ticked.push("secret:patience99".into());
    ticked.push("acc_gone".into());
    let text = note_text(&run(&fake(), &ticked));
    assert!(!holds_secret(&text), "{text}");
    assert!(
        text.contains(&format!(
            "no longer shows 2 ticked account(s): {OUT}, acc_gone. Run"
        )),
        "{text}"
    );
}

#[test]
fn no_mix_of_zernios_texts_withholds_the_week() {
    let nasty = [
        "@topsecret",
        "token:",
        "patience99",
        "'patience99",
        "password: ```sh",
        "secret: 'a b",
        "Authorization: Basic",
        "dXNlcjpwYXNzd29yZA==",
        "Bearer",
        "https://me:hunter22@example.invalid",
        "-----BEGIN PRIVATE KEY-----",
        "> token: |",
    ];
    for (i, name) in nasty.iter().enumerate() {
        for (j, text) in nasty.iter().enumerate() {
            let other = nasty[(i + j) % nasty.len()];
            let accounts = ACCOUNTS
                .replace("@garden.notes", name)
                .replace("Garden Notes Video", text)
                .replace(
                    r#""_id":"acc_yt","platform":"youtube""#,
                    &format!(r#""_id":"acc_yt","platform":"{other}""#),
                );
            let posts = POSTS_1
                .replace("Planting the | winter beds today", text)
                .replace("Seed swap this weekend", name);
            let native = NATIVE_IG.replace("Frost on the kale this morning", other);
            let numbers = P1_NUMBERS
                .replace(r#""syncStatus":"synced""#, r#""syncStatus":"unavailable""#)
                .replace(
                    r#""errorMessage":null"#,
                    &format!(r#""errorMessage":"{text}""#),
                );
            let quota = format!(r#"{{"details":{{"quotaExhausted":true,"resetsAt":"{other}"}}}}"#);
            let t = fake()
                .on("/accounts", 200, &accounts)
                .on("/posts?limit=100&page=1&includeHidden=true", 200, &posts)
                .on("/analytics?postId=p1", 200, &numbers)
                .on("/analytics?postId=p2", 429, &quota)
                .on_v2(
                    "/external-posts?accountId=acc_ig&includeZernioPosts=true&limit=100",
                    200,
                    &native,
                );
            let mut ticked = chosen();
            ticked.extend([text.to_string(), other.to_string()]);
            let note = note_text(&run(&t, &ticked));
            assert!(!holds_secret(&note), "{name:?} {text:?} {other:?}: {note}");
        }
    }
}

/// A refusal and a quota's time that both read `text` are left out of the note, and of what is
/// said, as Zernio sent them.
fn left_out_of_a_refusal_and_a_quotas_time(text: &str, part: &str) {
    let refused = format!(r#"{{"error":"{text}"}}"#);
    let quota = format!(r#"{{"details":{{"quotaExhausted":true,"resetsAt":"{text}"}}}}"#);
    for (status, body, line) in [
        (500, &refused, format!("p1: Zernio answered 500: {OUT}\n")),
        (
            429,
            &quota,
            format!("try again after {OUT} to read the rest."),
        ),
    ] {
        let (note, said) = written(&fake().on("/analytics?postId=p1", status, body));
        assert!(!note.contains(part) && !said.contains(part), "{note}{said}");
        assert!(note.contains(&line), "{line:?} not in {note}");
        assert!(said.contains("Left out of this pull's note: "), "{said}");
    }
}

#[test]
fn a_refusal_or_a_quotas_time_is_asked_before_the_tables_marks_change_it() {
    left_out_of_a_refusal_and_a_quotas_time("the password: Kx9v[7Qz2] was refused", "Kx9v");
}

#[test]
fn a_refusal_or_a_quotas_time_is_asked_before_the_cut_goes_through_a_key() {
    // 300 characters are shown: the cut falls in the made up key.
    let key = format!("ghp_{}", "a1B2c3D4e5F6".repeat(3));
    let text = format!("{} {key} was refused", "word ".repeat(53).trim_end());
    left_out_of_a_refusal_and_a_quotas_time(&text, "ghp_");
}
