//! The second read of the scrub: each test here printed a secret, or hid a name, before its fix.

use brain_screen::{scrub_title, scrub_url};

/// Every address and title given keeps `secret` out of what it prints.
fn hides(secret: &str, urls: &[&str], titles: &[&str]) {
    let mut bad = Vec::new();
    for u in urls {
        let o = scrub_url(u);
        if o.contains(secret) {
            bad.push(format!("url {u:?} -> {o:?}"));
        }
    }
    for t in titles {
        let o = scrub_title(t);
        if o.contains(secret) {
            bad.push(format!("title {t:?} -> {o:?}"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn a_query_or_fragment_on_a_bare_host_is_never_the_host() {
    for u in [
        "http://localhost:3000?k=y@hunter2",
        "http://localhost:3000#k=y@hunter2",
        "https://a.example?next=http://u:p@hunter2",
        "https://a.example#next=http://u:p@hunter2",
        "redis://cache.internal:6379?k=y@hunter2",
        "ws://localhost:3000?k=y@hunter2",
    ] {
        hides("hunter2", &[u], &[u]);
    }
}

#[test]
fn an_email_in_a_path_keeps_the_cut() {
    for u in [
        "http://localhost:3000/reset/u@a.example/magic123",
        "https://a.example:8080/verify/u@b.example/magic123",
        "https://a.example/invite/id:42@b.example/magic123",
    ] {
        hides("magic123", &[u], &[u]);
    }
}

#[test]
fn a_second_at_means_the_first_opened_no_path() {
    for u in [
        "postgres://admin:1234/@hunter2@db.example.com/app",
        "postgres://admin:1234/x/@hunter2@db.example.com/app",
    ] {
        hides("hunter2", &[u], &[u]);
    }
}

#[test]
fn a_page_inside_a_path_is_cut() {
    for u in [
        "https://a.example/data:,Sekrit9x",
        "https://a.example/data:text/plain,Sekrit9x",
        "https://a.example/javascript:a=Sekrit9x",
    ] {
        hides("Sekrit9x", &[u], &[u]);
    }
}

#[test]
fn a_code_in_a_path_is_cut() {
    for u in [
        "https://a.example/otp/482913",
        "https://a.example/code/482913",
        "https://a.example/pin/482913",
    ] {
        hides("482913", &[u], &[u]);
    }
    let u = "https://a.example/2fa/482-913";
    hides("482-913", &[u], &[u]);
}

#[test]
fn a_key_across_path_segments_is_cut() {
    let u = "https://a.example/qZ7rT2vLxKpWm/M3nB8dQ/fH6jYcRtUwsXMPLK";
    hides("fH6jYcRtUwsXMPLK", &[u], &[u]);
}

#[test]
fn a_code_or_card_running_out_of_an_address_is_not_half_printed() {
    hides("482", &[], &["https://a.example/code/482 913"]);
    hides("4111", &[], &["https://a.example/4111 1111 1111 1111"]);
}

#[test]
fn userinfo_before_a_compound_scheme_goes() {
    hides(
        "hunter2",
        &[],
        &[
            "admin:hunter2@jdbc:postgresql://db/app",
            "admin:hunter2@my_app://db/app",
        ],
    );
}

#[test]
fn escaped_json_is_an_assignment() {
    for t in [
        r#"{\"password\": \"hunter2\"}"#,
        r#"{\"api_key\": \"hunter2\"}"#,
        r#"{\"token\": \"hunter2\"}"#,
        r#"{\"secret\": \"hunter2\"}"#,
    ] {
        hides("hunter2", &[], &[t]);
    }
    hides("words", &[], &[r#"{\"password\": \"two words\"}"#]);
    hides("secret", &[], &[r#"password=\"my secret\""#]);
}

#[test]
fn a_space_after_view_source_is_still_a_page() {
    hides(
        "secretpage",
        &[
            "view-source: data:text/html,secretpage",
            "view-source: javascript:alert('secretpage')",
        ],
        &[],
    );
}

#[test]
fn a_space_before_the_comma_is_still_a_page() {
    hides("aGVsbG8", &[], &["data:text/plain ;base64,aGVsbG8="]);
    hides(
        "secretpage",
        &[],
        &[
            "data:text/plain;charset=utf-8 ,secretpage",
            "data:text/plain ,secretpage",
        ],
    );
}

#[test]
fn no_port_is_past_the_last_port() {
    let u = "postgres://admin:987654321/db";
    hides("987654321", &[u], &[u]);
    let u = "postgres://admin:70000/db";
    hides("70000", &[u], &[u]);
}

#[test]
fn no_port_has_a_leading_zero() {
    hides("04821", &["http://otp:04821"], &["http://otp:04821"]);
}

#[test]
fn a_page_in_a_query_still_takes_the_rest_of_its_line() {
    // Kept as it is, by ruling: text after an address with a page in its query goes with it.
    let t = "https://a.example/?u=data:text/plain,hunter2 words";
    assert!(!scrub_title(t).contains("words"));
}

#[test]
fn an_encoded_or_template_call_is_a_page() {
    hides(
        "hunter2",
        &[],
        &[
            "javascript:alert%28%27hunter2%27%29",
            "javascript:alert`hunter2`",
        ],
    );
}

#[test]
fn a_space_before_an_address_is_trimmed() {
    assert_eq!(
        scrub_url(" https://a.example/docs"),
        "https://a.example/docs"
    );
}

#[test]
fn a_capitalised_compound_is_a_name() {
    let t = "/Users/x/QuietHarbor/tidepool/pull/2957";
    assert_eq!(scrub_title(t), t);
}

#[test]
fn doubled_separators_do_not_make_a_name() {
    let t = "Xk92---Qp47--Lm83--Zv15--Bn64--Wd30--Ht56--Jc71--Rf28--Gs94";
    hides("Qp47", &[], &[t]);
}
