use crate::{scrub_text, scrub_title, scrub_url};
use std::path::Path;

#[test]
fn cards_need_a_valid_luhn_sum() {
    assert_eq!(
        scrub_text("card 4111 1111 1111 1111 ok", false),
        "card [CARD] ok"
    );
    assert_eq!(
        scrub_text("4111 1111 1111 1112", false),
        "4111 1111 1111 1112"
    );
    assert_eq!(scrub_text("4111-1111-1111-1111", false), "[CARD]");
    assert_eq!(scrub_text("4111111111111111", false), "[CARD]");
    assert_eq!(
        scrub_text("ref 12 4111 1111 1111 1111", false),
        "ref 12 [CARD]"
    );
}

#[test]
fn known_prefixes_are_secrets() {
    assert_eq!(
        scrub_text("key sk-ant-api03-abcDEF123456789xyz", false),
        "key [SECRET]"
    );
    for t in [
        "ghp_aB3dE5gH7jK9mN1pQ3rS5tU7vW9xY1zA3",
        "xoxb-1234-5678-abcdEFGH",
        "AKIAIOSFODNN7EXAMPLE",
        "sk_live_51HxYz",
        "sk_test_51HxYz",
        "rk_live_51HxYz",
    ] {
        assert_eq!(scrub_text(t, false), "[SECRET]");
    }
    assert_eq!(
        scrub_text("see ~/dev/task-runner-notes.md", false),
        "see ~/dev/task-runner-notes.md"
    );
}

#[test]
fn long_hex_and_high_entropy_runs_are_secrets() {
    assert_eq!(scrub_text(&"a1".repeat(16), false), "[SECRET]");
    assert_eq!(scrub_text(&"0f".repeat(32), false), "[SECRET]");
    assert_eq!(
        scrub_text("aws_secret wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY", false),
        "aws_secret [SECRET]"
    );
    assert_eq!(
        scrub_text("token dGhpcyBpcyBhIHNlY3JldCt2YWx1ZS9oZXJl==", false),
        "token [SECRET]"
    );
    assert_eq!(scrub_text("id 9fK2xQ7mP4vL8nR3zT6w", false), "id [SECRET]");
    assert_eq!(
        scrub_text("getUserAccountSettings", true),
        "getUserAccountSettings"
    );
    assert_eq!(
        scrub_text("/Users/robin/dev/omit-screen-context", false),
        "/Users/robin/dev/omit-screen-context"
    );
}

#[test]
fn strict_lowers_the_entropy_bar() {
    let t = "aB3dEfGhaB3dEfGhaB3d";
    assert_eq!(scrub_text(t, false), t);
    assert_eq!(scrub_text(t, true), "[SECRET]");
}

#[test]
fn private_keys_go_whole() {
    assert_eq!(
        scrub_text(
            "-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n-----END OPENSSH PRIVATE KEY-----",
            false
        ),
        "[SECRET]"
    );
    assert_eq!(
        scrub_text(
            "a\n-----BEGIN RSA PRIVATE KEY-----\nabc\n-----END RSA PRIVATE KEY-----\nb",
            false
        ),
        "a\n[SECRET]\nb"
    );
    assert_eq!(
        scrub_text("x -----BEGIN PRIVATE KEY-----\nabc", false),
        "x [SECRET]"
    );
    assert_eq!(
        scrub_text(
            "-----BEGIN CERTIFICATE-----\nabc\n-----END CERTIFICATE-----",
            false
        ),
        "-----BEGIN CERTIFICATE-----\nabc\n-----END CERTIFICATE-----"
    );
}

