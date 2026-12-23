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
        "http://a.example:99999?k=y@hunter2",
        "http://a.example:?k=y@hunter2",
        "http://a.example:080#k=y@hunter2",
        "http://?k=y:z@hunter2",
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
        "http://localhost:99999/reset/u@a.example/magic123",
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
fn an_encoded_code_or_card_in_a_path_is_cut() {
    let u = "https://a.example/code/482+913";
    hides("913", &[u], &[u]);
    let u = "https://a.example/card/4111%201111%201111%201111";
    hides("4111", &[u], &[u]);
    // An encoded `/` is no new segment, so the cut lands where the code is.
    let u = "https://a.example/docs%2Fguide/code/482913";
    hides("482913", &[u], &[u]);
    // A no break space, encoded, joins a code or a card as a space does.
    let u = "https://a.example/code/482%C2%A0913";
    hides("913", &[u], &[u]);
    let u = "https://a.example/card/4111%C2%A01111%C2%A01111%C2%A01111";
    hides("4111", &[u], &[u]);
    // A sign is no hex digit, so `%+4` is no byte and keeps its digit.
    let u = "https://a.example/code/%+4829";
    hides("4829", &[u], &[u]);
    let u = "https://a.example/card/%+4111%201111%201111%201111";
    hides("1111", &[u], &[u]);
}

