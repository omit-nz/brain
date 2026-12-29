//! The port's scrub tests, for a title and an address. Its tests of window text and of the strict
//! mode OCR used are part 2's.

use brain_screen::{scrub_title, scrub_url};

#[test]
fn cards_need_a_valid_luhn_sum() {
    assert_eq!(scrub_title("card 4111 1111 1111 1111 ok"), "card [CARD] ok");
    assert_eq!(scrub_title("4111 1111 1111 1112"), "4111 1111 1111 1112");
    assert_eq!(scrub_title("4111-1111-1111-1111"), "[CARD]");
    assert_eq!(scrub_title("4111111111111111"), "[CARD]");
    assert_eq!(scrub_title("ref 12 4111 1111 1111 1111"), "ref 12 [CARD]");
}

#[test]
fn known_prefixes_are_secrets() {
    assert_eq!(
        scrub_title("key sk-ant-api03-abcDEF123456789xyz"),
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
        assert_eq!(scrub_title(t), "[SECRET]");
    }
    assert_eq!(
        scrub_title("see ~/dev/task-runner-notes-for-the-week.md"),
        "see ~/dev/task-runner-notes-for-the-week.md"
    );
}

#[test]
fn long_hex_and_high_entropy_runs_are_secrets() {
    assert_eq!(scrub_title(&"a1".repeat(16)), "[SECRET]");
    assert_eq!(scrub_title(&"0f".repeat(32)), "[SECRET]");
    assert_eq!(
        scrub_title("aws_secret wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY"),
        "aws_secret [SECRET]"
    );
    assert_eq!(
        scrub_title("token dGhpcyBpcyBhIHNlY3JldCt2YWx1ZS9oZXJl=="),
        "token [SECRET]"
    );
    assert_eq!(scrub_title("id 9fK2xQ7mP4vL8nR3zT6w"), "id [SECRET]");
    assert_eq!(
        scrub_title("getUserAccountSettings"),
        "getUserAccountSettings"
    );
    assert_eq!(
        scrub_title("/Users/sam/dev/garden-planner"),
        "/Users/sam/dev/garden-planner"
    );
}

/// A PEM armour line of a private key, its edge BEGIN or END, built at run time so no source line
/// holds one for a secret scanner to take for a key.
pub(crate) fn armour(edge: &str, kind: &str) -> String {
    let dashes = "-".repeat(5);
    format!("{dashes}{edge} {kind}{} KEY{dashes}", "PRIVATE")
}

#[test]
fn private_keys_go_whole() {
    let (begin, end) = (armour("BEGIN", "OPENSSH "), armour("END", "OPENSSH "));
    assert_eq!(scrub_title(&format!("{begin}\nabc\n{end}")), "[SECRET]");
    let (begin, end) = (armour("BEGIN", "RSA "), armour("END", "RSA "));
    assert_eq!(
        scrub_title(&format!("a\n{begin}\nabc\n{end}\nb")),
        "a\n[SECRET]\nb"
    );
    let begin = armour("BEGIN", "");
    assert_eq!(scrub_title(&format!("x {begin}\nabc")), "x [SECRET]");
    assert_eq!(
        scrub_title("-----BEGIN CERTIFICATE-----\nabc\n-----END CERTIFICATE-----"),
        "-----BEGIN CERTIFICATE-----\nabc\n-----END CERTIFICATE-----"
    );
}