#[test]
fn assignments_hide_the_value_only() {
    assert_eq!(
        scrub_text("DATABASE_PASSWORD=hunter2", false),
        "DATABASE_PASSWORD=[SECRET]"
    );
    assert_eq!(
        scrub_text(r#""password": "hunter2", "user": "bob""#, false),
        r#""password": "[SECRET]", "user": "bob""#
    );
    assert_eq!(
        scrub_text("api_token: 'a b c'", false),
        "api_token: '[SECRET]'"
    );
    assert_eq!(scrub_text("password=", false), "password=");
    assert_eq!(scrub_text("user=bob", false), "user=bob");
    assert_eq!(
        scrub_text("Authorization: Bearer abc123def456", false),
        "Authorization: Bearer [SECRET]"
    );
}

#[test]
fn jwts_are_secrets() {
    assert_eq!(
        scrub_text("eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.c2lnbmF0dXJl", false),
        "[SECRET]"
    );
}

#[test]
fn one_time_codes_need_a_code_word_nearby() {
    assert_eq!(
        scrub_text("Your verification code is 482913", false),
        "Your verification code is [CODE]"
    );
    assert_eq!(
        scrub_text("invoice 482913 paid", false),
        "invoice 482913 paid"
    );
    assert_eq!(
        scrub_text("Your code is 482913.", false),
        "Your code is [CODE]."
    );
    assert_eq!(
        scrub_text("482913 is your Acme login code", false),
        "[CODE] is your Acme login code"
    );
    assert_eq!(scrub_text("OTP: 7712", false), "OTP: [CODE]");
    assert_eq!(
        scrub_text("code version 1.482913", false),
        "code version 1.482913"
    );
    assert_eq!(scrub_text("code abc482913", false), "code abc482913");
}

#[test]
fn urls_inside_text_are_scrubbed_as_urls() {
    assert_eq!(
        scrub_text("open https://u:p@a.com/reset/8d7f6a?token=x now.", false),
        "open https://a.com/reset now."
    );
    assert_eq!(
        scrub_text(
            "DATABASE_URL=postgres://omit:hunter2@localhost:5432/omit",
            false
        ),
        "DATABASE_URL=postgres://localhost:5432/omit"
    );
    assert_eq!(
        scrub_text("see https://a.com/docs/a/b/c/d/e", false),
        "see https://a.com/docs/a/b/c/d/e"
    );
}

#[test]
fn titles_are_non_strict_text() {
    assert_eq!(
        scrub_title("Code 4111 1111 1111 1111 - Safari"),
        "Code [CARD] - Safari"
    );
}

#[test]
fn multibyte_text_survives() {
    assert_eq!(
        scrub_text("café 🔑 password=héllo wörld 4111 1111 1111 1111 ñ", false),
        "café 🔑 password=[SECRET] wörld [CARD] ñ"
    );
    let got = scrub_text("“token”: “héllo wörld ñ” ‘secret’ = ‘é’", false);
    assert_eq!(got, "“token”: “[SECRET]” ‘secret’ = ‘[SECRET]’");
    assert!(!got.contains('é') && !got.contains("héllo"));
}

#[test]
fn smart_quotes_wrap_names_and_values() {
    assert_eq!(
        scrub_text("“password”: “hunter2”", false),
        "“password”: “[SECRET]”"
    );
}

const RANDOM_TOKENS: &[&str] = &[
    "U8JZpDE0iGXlD6gNCFba",
    "EPFjbD0kH8Oool8DklZD",
    "OCj2ISaJiHkTj0rLGlko",
    "MXGjtEkDnNfribxUdl7d",
    "XTPyLsxPFkThf4VucSmE",
    "HgaKwVJ7faC9qEwjky40",
    "UVsWmflzdE1F8ResqEDu",
    "sTpkr0cStY4qWB8dWKnH",
    "fDNxSIvPZZ63fFKcZjR4",
    "I0b3jRtaWr4Y9OJFLJOq",
    "OAf1lLQSAJaiXnkU8Is2",
    "g8nprvDd53x83rzjZZZZ",
    "8XnBE3NnYJoQ9WmXeHH2",
    "fdeeTFJGvVvQe1sKhBN8",
    "8hXJsi6BwhTp3Fs2QhX6",
    "KWxOiixgVoOnzyw2MzP0",
    "ZvzOMhfWuBByReQMsm9W",
    "cz7uW9XFOGOeMVNen5n1",
    "Ae6pWzpF1qH6YytwMe4L",
    "byoVFz8uZdZv8FuKKIBJ",
    "l5dzpJn0meq7WJjjIBAz",
    "upGhv7Ib3M03NBQNSgPw",
    "lUQia1ID6vW5dql05ha0",
    "64gIiJhgB3cxLmAxzJLJ",
];

#[test]
fn random_looking_tokens_all_redact() {
    for t in RANDOM_TOKENS {
        assert_eq!(scrub_text(t, false), "[SECRET]", "{t}");
        assert_eq!(
            scrub_text(&format!("id {t} end"), false),
            "id [SECRET] end",
            "{t}"
        );
    }
}

#[test]
fn userinfo_with_delimiters_never_leaks() {
    assert_eq!(
        scrub_text("postgres://admin:p/ss+w0rd@db.example.com:5432/app", false),
        "postgres://db.example.com:5432/app"
    );
    assert_eq!(
        scrub_text("postgres://admin:pa#ss@db/app", false),
        "postgres://db"
    );
    assert_eq!(
        scrub_text("postgres://u:pa?ss@db/app", false),
        "postgres://db"
    );
    assert_eq!(
        scrub_url("postgres://admin:/ss@db/app"),
        "postgres://db/app"
    );
    assert_eq!(
        scrub_url("postgres://admin:p/ss@x@y/app"),
        "postgres://y/app"
    );
    assert_eq!(
        scrub_url("https://medium.com/@user/post"),
        "https://medium.com/@user/post"
    );
    assert_eq!(scrub_url("https://a.com:8080/@x"), "https://a.com:8080/@x");
    assert_eq!(scrub_url("postgres://admin:p/ss@"), "[SECRET]");
}

#[test]
fn compound_token_segments_cut() {
    assert_eq!(
        scrub_url("https://a.com/reset-password/8d7f6a9b-1c2d-4e5f-8a9b-0c1d2e3f4a5b"),
        "https://a.com/reset-password"
    );
    assert_eq!(
        scrub_url("https://a.com/accept-invite/k3j4"),
        "https://a.com/accept-invite"
    );
    assert_eq!(
        scrub_url("https://a.com/auth/magic_link/k3j4"),
        "https://a.com/auth/magic_link"
    );
    assert_eq!(scrub_url("https://a.com/login/x"), "https://a.com/login");
    assert_eq!(scrub_url("https://a.com/token/x"), "https://a.com/token");
    assert_eq!(
        scrub_url("https://a.com/account/x"),
        "https://a.com/account/x"
    );
    assert_eq!(scrub_url("https://a.com/email/x"), "https://a.com/email/x");
}

#[test]
fn basic_auth_and_password_codes() {
    assert_eq!(
        scrub_text("Your one-time password is 482913", false),
        "Your one-time password is [CODE]"
    );
    assert_eq!(
        scrub_text("Authorization: Basic dXNlcjpodW50ZXIy", false),
        "Authorization: Basic [SECRET]"
    );
}

#[test]
fn card_separators_may_be_wide_or_dotted() {
    assert_eq!(
        scrub_text("4111\u{a0}1111\u{a0}1111\u{a0}1111", false),
        "[CARD]"
    );
    assert_eq!(scrub_text("4111  1111  1111  1111", false), "[CARD]");
    assert_eq!(scrub_text("4111.1111.1111.1111", false), "[CARD]");
    assert_eq!(scrub_text("4111- 1111- 1111- 1111", false), "[CARD]");
}

#[test]
fn more_provider_prefixes() {
    assert_eq!(scrub_text("ASIAIOSFODNN7EXAMPLE", false), "[SECRET]");
    assert_eq!(scrub_text("glpat-xxxxxxxxxxxxxxxxxxxx", false), "[SECRET]");
}

#[test]
fn urls() {
    assert_eq!(
        scrub_url("https://user:pw@a.com/p?token=x#f"),
        "https://a.com/p"
    );
    assert_eq!(
        scrub_url("https://a.com/reset/8d7f6a/confirm"),
        "https://a.com/reset"
    );
    assert_eq!(
        scrub_url("https://a.com/auth/callback/xyz"),
        "https://a.com/auth/callback"
    );
    assert_eq!(
        scrub_url("https://a.com/s/Xk29fQpL7mZt4RwB8nVc"),
        "https://a.com/s"
    );
    assert_eq!(
        scrub_url("https://a.com/docs/getting-started"),
        "https://a.com/docs/getting-started"
    );
    assert_eq!(
        scrub_url("https://a.com/Xk29fQpL7mZt4RwB8nVc"),
        "https://a.com"
    );
    assert_eq!(scrub_url("https://a.com/docs/"), "https://a.com/docs/");
    assert_eq!(scrub_url("https://a.com?x=1"), "https://a.com");
    assert_eq!(
        scrub_url("https://a.com/p;jsessionid=ABC"),
        "https://a.com/p"
    );
    assert_eq!(
        scrub_url("https://a.com/order/4111111111111111"),
        "https://a.com/order"
    );
    assert_eq!(
        scrub_url("file:///Users/robin/notes.md"),
        "file:///Users/robin/notes.md"
    );
    assert_eq!(scrub_url("about:blank"), "about:blank");
}

#[test]
fn fixtures_scrub_as_expected() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/scrub");
    let mut inputs: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "txt"))
        .collect();
    inputs.sort();
    assert!(inputs.len() >= 4);
    for input in inputs {
        let want = std::fs::read_to_string(input.with_extension("expected")).unwrap();
        let got = scrub_text(&std::fs::read_to_string(&input).unwrap(), false);
        assert_eq!(got, want, "{}", input.display());
    }
}

