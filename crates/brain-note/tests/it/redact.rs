//! Every secret here is made up and put together at run time, so no scanner reads one in the
//! source.

use brain_note::{Redacted, SecretKind, holds_secret, holds_secret_as_written, redact};

const GONE: &str = "[secret removed]";

fn run(c: &str, n: usize) -> String {
    c.repeat(n)
}

fn cat(parts: &[&str]) -> String {
    parts.concat()
}

fn found(text: &str) -> Redacted {
    redact(text).unwrap_or_else(|| panic!("nothing found in {} bytes", text.len()))
}

/// Group `n` of a made-up kit.
fn group(n: usize) -> String {
    let letters = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    (0..4)
        .map(|i| letters[(n * 7 + i * 5 + 3) % 32] as char)
        .collect()
}

fn groups(n: usize) -> Vec<String> {
    (0..n).map(group).collect()
}

fn kit(n: usize) -> String {
    groups(n).join("-")
}

fn ticket() -> String {
    format!("{}.{}", run("aB3_", 8), run("Zq9-x", 17) + "Z")
}

fn invite() -> String {
    format!(
        "brain1-{}-{}-{}-{}-{}",
        run("68", 24),
        run("0a", 16),
        run("1b", 32),
        run("2c", 32),
        ticket()
    )
}

fn pem() -> String {
    let edge = |word: &str| format!("-----{word} {} KEY-----", "PRIVATE");
    format!("{}\n{}\n{}", edge("BEGIN"), run("QUJD", 16), edge("END"))
}

fn tokens() -> Vec<String> {
    vec![
        cat(&["AKIA", &run("Q7", 8)]),
        cat(&["ghp_", &run("a1", 18)]),
        cat(&["github_pat_", &run("a1", 11)]),
        cat(&["glpat-", &run("a1", 10)]),
        cat(&["AIza", &run("a", 35)]),
        cat(&["sk-ant-", "api", &run("a1", 10)]),
        cat(&["sk_", "live_", &run("a1", 10)]),
        cat(&["sk-", &run("a1", 10)]),
        cat(&["whsec_", &run("a1", 10)]),
        cat(&["npm_", &run("a1", 18)]),
        cat(&["hf_", &run("a1", 15)]),
        cat(&["cfpat-", &run("a1", 10)]),
        cat(&["Bearer ", &run("a1", 10)]),
        cat(&["xox", "b-", &run("1", 12)]),
        cat(&["eyJ", &run("a", 12), ".", &run("b", 12), ".", &run("c", 12)]),
        cat(&["hooks.slack.com/", "services/", &run("a1", 10)]),
        cat(&["discord.com/api/", "webhooks/1234/", &run("a1", 10)]),
        cat(&["hooks.zapier.com/", "hooks/catch/1234/", "ab12cd"]),
        cat(&["outlook.office.com/", "webhook/", &run("a1", 10)]),
        cat(&["api.telegram.org/", "bot1234:", &run("a1", 16)]),
        cat(&["Authorization: ", "Basic ", &run("QWJj", 4)]),
        cat(&["SG.", &run("a1", 33)]),
        cat(&["shpat_", &run("a1", 16)]),
        cat(&["shpca_", &run("a1", 16)]),
        cat(&["shppa_", &run("a1", 16)]),
        cat(&["shpss_", &run("a1", 16)]),
        cat(&["pypi-", "AgEIcHlwaS5vcmc", &run("a1", 30)]),
        cat(&["dop_v1_", &run("a1", 32)]),
        cat(&["lin_api_", &run("a1", 20)]),
        cat(&["PMAK-", &run("a1", 12), "-", &run("b2", 17)]),
        cat(&["GOCSPX-", &run("a1", 14)]),
    ]
}

#[test]
fn each_stop_level_kind_is_replaced() {
    let cards = ["4111111111111111".to_string()];
    let mut cases: Vec<(SecretKind, String)> = tokens()
        .into_iter()
        .map(|t| (SecretKind::Token, t))
        .collect();
    cases.extend([
        (SecretKind::PrivateKey, pem()),
        (SecretKind::RecoveryKit, kit(14)),
        (SecretKind::Invite, invite()),
        (SecretKind::Ticket, ticket()),
    ]);
    cases.extend(cards.map(|c| (SecretKind::Card, c)));
    for (kind, secret) in cases {
        let got = found(&format!("use {secret} now"));
        assert_eq!(
            got.clean,
            format!("use {GONE} now"),
            "{kind:?} {}",
            secret.len()
        );
        assert_eq!(got.kinds, [kind], "{secret}");
        assert!(holds_secret(&secret), "{kind:?}");
        assert!(holds_secret_as_written(&secret), "{kind:?}");
    }
}