#[test]
fn assignments_hide_the_value_only() {
    assert_eq!(
        scrub_title("DATABASE_PASSWORD=hunter2"),
        "DATABASE_PASSWORD=[SECRET]"
    );
    assert_eq!(
        scrub_title(r#""password": "hunter2", "user": "bob""#),
        r#""password": "[SECRET]", "user": "bob""#
    );
    assert_eq!(scrub_title("api_token: 'a b c'"), "api_token: '[SECRET]'");
    assert_eq!(scrub_title("password="), "password=");
    assert_eq!(scrub_title("user=bob"), "user=bob");
    assert_eq!(
        scrub_title("Authorization: Bearer abc123def456"),
        "Authorization: Bearer [SECRET]"
    );
}

#[test]
fn jwts_are_secrets() {
    assert_eq!(
        scrub_title("eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.c2lnbmF0dXJl"),
        "[SECRET]"
    );
}

#[test]
fn one_time_codes_need_a_code_word_nearby() {
    assert_eq!(
        scrub_title("Your verification code is 482913"),
        "Your verification code is [CODE]"
    );
    assert_eq!(scrub_title("invoice 482913 paid"), "invoice 482913 paid");
    assert_eq!(scrub_title("Your code is 482913."), "Your code is [CODE].");
    assert_eq!(
        scrub_title("482913 is your Acme login code"),
        "[CODE] is your Acme login code"
    );
    assert_eq!(scrub_title("OTP: 7712"), "OTP: [CODE]");
    assert_eq!(
        scrub_title("code version 1.482913"),
        "code version 1.482913"
    );
    assert_eq!(scrub_title("code abc482913"), "code abc482913");
}

#[test]
fn urls_inside_text_are_scrubbed_as_urls() {
    assert_eq!(
        scrub_title("open https://u:p@a.example/reset/8d7f6a?token=x now."),
        "open https://a.example/reset now."
    );
    // Glued to `DATABASE_URL=`, the address hides the title whole.
    assert_eq!(
        scrub_title("DATABASE_URL=postgres://omit:hunter2@localhost:5432/omit"),
        "[SECRET]"
    );
    assert_eq!(
        scrub_title("see https://a.example/docs/a/b/c/d/e"),
        "see https://a.example/docs/a/b/c/d/e"
    );
}

#[test]
fn titles_are_scrubbed_as_text() {
    assert_eq!(
        scrub_title("Code 4111 1111 1111 1111 - Safari"),
        "Code [CARD] - Safari"
    );
}

#[test]
fn multibyte_text_survives() {
    assert_eq!(
        scrub_title("café 𝄞 password=héllo wörld 4111 1111 1111 1111 ñ"),
        "café 𝄞 password=[SECRET] wörld [CARD] ñ"
    );
    let got = scrub_title("“token”: “héllo wörld ñ” ‘secret’ = ‘é’");
    assert_eq!(got, "“token”: “[SECRET]” ‘secret’ = ‘[SECRET]’");
    assert!(!got.contains('é') && !got.contains("héllo"));
}

#[test]
fn smart_quotes_wrap_names_and_values() {
    assert_eq!(
        scrub_title("“password”: “hunter2”"),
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
        assert_eq!(scrub_title(t), "[SECRET]", "{t}");
        assert_eq!(
            scrub_title(&format!("id {t} end")),
            "id [SECRET] end",
            "{t}"
        );
    }
}

#[test]
fn userinfo_with_delimiters_never_leaks() {
    assert_eq!(
        scrub_title("postgres://admin:p/ss+w0rd@db.example.com:5432/app"),
        "postgres://db.example.com:5432/app"
    );
    assert_eq!(
        scrub_title("postgres://admin:pa#ss@db/app"),
        "postgres://db"
    );
    assert_eq!(scrub_title("postgres://u:pa?ss@db/app"), "postgres://db");
    // A name then an empty port reads as a host as much as `a.example:?k=y@x` does.
    assert_eq!(scrub_url("postgres://admin:/ss@db/app"), "[SECRET]");
    assert_eq!(
        scrub_url("postgres://admin:p/ss@x@y/app"),
        "postgres://y/app"
    );
    assert_eq!(
        scrub_url("https://medium.example/@user/post"),
        "https://medium.example/@user/post"
    );
    assert_eq!(
        scrub_url("https://a.example:8080/@x"),
        "https://a.example:8080/@x"
    );
    assert_eq!(scrub_url("postgres://admin:p/ss@"), "[SECRET]");
}

#[test]
fn compound_token_segments_cut() {
    assert_eq!(
        scrub_url("https://a.example/reset-password/8d7f6a9b-1c2d-4e5f-8a9b-0c1d2e3f4a5b"),
        "https://a.example/reset-password"
    );
    assert_eq!(
        scrub_url("https://a.example/accept-invite/k3j4"),
        "https://a.example/accept-invite"
    );
    assert_eq!(
        scrub_url("https://a.example/auth/magic_link/k3j4"),
        "https://a.example/auth/magic_link"
    );
    assert_eq!(
        scrub_url("https://a.example/login/x"),
        "https://a.example/login"
    );
    assert_eq!(
        scrub_url("https://a.example/token/x"),
        "https://a.example/token"
    );
    assert_eq!(
        scrub_url("https://a.example/account/x"),
        "https://a.example/account/x"
    );
    assert_eq!(
        scrub_url("https://a.example/email/x"),
        "https://a.example/email/x"
    );
}

#[test]
fn basic_auth_and_password_codes() {
    assert_eq!(
        scrub_title("Your one-time password is 482913"),
        "Your one-time password is [CODE]"
    );
    assert_eq!(
        scrub_title("Authorization: Basic dXNlcjpodW50ZXIy"),
        "Authorization: Basic [SECRET]"
    );
}

#[test]
fn card_separators_may_be_wide_or_dotted() {
    assert_eq!(scrub_title("4111\u{a0}1111\u{a0}1111\u{a0}1111"), "[CARD]");
    assert_eq!(scrub_title("4111  1111  1111  1111"), "[CARD]");
    assert_eq!(scrub_title("4111.1111.1111.1111"), "[CARD]");
    assert_eq!(scrub_title("4111- 1111- 1111- 1111"), "[CARD]");
}

#[test]
fn more_provider_prefixes() {
    assert_eq!(scrub_title("ASIAIOSFODNN7EXAMPLE"), "[SECRET]");
    assert_eq!(scrub_title("glpat-xxxxxxxxxxxxxxxxxxxx"), "[SECRET]");
}

#[test]
fn urls() {
    assert_eq!(
        scrub_url("https://user:pw@a.example/p?token=x#f"),
        "https://a.example/p"
    );
    assert_eq!(
        scrub_url("https://a.example/reset/8d7f6a/confirm"),
        "https://a.example/reset"
    );
    assert_eq!(
        scrub_url("https://a.example/auth/callback/xyz"),
        "https://a.example/auth/callback"
    );
    assert_eq!(
        scrub_url("https://a.example/s/Xk29fQpL7mZt4RwB8nVc"),
        "https://a.example/s"
    );
    assert_eq!(
        scrub_url("https://a.example/docs/getting-started"),
        "https://a.example/docs/getting-started"
    );
    assert_eq!(
        scrub_url("https://a.example/Xk29fQpL7mZt4RwB8nVc"),
        "https://a.example"
    );
    assert_eq!(
        scrub_url("https://a.example/docs/"),
        "https://a.example/docs/"
    );
    assert_eq!(scrub_url("https://a.example?x=1"), "https://a.example");
    assert_eq!(
        scrub_url("https://a.example/p;jsessionid=ABC"),
        "https://a.example/p"
    );
    assert_eq!(
        scrub_url("https://a.example/order/4111111111111111"),
        "https://a.example/order"
    );
    assert_eq!(
        scrub_url("file:///Users/sam/notes.md"),
        "file:///Users/sam/notes.md"
    );
    assert_eq!(scrub_url("about:blank"), "about:blank");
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
fn long_random_tokens_redact() {
    for t in LONG_TOKENS {
        assert_eq!(scrub_title(t), "[SECRET]", "{}", t.len());
        assert_eq!(
            scrub_title(&format!("x {t} y")),
            "x [SECRET] y",
            "{}",
            t.len()
        );
    }
    assert_eq!(
        scrub_title("getUserAccountSettings"),
        "getUserAccountSettings"
    );
}

#[test]
fn unparseable_authority_redacts_the_url() {
    assert_eq!(scrub_url("postgres://admin:pa ss/x"), "[SECRET]");
    assert_eq!(
        scrub_title("see postgres://adm!n:x/y now"),
        "see [SECRET] now"
    );
    assert_eq!(
        scrub_title("http://localhost:3000/x"),
        "http://localhost:3000/x"
    );
    assert_eq!(scrub_url("http://[::1]:8080/x"), "http://[::1]:8080/x");
}

#[test]
fn urls_cut_inside_a_password_still_hide_it() {
    for pw in ["pa\"ss", "pa'ss", "pa<ss", "pa>ss", "pa\"ss/x"] {
        let got = scrub_title(&format!("postgres://admin:{pw}@db/app"));
        assert_eq!(got, "postgres://db/app", "{pw}");
    }
    for (pw, want) in [
        ("9'X'ZX#cb", "postgres://db.internal:5432"),
        ("u'1?x", "postgres://db.internal:5432"),
        ("1'\"<X", "postgres://db.internal:5432/app"),
        ("9>!!X90<", "postgres://db.internal:5432/app"),
        ("12\"34", "postgres://db.internal:5432/app"),
    ] {
        let got = scrub_title(&format!("x postgres://admin:{pw}@db.internal:5432/app y"));
        assert_eq!(got, format!("x {want} y"), "{pw}");
    }
    assert_eq!(
        scrub_title("postgres://admin:pa\"ss@db/app\nnext line @ here"),
        "postgres://db/app\nnext line @ here"
    );
    assert_eq!(
        scrub_title("see http://a.example:80 \n mail me@x.example"),
        "see http://a.example:80 \n mail me@x.example"
    );
}

#[test]
fn numeric_password_before_a_delimiter_hides_the_address() {
    // A clean host before the first `/`, `?` or `#` leaves no telling a password from a path.
    assert_eq!(scrub_url("postgres://u:123/x@host"), "[SECRET]");
    assert_eq!(scrub_url("postgres://u:5432#x@db/app"), "[SECRET]");
    assert_eq!(scrub_url("postgres://u:5432?x@db"), "[SECRET]");
    assert_eq!(
        scrub_url("https://a.example:8080/users/@bob/x"),
        "https://a.example:8080/users/@bob/x"
    );
}

#[test]
fn log_lines_with_a_later_email_are_left_alone() {
    for line in [
        "GET http://localhost:8080/login 200 user=alice@corp.example",
        "Local:   http://localhost:5173/   by sam@x.example",
        "http://[::1]:8080/x me@x.example",
        "see http://localhost:3000 and mail me@x.example",
        "GET http://localhost:5173/@vite/client 200",
    ] {
        assert_eq!(scrub_title(line), line);
    }
}

#[test]
fn an_at_after_a_query_or_fragment_past_a_path_hides_the_address() {
    for url in [
        "http://localhost:3000/p?next=me@x.example/hunter2",
        "http://localhost:3000/p?email=bob@example.com/Sam-Doe-private",
        "http://localhost:3000/p?k=y@hunter2",
        "http://localhost:3000/p#k=y@hunter2",
    ] {
        assert_eq!(scrub_url(url), "[SECRET]", "{url}");
    }
}

#[test]
fn userinfo_before_a_scheme_is_dropped_and_the_host_checked() {
    assert_eq!(scrub_url("admin:hunter2@db://x"), "db://x");
    assert_eq!(scrub_url("a@b://admin hunter2/x"), "[SECRET]");
    assert_eq!(scrub_url("u@x://h:hunter2"), "[SECRET]");
}

#[test]
fn values_and_headers_around_an_address_read_as_expected() {
    for (title, want) in [
        (
            "password: https://a.example/login - hunter2",
            "password: [SECRET]",
        ),
        (
            "password: https://a.example/login - hunter2 saved",
            "password: [SECRET] saved",
        ),
        (
            "password: https://a.example/login -\u{a0}hunter2",
            "password: [SECRET]",
        ),
        ("Your code is 482\u{2009}913", "Your code is [CODE]"),
        (
            "Your code is 482\u{a0}\u{a0}913",
            "Your code is 482\u{a0}\u{a0}913",
        ),
        (
            r#"const authorizationHeader = "Basic opensesame""#,
            r#"const authorizationHeader = "Basic [SECRET]""#,
        ),
        (
            "password: (https://a.example/login) hunter2",
            "password: [SECRET]",
        ),
        (
            "password: https://a.example/login -\nkeep",
            "password: [SECRET]\nkeep",
        ),
        (
            "Your verification code is 482 913",
            "Your verification code is [CODE]",
        ),
        ("Your code is 482-913", "Your code is [CODE]"),
        ("Room 482 913 floor", "Room 482 913 floor"),
        ("Your code is 482/913", "Your code is 482/913"),
        ("Your code is 12-345", "Your code is 12-345"),
        ("Your code is 482-91", "Your code is 482-91"),
        ("Your code is 482  913", "Your code is 482  913"),
        (
            "Big data: Q3/Q4 plans, budget",
            "Big data: Q3/Q4 plans, budget",
        ),
        (
            "Notes on data:image/png; then more, later",
            "Notes on data:image/png; then more, later",
        ),
        ("data:text/plain; charset=utf-8,hunter2", "data:"),
        ("data:TEXT,hunter2 words", "data:"),
        ("data:x;BASE64,aGVsbG8= x", "data:"),
        ("javascript:x\nsee a.example", "javascript:x\nsee a.example"),
        ("javascript:x\nf(1)", "javascript:x\nf(1)"),
        ("javascript:a.b", "javascript:"),
        (
            r#"headers["Authorization"] = "Basic opensesame""#,
            r#"headers["Authorization"] = "Basic [SECRET]""#,
        ),
        (
            "Authorization header: Basic opensesame",
            "Authorization header: Basic [SECRET]",
        ),
        (
            "Authorization headers Basic abcdefghijkl",
            "Authorization headers Basic abcdefghijkl",
        ),
        (
            "\u{201c}Bearer abc123def456\u{201d}",
            "\u{201c}Bearer [SECRET]\u{201d}",
        ),
        ("Basic dXNlcjpwYXNz", "Basic [SECRET]"),
        ("Basic Concepts", "Basic Concepts"),
        ("Basic a+bcdefghij", "Basic [SECRET]"),
        ("Basic a/bcdefghij", "Basic [SECRET]"),
    ] {
        assert_eq!(scrub_title(title), want, "{title:?}");
    }
}

#[test]
fn an_email_after_a_port_url_with_no_whitespace_is_read_as_userinfo() {
    assert_eq!(
        scrub_title(r#"see http://localhost:3000","email":"a@b.example""#),
        r#"see http://b.example""#
    );
}

#[test]
fn a_slash_before_the_at_is_a_path_only_after_a_clean_host() {
    for line in [
        "GET http://localhost:5173/@vite/client 200",
        "https://a.example:8080/@x",
        "https://a.example:8080/users/@bob/x",
    ] {
        assert_eq!(scrub_title(line), line);
    }
    for (pw, want) in [
        ("9'X/", "postgres://db.internal:5432/app"),
        ("pa\"ss/", "postgres://db.internal:5432/app"),
        ("hunter2/", "postgres://db.internal:5432/app"),
        ("p/ss/", "postgres://db.internal:5432/app"),
        ("9#'X/", "[SECRET]"),
    ] {
        let got = scrub_title(&format!("x postgres://admin:{pw}@db.internal:5432/app y"));
        assert_eq!(got, format!("x {want} y"), "{pw}");
    }
    for (line, want) in [
        (
            "x postgres://admin:12/x\"y/@db.internal:5432/app y",
            "x [SECRET] y",
        ),
        ("x postgres://admin:9/p'ss/@db y", "x [SECRET] y"),
    ] {
        assert_eq!(scrub_title(line), want, "{line}");
    }
    assert_eq!(scrub_url("postgres://admin:12/x\"y/@db/app"), "[SECRET]");
}

#[test]
fn residual_numeric_password_ending_in_a_slash_reads_as_a_port() {
    assert_eq!(
        scrub_url("postgres://admin:123/@db"),
        "postgres://admin:123/@db"
    );
}

/// Each word and prefix the scrub lists, alone, so a list entry lost turns this red. A prefix is
/// followed by a plain body of its least length, which nothing else in the scrub takes for a
/// secret; a name is one that no other entry holds.
#[test]
fn every_listed_word_redacts() {
    for (prefix, least) in [
        ("sk-", 16),
        ("sk_live_", 4),
        ("sk_test_", 4),
        ("rk_live_", 4),
        ("ghp_", 16),
        ("gho_", 16),
        ("github_pat_", 16),
        ("xoxa-", 8),
        ("xoxb-", 8),
        ("xoxp-", 8),
        ("xoxo-", 8),
        ("xoxs-", 8),
        ("xoxr-", 8),
        ("AKIA", 16),
        ("ASIA", 16),
        ("glpat-", 16),
        ("AIza", 30),
    ] {
        let body = "x".repeat(least);
        assert_eq!(scrub_title(&body), body, "{prefix}");
        assert_eq!(
            scrub_title(&format!("{prefix}{body}")),
            "[SECRET]",
            "{prefix}"
        );
        let short = format!("{prefix}{}", &body[1..]);
        assert_eq!(scrub_title(&short), short, "{prefix}");
    }
    for name in [
        "password",
        "passwd",
        "pwd",
        "passphrase",
        "secret",
        "token",
        "credential",
        "apikey",
        "my_key",
        "my-key",
    ] {
        assert_eq!(
            scrub_title(&format!("{name}=hunter2")),
            format!("{name}=[SECRET]"),
            "{name}"
        );
    }
    assert_eq!(scrub_title("name=hunter2"), "name=hunter2");
    for word in ["code", "otp", "passcode", "pin", "2fa", "mfa", "password"] {
        assert_eq!(
            scrub_title(&format!("{word} 7712")),
            format!("{word} [CODE]"),
            "{word}"
        );
    }
    assert_eq!(scrub_title("room 7712"), "room 7712");
    for word in [
        "reset", "magic", "verify", "invite", "callback", "oauth", "confirm", "token", "login",
    ] {
        assert_eq!(
            scrub_url(&format!("https://a.example/{word}/k3j4")),
            format!("https://a.example/{word}"),
            "{word}"
        );
    }
    assert_eq!(
        scrub_url("https://a.example/about/k3j4"),
        "https://a.example/about/k3j4"
    );
}

#[test]
fn a_code_word_before_an_address_still_hides_the_code() {
    assert_eq!(
        scrub_title("Your code for https://acme.example/auth/login is 482913"),
        "Your code for https://acme.example/auth/login is [CODE]"
    );
    assert_eq!(
        scrub_title("see https://a.example/x?token=y and room 4821"),
        "see https://a.example/x and room 4821"
    );
}

#[test]
fn a_data_or_script_address_keeps_its_scheme_alone() {
    assert_eq!(scrub_url("data:text/plain,hello"), "data:");
    assert_eq!(scrub_url("DATA:text/html;base64,PGI+"), "data:");
    assert_eq!(scrub_url("javascript:alert(1)"), "javascript:");
    assert_eq!(scrub_url("about:blank"), "about:blank");
}

/// A secret that runs into an address is kept out whole, and the address with it. A secret the
/// title scan never sees, one inside an address, is left to the address's own cut.
#[test]
fn a_secret_running_into_an_address_is_still_hidden() {
    assert_eq!(
        scrub_title("password=\"hunter2 https://a.example\" saved"),
        "password=\"[SECRET]\" saved"
    );
    // An address glued to `password="` hides the title whole.
    assert_eq!(scrub_title("password=\"abc://hunter2\""), "[SECRET]");
    assert_eq!(scrub_title("password=\"abc://hunter2\" saved"), "[SECRET]");
    assert_eq!(
        scrub_title("password=\"https://a.example hunter2\""),
        "[SECRET]"
    );
    let begin = armour("BEGIN", "");
    let title = format!("{begin}\nMIIEvQIBADANBgkq\nhttps://a.example/x tail");
    assert_eq!(scrub_title(&title), "[SECRET]");
    assert_eq!(
        scrub_title("see https://a.example/token=sk_live_abcd here"),
        "see https://a.example here"
    );
}

/// Token-shaped fixtures, built from parts so no line of this file reads as a real token.
pub(crate) fn github_token() -> String {
    ["ghp", "_aB3dE5gH7jK9mN1pQ3rS5tU7vW9xY1zA3"].concat()
}

pub(crate) fn jwt() -> String {
    ["eyJhbGciOiJIUzI1NiJ9", "eyJzdWIiOiIxIn0", "c2lnbmF0dXJl"].join(".")
}

pub(crate) fn api_key() -> String {
    ["sk-ant", "-api03-abcDEF123456789xyz"].concat()
}

#[test]
fn an_at_inside_a_password_never_ends_the_userinfo() {
    for (pw, want) in [
        ("p@ss/w0rd", "[SECRET]"),
        ("p@ss?x", "[SECRET]"),
        ("p@ss#x", "[SECRET]"),
        ("p@ss\"w0rd", "postgres://db.example.com/app"),
    ] {
        let got = scrub_title(&format!("x postgres://admin:{pw}@db.example.com/app y"));
        assert_eq!(got, format!("x {want} y"), "{pw}");
    }
    // A later `@` in a query must not turn what follows it into the host.
    assert_eq!(scrub_url("https://u:p@a.example/x?k=y@hunter2"), "[SECRET]");
}

#[test]
fn a_keyword_segment_holding_a_secret_is_cut() {
    for seg in [
        format!("token-{}", github_token()),
        format!("reset-{}", jwt()),
        "verify_4111111111111111".into(),
        "token_secret=hunter2".into(),
    ] {
        assert_eq!(
            scrub_url(&format!("https://a.example/{seg}")),
            "https://a.example",
            "{seg}"
        );
    }
}

#[test]
fn only_a_scheme_is_kept_as_one() {
    assert_eq!(
        scrub_url("a.example/p?k=hunter2&next=https://b.example"),
        "a.example/p"
    );
    for t in [
        "4111-1111-1111-1111.https://a.example".to_string(),
        format!("{}.https://a.example", api_key()),
        format!("{}://a.example", api_key()),
        format!("{}.https://a.example", jwt()),
    ] {
        assert_eq!(scrub_title(&t), "[SECRET]", "{t}");
    }
    assert_eq!(
        scrub_url("jdbc:postgresql://u:hunter2@db/app"),
        "jdbc:postgresql://db/app"
    );
}

#[test]
fn brackets_hold_an_ipv6_address_or_the_url_goes() {
    for (url, want) in [
        ("postgres://[admin:hunter2]/app", "[SECRET]"),
        ("postgres://[admin:pa ss]/x", "[SECRET]"),
        // A bracket before the `/` reads as a host, so the address goes whole.
        ("postgres://[user:hunter2]/@db/app", "[SECRET]"),
        ("http://[::1]:/x", "[SECRET]"),
    ] {
        assert_eq!(scrub_url(url), want, "{url}");
    }
    assert_eq!(
        scrub_url("http://[fe80::1%25en0]:80/x"),
        "http://[fe80::1%25en0]:80/x"
    );
}

#[test]
fn a_blanked_address_is_still_a_value() {
    // Glued to `password=`, the address hides the title whole.
    assert_eq!(scrub_title("password=abc://hunter2"), "[SECRET]");
    assert_eq!(scrub_title("password=abc://hunter2 next"), "[SECRET]");
    assert_eq!(
        scrub_title("token: https://a.example/docs Dashboard"),
        "token: [SECRET]"
    );
}

#[test]
fn a_page_in_the_address_keeps_its_scheme_alone_wherever_it_is() {
    assert_eq!(
        scrub_title("data:text/plain,secret notes - Chrome"),
        "data:"
    );
    assert_eq!(scrub_title("javascript:alert(1) - Chrome"), "javascript:");
    assert_eq!(scrub_url("view-source:data:text/html,secret"), "data:");
    assert_eq!(scrub_url(" data:text/html,secret"), "data:");
    assert_eq!(
        scrub_title("Raw data: Q3 - Sheets"),
        "Raw data: Q3 - Sheets"
    );
    assert_eq!(scrub_title("metadata:a,b"), "metadata:a,b");
    // A `data:` page holds a comma; a word glued to `data:` with none is a title's.
    assert_eq!(scrub_title("Raw data:Q3 - Sheets"), "Raw data:Q3 - Sheets");
}

#[test]
fn escaped_quotes_and_two_character_operators_hide_the_value() {
    assert_eq!(
        scrub_title(r#"{"password": "foo\"bar_secret"}"#),
        r#"{"password": "[SECRET]"}"#
    );
    for op in ["==", ":=", "=>"] {
        assert_eq!(
            scrub_title(&format!("password {op} hunter2")),
            format!("password {op} [SECRET]"),
            "{op}"
        );
    }
}

#[test]
fn bearer_gaps_are_crossed_and_basic_titles_are_kept() {
    for gap in ["  ", "\t"] {
        assert_eq!(
            scrub_title(&format!("Authorization: Bearer{gap}abc123def456")),
            format!("Authorization: Bearer{gap}[SECRET]"),
        );
    }
    for t in [
        "Basic settings - Chrome",
        "Basic authentication - MDN",
        "Visual Basic Programming",
        "Bearerstown2026 - Maps",
    ] {
        assert_eq!(scrub_title(t), t);
    }
    // Under its header a Basic token of letters alone is still one.
    assert_eq!(
        scrub_title("Authorization: Basic abcdefghij"),
        "Authorization: Basic [SECRET]"
    );
}

#[test]
fn paths_and_branches_are_not_tokens() {
    for t in [
        "/Users/sam/dev/brain/docs/specs/2026-12-04-checked-notes.md",
        "/Users/sam/projects/client-2026/README.md",
        "feature/PROJ-1234-fix-login-bug",
        "IMG_2026-12-04_Holiday_Photos",
    ] {
        assert_eq!(scrub_title(t), t);
    }
}

#[test]
fn a_bracketed_host_keeps_its_bracket() {
    for t in [
        "see http://[::1] now",
        "see (http://[::1]) now",
        "see http://[2001:db8::1].",
        "[https://a.example]",
    ] {
        assert_eq!(scrub_title(t), t);
    }
}

#[test]
fn an_address_shaped_secret_is_hidden_and_words_still_reach_across_an_address() {
    for (title, want) in [
        ("password=abc://hunter2", "[SECRET]"),
        ("password: abc://hunter2", "password: [SECRET]"),
        ("password=abc://hunter2 saved", "[SECRET]"),
        (
            "Authorization: Bearer abc://hunter2",
            "Authorization: Bearer [SECRET]",
        ),
        (
            "secret https://a.example: hunter2",
            "secret https://a.example: [SECRET]",
        ),
        (
            "482913 https://a.example is your code",
            "[CODE] https://a.example is your code",
        ),
    ] {
        assert_eq!(scrub_title(title), want, "{title}");
    }
}

#[test]
fn a_closing_smart_quote_is_not_part_of_an_address() {
    for (title, want) in [
        // A quote opens the address, but `password=` is glued before it: hidden whole.
        ("password=\u{201c}abc://hunter2\u{201d} saved", "[SECRET]"),
        ("password=\u{2018}abc://hunter2\u{2019} saved", "[SECRET]"),
        (
            "see \u{2018}https://a.example\u{2019} now",
            "see \u{2018}https://a.example\u{2019} now",
        ),
        (
            "see \u{201c}https://a.example\u{201d} now",
            "see \u{201c}https://a.example\u{201d} now",
        ),
    ] {
        assert_eq!(scrub_title(title), want, "{title}");
    }
}

/// A page in an address hides nothing from the key scan: a key that starts on its line and runs on
/// is hidden whole.
#[test]
fn a_key_after_a_page_in_the_address_is_still_hidden() {
    let begin = armour("BEGIN", "");
    for page in ["data:text/plain,a", "javascript:void(0)"] {
        let title = format!("{page} {begin}\nMIIEsecretbodyline");
        assert_eq!(scrub_title(&title), "[SECRET]", "{page}");
    }
}

#[test]
fn a_basic_token_under_its_header_is_hidden_however_it_is_written() {
    for (title, want) in [
        (
            r#"{"Authorization": "Basic opensesame"}"#,
            r#"{"Authorization": "Basic [SECRET]"}"#,
        ),
        (
            r#"Authorization: "Basic opensesame""#,
            r#"Authorization: "Basic [SECRET]""#,
        ),
        (
            "Authorization=Basic opensesame",
            "Authorization=Basic [SECRET]",
        ),
        (
            "-H Authorization:'Basic opensesame'",
            "-H Authorization:'Basic [SECRET]'",
        ),
        ("Basic abc12345", "Basic [SECRET]"),
        ("Basic abcdefg=", "Basic [SECRET]"),
    ] {
        assert_eq!(scrub_title(title), want, "{title}");
    }
}

#[test]
fn quoted_values_end_at_an_unescaped_quote_or_the_line() {
    assert_eq!(
        scrub_title(r#"password="a\\" rest"#),
        r#"password="[SECRET]" rest"#
    );
    assert_eq!(
        scrub_title("password=\"abc\nkeep"),
        "password=\"[SECRET]\nkeep"
    );
}

#[test]
fn an_unseparated_token_is_never_a_name() {
    assert_eq!(scrub_title("Qwertyuiopasdfgh48291"), "[SECRET]");
}

#[test]
fn only_an_address_shaped_page_is_one() {
    for t in [
        "Learn JavaScript: The Good Parts",
        "JavaScript:The Good Parts - Books",
        "Big data:Q3, Q4 - Sheets",
    ] {
        assert_eq!(scrub_title(t), t);
    }
    assert_eq!(
        scrub_title("https://a.example/?u=data:x,y - Chrome"),
        "https://a.example/ - Chrome"
    );
    assert_eq!(scrub_title("data:text/plain,a\nnext"), "data:\nnext");
    assert_eq!(scrub_title("data:,hello world\nnext"), "data:\nnext");
    assert_eq!(scrub_title("data:;base64,SGVsbG8=\nnext"), "data:\nnext");
}

#[test]
fn any_prefix_before_the_slashes_has_its_host_checked() {
    assert_eq!(scrub_url("http://[::1]:hunter2/x"), "[SECRET]");
    assert_eq!(scrub_url("my_app://admin hunter2/x"), "[SECRET]");
    assert_eq!(scrub_url("x_y://a%3Ahunter2%40db/x"), "[SECRET]");
    assert_eq!(scrub_url("my_app://db.example/x"), "my_app://db.example/x");
}

/// An address as the value may be only its start: the word after it goes too, so
/// `password: https://a.example/login hunter2` keeps nothing of the password. A quoted value ends at
/// its quote.
#[test]
fn the_word_after_an_address_value_goes_with_it() {
    assert_eq!(
        scrub_title("password: https://a.example/login hunter2"),
        "password: [SECRET]"
    );
    assert_eq!(
        scrub_title("password=\"see https://a.example/x\" saved"),
        "password=\"[SECRET]\" saved"
    );
}

#[test]
fn a_quoted_bearer_or_basic_token_is_hidden() {
    for (title, want) in [
        (r#"Bearer "abc123def456""#, r#"Bearer "[SECRET]""#),
        (
            "Authorization: Bearer 'abc123def456'",
            "Authorization: Bearer '[SECRET]'",
        ),
        (r#"Bearer \"abc123def456\""#, r#"Bearer \"[SECRET]""#),
        (
            r#"Authorization: Basic "opensesame""#,
            r#"Authorization: Basic "[SECRET]""#,
        ),
        (r#"Basic "dXNlcjpwYXNz1""#, r#"Basic "[SECRET]""#),
        (
            r#".header("Authorization", "Basic opensesame")"#,
            r#".header("Authorization", "Basic [SECRET]")"#,
        ),
        (
            "'Authorization' => 'Basic opensesame'",
            "'Authorization' => 'Basic [SECRET]'",
        ),
        (
            r#"{\"Authorization\": \"Basic opensesame\"}"#,
            r#"{\"Authorization\": \"Basic [SECRET]"}"#,
        ),
        (
            "Authorization - Basic opensesame",
            "Authorization - Basic [SECRET]",
        ),
    ] {
        assert_eq!(scrub_title(title), want, "{title}");
    }
}

#[test]
fn a_prefix_with_a_path_query_fragment_or_userinfo_is_no_scheme() {
    assert_eq!(scrub_url("admin:hunter2@db://x"), "db://x");
    assert_eq!(scrub_url("a.example/reset/x://abc"), "a.example/reset");
    assert_eq!(scrub_url("a.example?next=x://hunter"), "a.example");
    assert_eq!(scrub_url("a.example#x://hunter"), "a.example");
}

#[test]
fn a_page_glued_to_its_scheme_is_read_by_its_line() {
    for (title, want) in [
        ("javascript:;a b", "javascript:"),
        ("javascript:a=1 + 2", "javascript:"),
        ("javascript:var k='Zq9hunter' - x", "javascript:"),
        ("javascript:document.cookie hunter2 - x", "javascript:"),
        ("data:text,hunter2 words", "data:"),
        ("data:text;base64,aGVsbG8gd29ybGQ= x", "data:"),
        ("data:x;base64,aGVsbG8= x", "data:"),
        ("metadata:,b", "metadata:,b"),
        (
            "Learn JavaScript: The Good Parts. Second edition",
            "Learn JavaScript: The Good Parts. Second edition",
        ),
        (
            "JavaScript:The Good Parts - Books",
            "JavaScript:The Good Parts - Books",
        ),
    ] {
        assert_eq!(scrub_title(title), want, "{title}");
    }
}

/// Accepted over redaction: a range of two groups of three after a code word reads as a code,
/// as a narrower reading would print one.
#[test]
fn a_range_after_a_code_word_reads_as_a_code() {
    assert_eq!(
        scrub_title("Code review: 120-150 lines"),
        "Code review: [CODE] lines"
    );
}

/// Any space within a line separates a name, its value and a token, a no break or thin space
/// too; a line break still ends the value.
#[test]
fn a_space_within_a_line_is_any_space_but_a_break() {
    for (title, want) in [
        ("password:\u{a0}hunter2", "password:\u{a0}[SECRET]"),
        ("password\u{a0}: hunter2", "password\u{a0}: [SECRET]"),
        ("Bearer\u{a0}abc123def456", "Bearer\u{a0}[SECRET]"),
        (
            "Card 4111\u{2009}1111\u{2009}1111\u{2009}1111",
            "Card [CARD]",
        ),
        ("Your code is 482\u{3000}913", "Your code is [CODE]"),
        ("password:\nkeep", "password:\nkeep"),
        ("Your code is 482\n913", "Your code is 482\n913"),
    ] {
        assert_eq!(scrub_title(title), want, "{title:?}");
    }
}

/// A number glued before a card cannot take its first groups and leave the rest, and `is` before
/// a code word takes any space within a line after it, but not a longer word.
#[test]
fn a_card_after_a_number_and_a_code_before_is_are_read_whole() {
    for (title, want) in [
        ("Card 100000007 4111 1111 1111 1111", "Card [CARD]"),
        ("Card 100000007\t4111 1111 1111 1111 ok", "Card [CARD] ok"),
        ("482913 is\u{a0}your code", "[CODE] is\u{a0}your code"),
        ("482913 isn't a code", "482913 isn't a code"),
    ] {
        assert_eq!(scrub_title(title), want, "{title:?}");
    }
}

/// A three digit number before a grouped code cannot take its first group and leave the rest.
#[test]
fn a_number_before_a_grouped_code_leaves_none_of_it() {
    for (title, want) in [
        (
            "Room 204 482 913 is your code",
            "Room 204 [CODE] is your code",
        ),
        (
            "Your code for flat 204 482 913",
            "Your code for flat [CODE]",
        ),
    ] {
        assert_eq!(scrub_title(title), want, "{title:?}");
    }
}

/// A zone after `%` in a bracketed host is a name of letters, digits and `.-_` that reads as no
/// secret; anything else takes the address.
#[test]
fn an_ipv6_zone_is_a_plain_name() {
    assert_eq!(
        scrub_url("http://[fe80::1%eth0]/x"),
        "http://[fe80::1%eth0]/x"
    );
    assert_eq!(
        scrub_url("http://[fe80::1%en-0.a_b]/x"),
        "http://[fe80::1%en-0.a_b]/x"
    );
    for url in [
        "http://[fe80::1%]/x",
        "http://[fe80::1%a b]/x",
        "http://[fe80::1%Qwertyuiopasdfgh48291]/x",
    ] {
        assert_eq!(scrub_url(url), "[SECRET]", "{url}");
    }
}

/// A run is a name when at most half its parts mix letters and digits.
#[test]
fn a_run_of_mixed_parts_is_a_token() {
    assert_eq!(
        scrub_title("Mz71-Kq58-river-stone"),
        "Mz71-Kq58-river-stone"
    );
    assert_eq!(scrub_title("Xk92-Qp47-Lm83-Zv15-Bn64"), "[SECRET]");
}

/// A host and a path read as one run are no token: an address the title holds prints as
/// `scrub_url` cuts it.
#[test]
fn a_pull_request_address_is_kept_whole() {
    for url in [
        "https://git.example/QuietHarbor/tidepool/pull/2957",
        "https://code.example.com/NorthwindLabs/lanternfish/pull/2957",
    ] {
        assert_eq!(scrub_url(url), url);
        assert_eq!(scrub_title(url), url);
    }
}

/// Behind a scheme the digits after a host are its port, not a value the host's name assigns.
#[test]
fn a_port_after_a_secret_sounding_host_is_kept() {
    for url in [
        "http://my-keycloak:8080/realms",
        "http://token-service:3000/health",
        "http://secrets:8200/ui",
    ] {
        assert_eq!(scrub_url(url), url);
    }
}

#[test]
fn a_title_or_address_past_the_length_limit_is_hidden_whole() {
    let at_the_limit = "a ".repeat(4096);
    assert_eq!(scrub_title(&at_the_limit), at_the_limit);
    let over = format!("{at_the_limit}a");
    assert_eq!(scrub_title(&over), "[SECRET]");
    let address = format!("https://a.example/{}", "a/".repeat(4087));
    assert_eq!(address.len(), 8192);
    assert_eq!(scrub_url(&address), address);
    assert_eq!(scrub_url(&format!("{address}a")), "[SECRET]");
    // Hidden for its length, so not counted as a glued address.
    let glued = format!("{over}https://a.example");
    assert!(!brain_screen::glued_address(&glued));
    let glued = format!("{}seehttps://a.example", "a ".repeat(4086));
    assert_eq!(glued.len(), 8192);
    assert!(brain_screen::glued_address(&glued));
    assert!(!brain_screen::glued_address(&format!("a{glued}")));
}

#[test]
fn every_media_type_alone_opens_a_page() {
    for media in [
        "application",
        "audio",
        "font",
        "image",
        "message",
        "model",
        "multipart",
        "text",
        "video",
    ] {
        let title = format!("data:{media},Sekrit9x");
        assert_eq!(scrub_title(&title), "data:", "{media}");
    }
}

#[test]
fn every_scheme_is_one_and_a_word_run_into_it_is_not() {
    for scheme in [
        "http", "https", "ftp", "sftp", "ssh", "ws", "wss", "file", "git",
    ] {
        let alone = format!("{scheme}://h.example");
        assert!(!brain_screen::glued_address(&alone), "{alone}");
        let run_in = format!("see{alone}");
        assert!(brain_screen::glued_address(&run_in), "{run_in}");
    }
}

/// Deeper than right after its host, what an address reads as on its own counts for nothing, so
/// a host named `code` keeps its numbers.
#[test]
fn a_number_deep_under_a_host_named_code_is_kept() {
    let t = "https://code.a.example/team/repo/pull/48291";
    assert_eq!(scrub_title(t), t);
}