const LONG_TOKENS: &[&str] = &[
    "C3J27XDCG2LmlZGEONYlgCtj",
    "fIZ4SOcMz9CPVNPkNa1Hedcm",
    "4pMbXDuCL1mHoOsFaQfDPrAJ71fTquWoGsbeKXgzg2sye9b2Rann76dEyTzAeKOm",
    "XRrvftva9AW7hipTgadDZFlRJmCGmUXiAPyhzAnar3ZLt4bnlz2MPKgcjnCqaXNv",
    "1syeefnLOpaMxxNDi9LE1Ki3ylOjt6o0NpUmkVO8JmR8y4EMfAdggcG9qpVTzqA05MFsHl7UeioEJP2NNern66nV",
    "berACpdclsxHKifxi5CvQUSHL8iLc7bE6wSt9cbMOeEeUtuieeCIxVc57VVTiY96vwfRE5e32A8Yb3FKaNQyyLaM",
    "effOhq4AUvy7VSLDCD1IfHWGbtMfEbo9ShFXNQ6Fq5axtjRNmHkW5vQ7CF5puzQqmOBZZW6m4nyoL6uniiFw152cTe8r0khCEr7n1AyOHFRuT11NCue1cr3McRTrKwtP",
    "YKbPizDmbX1rpXjYdOhCgOIPOZx9eRmm0EqlTaWEITclorXwIS8HGNWkz2YS5ofA75UyiCDmO46ayJKP4GY08vDuPngU30ZP7Thnp5yftIY7uq6T2bwGfcCvJAXrF6bn",
    "Z3eBZclIvRY6iEjH5UH1RSC84FL8SfWoCHJs1UJOkHG16JqtQy9235Nnt2j9IHrKFmAIhGaMybIcH6zIZKhFfSke7IDA69Z7zrpEFivB50756EHugmANb7qiSXbcmjoaRsuUwpNFgFULh2GNqTmSH4BbyOA0HNkIn3OIOnHn2INL2io6VOZw5luMu57mnXm4gi4piUfq",
    "ygB18AIYTimzORZbgmKRw609xhTGOWvGR1mZeEgbcWJNG5KEjmlhnl1ks7RgLdi8RDeWguzDBGwBnMxaOSc2mlADxVxz6mMkgGYau5fZ1T436O8zKMmGLvZWqr6hVVXk07zi5v4ISxXBWlznUleZvtEga4wO5Ndor89QtvnQzKlIeyGFPnShWzKbhNgVpqCzGdWmPyag",
    "HGJR1m4jfXuX8v/h2/1KZNUK",
    "9IKLdbFfu0XgOYgOjC29GFfm",
    "7sFog16pAgTtpU4r16H1UrLqE9oNTJIyJEyFzfhbIH2denCJjluEV99TARR/rjp5",
    "B42HXtVtPLx2Vm7Pkk3+7MbjNBkM/PKsCTPUpP4J4N6OCZFkUUdUYXyVXtwwl6Kc",
    "ChuLc2iNkQkJnOkdsm2FC+R6YSRQr/+jf0SaWl7dUbo11sFuWvPAX2LJh8NoMtwh6c9eOnzxTBE8C4xJZwN9H+ZR",
    "l9CZgBrXJhEb8V5F1u1uPsHqIgtwaAtqkTIm97kMcy1yl4Ae0/uNONZjN7iUjrnY7p4bW8ELo6bAtLWMRYlGyzWo",
    "QNJ8Q5WlnsmqwxyZe7lmDeup30jR2rAsX9Q0bZOFcHQyRN4nWAQLnuGMDTszzdzkrF91QQlUI7p5rEiHvQspaKUEUvxj6eZxrNWcuz07esXpZwRqHFQgesZ/n8S00K+7",
    "03poQ31dPgL3WPNiFp5FYg8nENYEiV1vC1pjmqp6aLFMdPwi45YsTDfNd6ONP/s8AzLhzOT8cwzEygnNOJ1rQ41kvCNpzIxELIVoDMxCJql7j4jfaKG2lvKyFwJdxte7",
    "Xa/hxiUP9eLwvo3E4GEH+C/Hezg5xPtc/34HdjowEsgN2fOH/lvWGFu/6hO07UBfq+rs6faE0slYM82jeDLGpE17lDUNRBfuZhRw7YBWWgB1SFxu9AZB7N85+x+AX1jgJUJcxHYBInUhtUrEpcPX5kWPGhMYE+fytqeAN029rHO5WsAJ5ZrXTCnLVSBrfd9bMiBTpVEH",
    "l2pY/h+XQK/JCuZz8vSElR2t9GNcYpUiZIgW/M8PGjdeSPVMHx8XRUdBjg01iJi75WXerIN/U8ctyIDHCEaYaE/kQHSncOAYuyuuQ+LV1KU/EFUPwqiinNo59fu09gSGYYGGVPxQAq1qIuqzWLDxb8rII1GYXrgupfyKTpZQd9vViN4KCY0sXBKs4wnG+3ptPcIsJZJP",
];