#[test]
fn each_kind_has_a_name_a_person_reads() {
    use SecretKind::*;
    assert_eq!(
        [
            RecoveryKit,
            Invite,
            Ticket,
            Token,
            PrivateKey,
            AddressPassword,
            Card
        ]
        .map(SecretKind::name),
        [
            "recovery kit",
            "invite",
            "ticket",
            "API key or token",
            "private key",
            "password",
            "card number"
        ]
    );
}

#[test]
fn an_address_keeps_its_scheme_and_host() {
    for (start, password, end) in [
        ("postgres://app:", "hunter22x", "@db.example.com/main"),
        ("postgres://app:", "pa55@w0rdzz", "@db.example.com/x"),
        ("redis://:", "hunter22x", "@db:6379"),
    ] {
        let got = found(&cat(&["use ", start, password, end, " now"]));
        assert_eq!(got.clean, format!("use {start}{GONE}{end} now"));
        assert_eq!(got.kinds, [SecretKind::AddressPassword]);
    }
}

#[test]
fn brains_own_are_found_with_and_without_a_marker() {
    let cases = [
        (SecretKind::RecoveryKit, cat(&["brain-kit1:", &kit(14)])),
        (SecretKind::RecoveryKit, cat(&["BRAIN-KIT1: ", &kit(5)])),
        (SecretKind::RecoveryKit, cat(&["brain-kit1:\n", &kit(5)])),
        (
            SecretKind::RecoveryKit,
            cat(&["brain-kit1:", &groups(9).concat()]),
        ),
        (
            SecretKind::RecoveryKit,
            cat(&["brain-kit1:", &kit(5), "-0089-QR"]),
        ),
        (SecretKind::RecoveryKit, kit(12)),
        (SecretKind::RecoveryKit, cat(&[&kit(14), "-QR"])),
        (SecretKind::Invite, cat(&["brain-invite1:", &run("a1", 40)])),
        (SecretKind::Invite, invite()),
        (SecretKind::Ticket, cat(&["brain-ticket1: ", &ticket()])),
        (SecretKind::Ticket, ticket()),
    ];
    for (kind, secret) in cases {
        let got = found(&format!("use {secret} now"));
        assert_eq!(got.clean, format!("use {GONE} now"), "{secret}");
        assert!(got.kinds.contains(&kind), "{secret}: {:?}", got.kinds);
    }
    // The invite's last part is a ticket, and no part of either is left.
    let got = found(&invite());
    assert_eq!(got.clean, GONE);
}

/// Lines of at most `width`, broken between groups, with `sep` at the end of each.
fn wrap(groups: &[String], sep: &str) -> String {
    groups
        .chunks(8)
        .map(|line| line.join("-"))
        .collect::<Vec<_>>()
        .join(sep)
}

#[test]
fn a_wrapped_kit_is_removed_whole() {
    let mut all = groups(20);
    all.push("QR".into());
    for marker in ["", "brain-kit1:", "brain-kit1:\n"] {
        for sep in ["\n", "-\n", "\r\n", " \n  ", "-  \n", "\n-"] {
            for lower in [false, true] {
                let mut wrapped = wrap(&all[..if marker.is_empty() { 20 } else { 21 }], sep);
                if lower {
                    wrapped = wrapped.to_lowercase();
                }
                let text = format!("here\n{marker}{wrapped}\nKeep this safe.");
                assert_eq!(
                    found(&text).clean,
                    format!("here\n{GONE}\nKeep this safe."),
                    "{marker:?} {sep:?} {lower}"
                );
            }
        }
    }
}

#[test]
fn a_part_of_a_kit_passes() {
    assert_eq!(redact(&kit(11)), None);
    assert_eq!(redact(&wrap(&groups(11), "\n")), None);
}

#[test]
fn only_a_marked_secret_may_never_be_sent() {
    for marked in [
        cat(&["brain-kit1:", &kit(14)]),
        cat(&["brain-invite1:", &run("a1", 20)]),
        cat(&["Brain-Ticket1:", &ticket()]),
    ] {
        assert!(!found(&marked).may_send, "{marked}");
        let both = format!("{marked} {}", tokens()[0]);
        assert!(!found(&both).may_send, "{both}");
    }
    for unmarked in [tokens()[0].clone(), ticket(), invite(), kit(14)] {
        assert!(found(&unmarked).may_send, "{unmarked}");
    }
}