#[test]
fn a_key_with_a_plus_across_segments_is_cut() {
    let u = "https://a.example/Ab3dEf+Gh7Jk/Lm9Np+Qr2St";
    hides("Lm9Np", &[u], &[u]);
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
fn a_word_glued_to_an_address_by_a_colon_still_names_its_value() {
    for (secret, t) in [
        ("hunter2", "password:https://a.example/login hunter2"),
        ("swordfish9", "token:http://a.example swordfish9"),
        ("hunter2", "pwd:ssh://a.example hunter2"),
        ("zebra77", "api_key:https://a.example zebra77"),
        ("hunter2", "password :https://a.example hunter2"),
        ("correct", "password:myapp://x correct horse"),
        ("482913", "code:https://a.example/a/b/c/d/e/f/g 482913"),
        ("482913", "OTP 482913:myapp://open"),
        ("482913", "Your code is 482913:https://a.example/x"),
        (
            "abcdefghij",
            "Authorization:https://a.example Basic abcdefghij",
        ),
        ("zebra77", "API/token:https://a.example zebra77"),
        (
            "hunter2",
            "Settings/password:https://a.example/login hunter2",
        ),
        ("hunter2", "u:p@password:https://a.example hunter2"),
        (
            "abcdefghij",
            "x/Authorization:https://a.example Basic abcdefghij",
        ),
        ("hunter2", "a/data:password:https://a.example hunter2"),
        ("hunter2", "a/javascript:token:ssh://localhost hunter2"),
    ] {
        hides(secret, &[], &[t]);
    }
    // Userinfo glued by a `/` before a compound scheme still goes with the address.
    hides("hunter2", &[], &["admin:hunter2/jdbc:postgresql://db/app"]);
}

#[test]
fn a_bracketed_host_is_never_the_userinfo() {
    for u in [
        "http://[::1]:3000?k=y@hunter2",
        "http://[2001:db8::1]#k=y@hunter2",
        "http://[::1]:99999?k=y@hunter2",
    ] {
        hides("hunter2", &[u], &[u]);
    }
    let u = "http://[::1]:3000/reset/u@a.example/magic123";
    hides("magic123", &[u], &[u]);
}

#[test]
fn a_name_no_host_could_have_is_userinfo() {
    assert_eq!(
        scrub_url("postgres://u!x:12/ss@db/app"),
        "postgres://db/app"
    );
}

#[test]
fn a_scheme_head_does_not_push_a_code_word_out() {
    for t in [
        "code for the new admin:pw@jdbc:postgresql://db 482913",
        "code for the new a/b/jdbc:postgresql://db 482913",
        // Address heads spend none of the six words before a code, wherever they are.
        "x/otp:https://a.example one two three a/data:q:ssh://h 482913",
        "x/otp:https://a.example one two three a/javascript:q:ssh://h 482913",
        "x/otp:https://a.example one two three admin:pw@jdbc:postgresql://db 482913",
    ] {
        hides("482913", &[], &[t]);
    }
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
fn a_signed_number_is_no_port() {
    hides("4821", &["http://otp:+4821"], &["http://otp:+4821"]);
}

#[test]
fn a_page_in_a_query_still_takes_the_rest_of_its_line() {
    // Kept as it is, by ruling: text after an address with a page in its query goes with it.
    let t = "https://a.example/?u=data:text/plain,hunter2 words";
    assert!(!scrub_title(t).contains("words"));
}

#[test]
fn a_word_ending_in_data_is_no_page() {
    let u = "https://a.example/metadata:v2/items";
    assert_eq!(scrub_url(u), u);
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
fn capitals_close_together_are_not_a_name() {
    for t in [
        "/x/QxRtBvNm-KwZpLsDh-4821",
        "/x/KQXrtvBNMwzab-TRLpk-4821",
        "/x/KqzVbn-TrwPlm-XcvHjk-4821",
        // One letter after a capital, and capitals together past the first, even with vowels.
        "/x/KaRoBeNu-KiZoLaDe-4821",
        "/x/KQXaebvBNMwozab-TRLpek-4821",
    ] {
        assert_eq!(scrub_title(t), "/[SECRET]", "{t}");
    }
}

#[test]
fn doubled_separators_do_not_make_a_name() {
    let t = "Xk92---Qp47--Lm83--Zv15--Bn64--Wd30--Ht56--Jc71--Rf28--Gs94";
    hides("Qp47", &[], &[t]);
}

#[test]
fn an_address_may_start_the_title_or_follow_a_space_a_bracket_or_a_quote() {
    for t in [
        "https://a.example/docs",
        "see https://a.example/docs",
        "see (https://a.example/docs)",
        "see [https://a.example/docs]",
        "see \"https://a.example/docs\"",
        "see 'https://a.example/docs'",
        "see \u{201c}https://a.example/docs\u{201d}",
        "see (\"https://a.example/docs\")",
    ] {
        assert!(!brain_screen::glued_address(t), "{t}");
        assert_eq!(scrub_title(t), t);
    }
    // Read as before: what an allowed address holds is still cut.
    assert_eq!(
        scrub_title("open (https://u:p@a.example/reset/8d7f6a) now"),
        "open (https://a.example/reset) now"
    );
}

#[test]
fn a_word_glued_before_an_address_hides_the_title() {
    for t in ["seehttps://a.example/x", "go2ssh://h"] {
        assert!(brain_screen::glued_address(t), "{t}");
        assert_eq!(scrub_title(t), "[SECRET]");
    }
    // A scheme of its own, or one joined by a mark, is not a word run into one.
    for t in ["sftp://h/x", "git+ssh://h/x"] {
        assert!(!brain_screen::glued_address(t), "{t}");
    }
}

#[test]
fn every_glued_shape_found_hides_the_title() {
    for t in [
        "password:https://a.example/login hunter2",
        "password :https://a.example hunter2",
        "token:http://a.example swordfish9",
        "API/token:https://a.example zebra77",
        "Settings/password:https://a.example/login hunter2",
        "u:p@password:https://a.example hunter2",
        "a/data:password:https://a.example hunter2",
        "a/javascript:token:ssh://localhost hunter2",
        "x/Authorization:https://a.example Basic abcdefghij",
        "OTP 482913:myapp://open",
        "Your code is 482913:https://a.example/x",
        "admin:hunter2@jdbc:postgresql://db/app",
        "admin:hunter2/jdbc:postgresql://db/app",
        "admin:hunter2@my_app://db/app",
        "code for the new admin:pw@jdbc:postgresql://db 482913",
        "x/otp:https://a.example one two three a/data:q:ssh://h 482913",
        "x/otp:https://a.example one two three admin:pw@jdbc:postgresql://db 482913",
        "password=abc://hunter2",
        "a/data:,hunter2",
        "view-source:https://a.example/x?token=hunter2",
        "URL:https://a.example/x",
    ] {
        assert!(brain_screen::glued_address(t), "{t}");
        assert_eq!(scrub_title(t), "[SECRET]", "{t}");
    }
}