#[test]
fn long_random_tokens_redact_in_both_modes() {
    for t in LONG_TOKENS {
        for strict in [false, true] {
            assert_eq!(scrub_text(t, strict), "[SECRET]", "{} {strict}", t.len());
            assert_eq!(
                scrub_text(&format!("x {t} y"), strict),
                "x [SECRET] y",
                "{} {strict}",
                t.len()
            );
        }
    }
    assert_eq!(
        scrub_text("getUserAccountSettings", true),
        "getUserAccountSettings"
    );
}

#[test]
fn unparseable_authority_redacts_the_url() {
    assert_eq!(scrub_url("postgres://admin:pa ss/x"), "[SECRET]");
    assert_eq!(
        scrub_text("see postgres://adm!n:x/y now", false),
        "see [SECRET] now"
    );
    assert_eq!(
        scrub_text("http://localhost:3000/x", false),
        "http://localhost:3000/x"
    );
    assert_eq!(scrub_url("http://[::1]:8080/x"), "http://[::1]:8080/x");
}

#[test]
fn urls_cut_inside_a_password_still_hide_it() {
    for pw in ["pa\"ss", "pa'ss", "pa<ss", "pa>ss", "pa\"ss/x"] {
        let got = scrub_text(&format!("postgres://admin:{pw}@db/app"), false);
        assert_eq!(got, "postgres://db/app", "{pw}");
    }
    for (pw, want) in [
        ("9'X'ZX#cb", "postgres://db.internal:5432"),
        ("u'1?x", "postgres://db.internal:5432"),
        ("1'\"<X", "postgres://db.internal:5432/app"),
        ("9>!!X90<", "postgres://db.internal:5432/app"),
        ("12\"34", "postgres://db.internal:5432/app"),
    ] {
        let got = scrub_text(
            &format!("x postgres://admin:{pw}@db.internal:5432/app y"),
            false,
        );
        assert_eq!(got, format!("x {want} y"), "{pw}");
    }
    assert_eq!(
        scrub_text("postgres://admin:pa\"ss@db/app\nnext line @ here", false),
        "postgres://db/app\nnext line @ here"
    );
    assert_eq!(
        scrub_text("see http://a.com:80 \n mail me@x.com", false),
        "see http://a.com:80 \n mail me@x.com"
    );
}