#[test]
fn a_card_needs_an_issuer_and_luhn() {
    for card in [
        "4111111111111111",
        "4111 1111 1111 1111",
        "4111-1111-1111-1111",
        "4222222222222",
        "5555555555554444",
        "2223003122003222",
        "378282246310005",
        "3782 822463 10005",
        "6011111111111117",
        "30569309025904",
        "3530111333300000",
        "6200000000000005",
    ] {
        let got = found(&format!("use {card} now"));
        assert_eq!(got.clean, format!("use {GONE} now"), "{card}");
        assert_eq!(got.kinds, [SecretKind::Card], "{card}");
    }
    // What a person types beside a card is not part of it.
    for after in [" 123", " 12/26", " 2027"] {
        let text = format!("card 4111 1111 1111 1111{after}");
        assert_eq!(found(&text).clean, format!("card {GONE}{after}"), "{after}");
    }
    for no in [
        "4111 1111 1111 1112",
        "4111111111111112",
        "1234567812345670",
        "id4111111111111111",
        "4111111111111111x",
        "4111111111111111_2",
        "v1.4111111111111111",
        "4111111111111111.5",
        "row-4111111111111111",
        "4 1 1 1 1 1 1 1 1 1 1 1 1 1 1 1",
    ] {
        assert_eq!(redact(no), None, "{no}");
    }
}

#[test]
fn a_name_and_value_is_not_stopped() {
    let text = cat(&["password: ", "hunter22x"]);
    assert_eq!(redact(&text), None);
    assert!(holds_secret(&text));
}

#[test]
fn overlapping_hits_are_replaced_once() {
    let jwt = cat(&["eyJ", &run("a", 12), ".", &run("b", 12), ".", &run("c", 12)]);
    let got = found(&format!("use Bearer {jwt} now"));
    assert_eq!(got.clean, format!("use {GONE} now"));
    assert_eq!(got.kinds, [SecretKind::Token]);
}

#[test]
fn only_the_secret_changes() {
    let token = &tokens()[1];
    let text = format!("a\r\n\tb {token} c\r\n{token}\r\n");
    assert_eq!(
        found(&text).clean,
        format!("a\r\n\tb {GONE} c\r\n{GONE}\r\n")
    );
}

#[test]
fn a_wrapped_ticket_or_invite_is_removed_whole() {
    let wrapped = |s: &str| {
        s.as_bytes()
            .chunks(80)
            .map(|c| std::str::from_utf8(c).unwrap())
            .collect::<Vec<_>>()
            .join("\n  ")
    };
    for secret in [
        ticket(),
        cat(&["brain-ticket1:", &ticket()]),
        invite(),
        cat(&["brain-invite1:", &run("a1", 90)]),
    ] {
        let text = format!("here\n{}\nThanks for that.", wrapped(&secret));
        assert_eq!(
            found(&text).clean,
            format!("here\n{GONE}\nThanks for that."),
            "{secret}"
        );
    }
    // A word alone on the next line is not carried.
    let text = cat(&["brain-invite1:", &run("a1", 20), "\nthanks"]);
    assert_eq!(found(&text).clean, format!("{GONE}\nthanks"));
}

#[test]
fn ordinary_text_passes() {
    let words = [
        "that", "this", "with", "from", "have", "will", "what", "when",
    ];
    let listed = words.repeat(3).join("\n");
    let paragraph = words.repeat(4).join(" ");
    for text in [
        "1734912000123456789 and 1234567890123456",
        &format!("{}.{}", run("abcDEF12-_", 4), run("xyzXYZ34-_", 10)),
        &format!("{}.{}", run("a", 33), run("b", 86)),
        &format!("{}.{}", run("a", 32), run("b", 87)),
        &listed,
        &paragraph,
        "the marker is brain-kit1: and then the groups",
        "brain-kit1:, brain-invite1: and brain-ticket1: are the markers",
        "brain1-test",
        "brain1-the-next-version-of-it",
        "commit 9bd54c13d1c8fec277b742851b7da018f64eb050",
        "id 01a29fa8-c367-75f0-b462-55a5c7f300ad",
        "0123-4567-89ab-cdef",
        "/Users/someone/dev/brain/crates/brain-note/src/disclosure.rs",
        "VGhlIHF1aWNrIGJyb3duIGZveCBqdW1wcyBvdmVyIHRoZSBsYXp5IGRvZy4=",
        "msg_01XqzZk3PmV8nTqLrW5sYbDc",
        "let token = std::env::var(\"API_TOKEN\")?;",
        "https://example.com/a/b?c=1",
        "git@github.com:someone/repo.git",
    ] {
        assert_eq!(redact(text), None, "{text}");
    }
}

/// What stands beside a secret and is not part of it.
#[test]
fn what_follows_a_secret_on_the_next_line_stays() {
    for (secret, after) in [
        (cat(&["brain-kit1:", &kit(5)]), "state-of-the-art"),
        (kit(14), "OK then"),
        (cat(&["brain-invite1:", &run("a1", 20)]), "v2.1"),
        (cat(&["brain-invite1:", &run("a1", 20)]), "wonderful"),
        (cat(&["brain-invite1:", &run("a1", 20)]), "version-2 of it"),
    ] {
        let text = format!("{secret}\n{after}");
        assert_eq!(found(&text).clean, format!("{GONE}\n{after}"), "{after}");
    }
}