#[test]
fn numeric_password_before_a_delimiter_still_routes_via_the_last_at() {
    assert_eq!(scrub_url("postgres://u:123/x@host"), "postgres://host");
    assert_eq!(scrub_url("postgres://u:5432#x@db/app"), "postgres://db");
    assert_eq!(scrub_url("postgres://u:5432?x@db"), "postgres://db");
    assert_eq!(
        scrub_url("https://a.com:8080/users/@bob/x"),
        "https://a.com:8080/users/@bob/x"
    );
}

#[test]
fn log_lines_with_a_later_email_are_left_alone() {
    for line in [
        "GET http://localhost:8080/login 200 user=alice@corp.com",
        "Local:   http://localhost:5173/   by robin@x.com",
        "http://[::1]:8080/x me@x.com",
        "see http://localhost:3000 and mail me@x.com",
        "GET http://localhost:5173/@vite/client 200",
    ] {
        assert_eq!(scrub_text(line, false), line);
    }
}

#[test]
fn a_routing_at_inside_the_query_drops_the_path() {
    assert_eq!(
        scrub_url("http://localhost:3000/p?next=me@x.com/hunter2"),
        "http://x.com"
    );
    assert_eq!(
        scrub_url("http://localhost:3000/p?email=bob@example.com/Robin-Lange-private"),
        "http://example.com"
    );
}

#[test]
fn an_email_after_a_port_url_with_no_whitespace_is_read_as_userinfo() {
    let got = scrub_text(
        r#"{"url":"http://localhost:3000","email":"a@b.com"}"#,
        false,
    );
    assert_eq!(got, r#"{"url":"http://b.com"}"#);
    assert!(!got.contains("a@b.com"));
}

#[test]
fn a_slash_before_the_at_is_a_path_only_after_a_clean_host() {
    for line in [
        "GET http://localhost:5173/@vite/client 200",
        "https://a.com:8080/@x",
        "https://a.com:8080/users/@bob/x",
    ] {
        assert_eq!(scrub_text(line, false), line);
    }
    for (pw, want) in [
        ("9'X/", "postgres://db.internal:5432/app"),
        ("pa\"ss/", "postgres://db.internal:5432/app"),
        ("hunter2/", "postgres://db.internal:5432/app"),
        ("p/ss/", "postgres://db.internal:5432/app"),
        ("9#'X/", "postgres://db.internal:5432"),
    ] {
        let got = scrub_text(
            &format!("x postgres://admin:{pw}@db.internal:5432/app y"),
            false,
        );
        assert_eq!(got, format!("x {want} y"), "{pw}");
    }
    for (line, want) in [
        (
            "x postgres://admin:12/x\"y/@db.internal:5432/app y",
            "x postgres://db.internal:5432/app y",
        ),
        ("x postgres://admin:9/p'ss/@db y", "x postgres://db y"),
    ] {
        assert_eq!(scrub_text(line, false), want, "{line}");
    }
    assert_eq!(
        scrub_url("postgres://admin:12/x\"y/@db/app"),
        "postgres://db/app"
    );
}

#[test]
fn residual_numeric_password_ending_in_a_slash_reads_as_a_port() {
    assert_eq!(
        scrub_url("postgres://admin:123/@db"),
        "postgres://admin:123/@db"
    );
}