#[test]
fn an_unmarked_kit_is_fours_joined_by_eight_dashes() {
    let lines = |per: usize| {
        groups(12)
            .chunks(per)
            .map(|line| line.join("-"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert_eq!(found(&lines(3)).clean, GONE);
    assert_eq!(redact(&lines(2)), None);
    let fives: Vec<String> = groups(14).iter().map(|g| format!("{g}A")).collect();
    assert_eq!(redact(&fives.join("-")), None);
    assert_eq!(redact(&format!("{}-ABCDE", kit(11))), None);
}

#[test]
fn a_space_on_one_line_ends_a_ticket() {
    let ticket = ticket();
    for at in [10, 60] {
        let parted = format!("{} {}", &ticket[..at], &ticket[at..]);
        assert_eq!(redact(&parted), None, "{at}");
    }
}

fn chunked(s: &str, width: usize, sep: &str) -> String {
    s.as_bytes()
        .chunks(width)
        .map(|c| std::str::from_utf8(c).unwrap())
        .collect::<Vec<_>>()
        .join(sep)
}

#[test]
fn a_wrapped_invite_or_ticket_with_text_after_it_is_removed_whole() {
    for secret in [
        invite(),
        cat(&["brain-invite1:", &invite()["brain1-".len()..]]),
        ticket(),
        cat(&["brain-ticket1:", &ticket()]),
    ] {
        for width in [72, 80, 120] {
            for sep in ["\n", "\n\n", "\r\n\r\n", "\n> "] {
                let text = format!("{} (expires Friday)", chunked(&secret, width, sep));
                assert_eq!(
                    found(&text).clean,
                    format!("{GONE} (expires Friday)"),
                    "{width} {sep:?} {secret}"
                );
            }
        }
    }
}

#[test]
fn a_double_spaced_or_quoted_kit_is_removed_whole() {
    let all = groups(14);
    for marker in ["", "brain-kit1:"] {
        for sep in ["\n\n", "-\n\n", "-\r\n\r\n", "\n> ", "-\n> "] {
            let text = format!("{marker}{}\nKeep this safe.", wrap(&all, sep));
            assert_eq!(
                found(&text).clean,
                format!("{GONE}\nKeep this safe."),
                "{marker:?} {sep:?}"
            );
        }
    }
}

#[test]
fn a_dash_at_a_line_end_carries_a_kit_into_a_line_with_text_after_it() {
    for marker in ["", "brain-kit1:"] {
        for last in ["3AFK", "QR"] {
            let text = format!("{marker}{}-\n{last} (keep safe)", kit(14));
            assert_eq!(
                found(&text).clean,
                format!("{GONE} (keep safe)"),
                "{marker:?} {last}"
            );
        }
    }
}

#[test]
fn a_marker_on_its_own_paragraph_still_marks() {
    for text in [
        cat(&["brain-kit1:\n\n", &kit(14)]),
        cat(&["brain-invite1:\r\n\r\n", &invite()["brain1-".len()..]]),
    ] {
        let got = found(&text);
        assert!(!got.may_send, "{text}");
        assert_eq!(got.clean, GONE, "{text}");
    }
}

#[test]
fn a_card_with_a_code_joined_by_a_dash_is_found() {
    for (card, after) in [
        ("4111111111111111", "-123"),
        ("4111 1111 1111 1111", "-12/26"),
        ("4111-1111-1111-1111", "-123"),
    ] {
        assert_eq!(
            found(&format!("{card}{after}")).clean,
            format!("{GONE}{after}"),
            "{card}{after}"
        );
    }
}

#[test]
fn touching_spans_are_replaced_once() {
    let two = tokens()[0].repeat(2);
    assert_eq!(found(&two).clean, GONE);
}

#[test]
fn a_tail_outside_the_alphabet_stays() {
    let text = format!("{}-089", kit(14));
    assert_eq!(found(&text).clean, format!("{GONE}-089"));
}

#[test]
fn a_ticket_is_not_followed_over_a_long_gap() {
    let ticket = ticket();
    let parted = format!("{}\n{}{}", &ticket[..50], " ".repeat(65), &ticket[50..]);
    assert_eq!(redact(&parted), None);
}

/// Each of these takes minutes when a start inside a run already read is read again.
#[test]
fn a_large_paste_is_read_in_one_pass() {
    let started = std::time::Instant::now();
    for unit in ["1111 ", "ABCD-", "brain1-", "a."] {
        redact(&unit.repeat(200_000 / unit.len()));
    }
    let took = started.elapsed();
    assert!(took.as_secs() < 30, "{took:?}");
}
