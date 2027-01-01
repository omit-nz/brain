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
        cat(&["SG.", &run("a1", 11), ".", &run("b2", 22)]),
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

/// Chinese and Japanese are typed with no space before a pasted secret, and a letter that no
/// secret is written with is no part of one.
#[test]
fn a_secret_against_a_letter_outside_ascii_is_found() {
    let secrets = [
        cat(&["sk-", "proj-", &run("a1", 20)]),
        cat(&["sk-ant-", "oat01-", &run("a1", 20)]),
        "4111111111111111".to_string(),
        ticket(),
    ];
    let beside = [
        ("\u{9375}\u{306f}", ""),
        ("", "\u{3067}\u{3059}"),
        ("\u{9375}\u{306f}", "\u{3067}\u{3059}"),
        ("caf\u{e9}", ""),
        ("", "\u{e9}"),
    ];
    let mut missed = Vec::new();
    for secret in &secrets {
        for (before, after) in beside {
            let text = format!("{before}{secret}{after}");
            let clean = redact(&text).map(|found| found.clean);
            if clean != Some(format!("{before}{GONE}{after}")) {
                missed.push(text);
            }
        }
    }
    assert!(missed.is_empty(), "{missed:#?}");
}

#[test]
fn a_card_is_found_whatever_touches_the_far_end_of_its_run() {
    let visa = "4111 1111 1111 1111";
    let solid = "4111111111111111";
    let missed: Vec<String> = [
        ("charge ", visa, " 49.99"),
        ("charge ", solid, " 49.99"),
        ("charge ", visa, " 10.00 EUR"),
        ("charge ", visa, " 3ds fails"),
        ("charge ", visa, " 1st of the month"),
        ("charge ", visa, " 2pm"),
        ("charge ", visa, " 100EUR"),
        ("charge ", visa, " 12-month plan"),
        ("charge ", visa, "-exp 12/26"),
        ("amount 12.50 ", solid, ""),
        ("Q4 ", visa, ""),
        ("v2 ", solid, ""),
        ("step 1.2 ", visa, ""),
        // A dash that leads on from a number of the same run parts them, as a space does.
        ("Q4-", solid, ""),
        ("ref 12-", solid, ""),
    ]
    .into_iter()
    .filter_map(|(before, card, after)| {
        let text = format!("{before}{card}{after}");
        let got = redact(&text).map(|found| (found.clean, found.kinds));
        let gone = (format!("{before}{GONE}{after}"), vec![SecretKind::Card]);
        (got != Some(gone)).then_some(text)
    })
    .collect();
    assert!(missed.is_empty(), "{missed:#?}");
}

#[test]
fn a_number_before_a_card_does_not_take_its_match() {
    for number in ["400000000000", "400000000018"] {
        for card in ["4111 1111 1111 1111", "4111-1111-1111-1111"] {
            let text = format!("ref {number} {card}");
            assert_eq!(found(&text).clean, format!("ref {GONE}"), "{text}");
        }
        // A four digit number before it takes a match too.
        let text = "ref 4008 4111 1111 1111 1111";
        assert_eq!(found(text).clean, format!("ref {GONE}"), "{text}");
        // The card is in a match that is taken, so the list it stands in does not spare half.
        let text = format!("1234 5678 {number} 4111 1111 1111 1111");
        assert_eq!(found(&text).clean, format!("1234 5678 {GONE}"), "{text}");
    }
}

#[test]
fn a_shorter_match_inside_a_card_does_not_cut_it_short() {
    // The thirteen digits are a card by themselves, and so are all nineteen.
    let text = "ref 4000 4222222222222 06";
    assert_eq!(found(text).clean, format!("ref {GONE}"));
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
        &format!("{}.{}-", run("a", 32), run("b", 86)),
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
        (
            cat(&["brain-invite1:", &run("a1", 20)]),
            "version-2-of-the-notes is out",
        ),
        (
            cat(&["brain-kit1:", &groups(8).concat()]),
            "Internationalisation matters",
        ),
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
    // A marked kit is followed for as long as its groups go on.
    for unit in ["ABCD ", "ABCD\n", "ABCDEFGH\n"] {
        redact(&cat(&["brain-kit1: ", &unit.repeat(200_000 / unit.len())]));
    }
    // Nor is the rest of a line read again at each group of it.
    redact(&cat(&["brain-kit1:\nAAAA\n", &"AAAA-".repeat(40_000)]));
    // Nor is what stands before each run after a key's header, where none holds a capital.
    let header = format!("-----BEGIN {} KEY-----", "PRIVATE");
    redact(&format!(
        "{header} {}",
        format!("{} ", run("+", 32)).repeat(16_000)
    ));
    // A shape's next match is looked for from near the end of the last one, never from each byte
    // of one that runs the whole paste, and never at the same byte again.
    let address = cat(&[&run("a", 200_000), "://u:", "hunter22x", "@db"]);
    for text in [
        run("AKIA", 50_000),
        format!("{} ", tokens()[9]).repeat(5_000),
        address,
    ] {
        found(&text);
    }
    let took = started.elapsed();
    assert!(took.as_secs() < 30, "{took:?}");
}

const AFTER: &str = "\nKeep this safe.";

/// Wraps `marker` and `body` by width at 20 to 120 columns, with the kit starting a line and with
/// room on its first line for only 1 to 4 characters of `body`, and finds nothing of it left.
fn removed_whole_at_every_width(marker: &str, body: &str) {
    let mut left = Vec::new();
    for width in 20..=120 {
        for first in 0..=4 {
            for sep in ["\n", "\r\n", "\n> "] {
                let (lead, kit) = match first {
                    0 => (
                        "here\n".to_string(),
                        chunked(&cat(&[marker, body]), width, sep),
                    ),
                    n => (
                        format!("{} ", run("x", width - marker.len() - n - 1)),
                        cat(&[marker, &body[..n], sep, &chunked(&body[n..], width, sep)]),
                    ),
                };
                let clean = redact(&format!("{lead}{kit}{AFTER}")).map(|found| found.clean);
                if clean != Some(format!("{lead}{GONE}{AFTER}")) {
                    left.push((width, first, sep));
                }
            }
        }
    }
    assert!(
        left.is_empty(),
        "{marker:?}, {} bytes: {} left in part, such as {:?}",
        body.len(),
        left.len(),
        &left[..left.len().min(6)]
    );
}

#[test]
fn a_kit_wrapped_by_width_is_removed_whole() {
    for count in [14, 20] {
        removed_whole_at_every_width("", &kit(count));
        removed_whole_at_every_width("brain-kit1:", &kit(count));
    }
}

#[test]
fn a_split_group_ends_at_a_words_end() {
    // Two characters and two more make a group: two and five do not.
    let got = found(&format!("{}-AB\nCDEFG", kit(12)));
    assert_eq!(got.clean, format!("{GONE}\nCDEFG"));
    // Nor does an unmarked kit's split group take a digit outside its letters.
    let got = found(&format!("{}-AB\nC9 now", kit(12)));
    assert_eq!(got.clean, format!("{GONE}\nC9 now"));
}

#[test]
fn a_marked_kit_typed_with_spaces_or_no_dashes_is_removed_whole() {
    for count in [14, 20] {
        for marker in ["brain-kit1:", "brain-kit1: "] {
            removed_whole_at_every_width(marker, &groups(count).concat());
            removed_whole_at_every_width(marker, &groups(count).join(" "));
        }
    }
    let spaced = |count: usize| groups(count).join(" ");
    for secret in [
        cat(&["brain-kit1: ", &spaced(20)]),
        cat(&["brain-kit1:\n", &spaced(20)]),
        cat(&["brain-kit1: ", &spaced(8)]),
        cat(&["brain-kit1: ", &spaced(20), " QR"]),
        cat(&["brain-kit1: ", &spaced(4), "-", &kit(8)]),
        cat(&["brain-kit1: ", &spaced(6), "\n", &kit(6)]),
        // A first group alone, a dash on the next line, then groups parted by blanks.
        cat(&["brain-kit1:\n", &kit(1), "\n", &kit(2), "\n", &spaced(11)]),
        // The same with only two groups on the line after the dashed one.
        cat(&[
            "brain-kit1:\n",
            &kit(1),
            "\n",
            &kit(2),
            "\n",
            &spaced(2),
            "\n",
            &spaced(11),
        ]),
        cat(&["brain-kit1: ", &spaced(6), "-", &kit(2), "\n", &spaced(6)]),
        cat(&["brain-kit1: ", &spaced(6), "\n", &groups(6).join("\t")]),
        // What is taken today: a long run after a dash.
        cat(&["brain-kit1:", &kit(3), "-", &groups(9).concat()]),
    ] {
        let got = found(&format!("{secret}{AFTER}"));
        assert_eq!(got.clean, format!("{GONE}{AFTER}"), "{secret}");
        assert!(!got.may_send, "{secret}");
    }
    // Nor does what ends the line after the dashed one hide the kit.
    let start = cat(&["brain-kit1:\n", &kit(1), "\n", &kit(2), "\n", &spaced(11)]);
    for end in [".", ")", "\"", " again"] {
        let got = found(&cat(&[&start, end]));
        assert_eq!(got.clean, format!("{GONE}{end}"), "{end:?}");
    }
    // With no dash to say the kit goes on, its last line stays when words follow on it.
    let dashless = groups(20).concat();
    let text = cat(&["brain-kit1:", &chunked(&dashless, 30, "\n"), " (keep safe)"]);
    assert_eq!(
        found(&text).clean,
        format!("{GONE}\n{} (keep safe)", &dashless[60..])
    );
    // A later line that holds more than groups stays, as does a long word on the kit's line.
    for after in [
        "\nKeep this now.",
        "\nKeep this somewhere",
        " somewhere",
        "\n",
    ] {
        let got = found(&cat(&["brain-kit1: ", &spaced(14), after]));
        assert_eq!(got.clean, format!("{GONE}{after}"), "{after:?}");
    }
    // A kit that ends the text loses its short group too, and a dash with no group after it stays.
    assert_eq!(
        found(&cat(&["brain-kit1: ", &spaced(14), " QR"])).clean,
        GONE
    );
    let got = found(&cat(&["brain-kit1:", &kit(14), "- (keep safe)"]));
    assert_eq!(got.clean, format!("{GONE}- (keep safe)"));
    // A kit typed with dashes takes no word from a later line that no dash leads to.
    for after in ["\nKeep it safe", "\nThat was fine", "\nKeep this now"] {
        let got = found(&cat(&["brain-kit1:", &kit(14), after]));
        assert_eq!(got.clean, format!("{GONE}{after}"), "{after:?}");
    }
    // Words on the kit's line end it at the first that cannot be a group.
    let got = found(&format!("brain-kit1: {} (keep safe)", spaced(14)));
    assert_eq!(got.clean, format!("{GONE} (keep safe)"));
    let got = found(&format!("brain-kit1: {} to me", spaced(14)));
    assert_eq!(got.clean, format!("{GONE} to me"));
    // Prose after a marker is no kit, nor are fewer than 8 groups parted by spaces.
    for prose in [
        "brain-kit1: and then the rest of it was lost".to_string(),
        "brain-kit1: keep this safe with your other things".to_string(),
        "the marker is brain-kit1:\nThat was fine".to_string(),
        cat(&["brain-kit1: ", &spaced(7)]),
    ] {
        assert_eq!(redact(&prose), None, "{prose}");
    }
}

/// A list of `count` four digit numbers parted by `sep`, the same for the same `seed`.
fn numbers(seed: u64, count: usize, sep: &str) -> String {
    let mut state = seed;
    (0..count)
        .map(|_| {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            format!("{:04}", (state >> 33) % 10_000)
        })
        .collect::<Vec<_>>()
        .join(sep)
}

#[test]
fn a_list_of_numbers_is_not_a_card() {
    let mut lists = vec![
        "open 3000 3001 4000 4001 5000 5173 6006 8000 8080 9000 please".to_string(),
        "open 3000-3001-4000-4001-5000-5173-6006-8000-8080-9000 please".to_string(),
        "3000 3001 4000 4001 5000 5173".to_string(),
        // Its first four and its last four both pass, and it is a list all the same.
        "3000 3001 4000 4001 5000 5175".to_string(),
        "9000 8080 3000 3001 4000 4001".to_string(),
    ];
    for seed in 0..500 {
        for count in [20, 50] {
            lists.push(numbers(seed, count, " "));
        }
    }
    let taken: Vec<&String> = lists.iter().filter(|l| redact(l).is_some()).collect();
    assert!(
        taken.is_empty(),
        "{} of {}, such as {:?}",
        taken.len(),
        lists.len(),
        &taken[..taken.len().min(3)]
    );
    assert!(!holds_secret(&lists[0]));
    // One number beside a card is an order number or a last four, not a list.
    for text in ["order 1234 4111 1111 1111 1111", "4111 1111 1111 1111 1299"] {
        assert_eq!(found(text).kinds, [SecretKind::Card], "{text}");
    }
    // Two are, and the card among them passes.
    assert!(redact("order 1234 5678 4111 1111 1111 1111").is_none());
    // Four numbers alone that pass are a card.
    assert_eq!(found("3000 3001 4000 4001").kinds, [SecretKind::Card]);
}

#[test]
fn a_card_beside_other_numbers_is_still_found() {
    let visa = "4111 1111 1111 1111";
    let amex = "3782 822463 10005";
    for (before, card, after) in [
        ("order 12 ", visa, ""),
        ("", visa, " 12 2027"),
        ("", visa, " 12/27 123"),
        ("", visa, " 123"),
        ("", visa, " 2027"),
        ("", visa, " 2027 80"),
        ("2027 ", visa, ""),
        ("1999 ", visa, ""),
        ("", visa, " 90 250 15000"),
        ("", "4000 0000 0000 0000 006", ""),
        ("", "400000 0000000000006", ""),
        // A list of four digit numbers has no longer group, so none of these is one.
        ("", amex, " 1234"),
        ("", "4111111111111111", " 1299"),
        ("1234 ", "400000 0000000000006", " 5678"),
    ] {
        let got = found(&format!("{before}{card}{after}"));
        assert_eq!(got.clean, format!("{before}{GONE}{after}"), "{card}{after}");
        assert_eq!(got.kinds, [SecretKind::Card], "{card}");
    }
    let two = format!("{visa} 2027 5555 5555 5555 4444");
    assert_eq!(found(&two).clean, format!("{GONE} 2027 {GONE}"));
    for two in [
        format!("{visa} 5555 5555 5555 4444"),
        format!("{visa} {amex}"),
    ] {
        assert_eq!(found(&two).clean, format!("{GONE} {GONE}"), "{two}");
    }
}

#[test]
fn a_port_or_a_slot_in_an_address_is_no_password() {
    for text in [
        r#"{"api":"http://localhost:3000","owner":"me@example.com"}"#,
        r#"{"registry":"http://localhost:4873","@acme/ui":"1.2.0"}"#,
        "{'api':'http://localhost:65535','owner':'me@example.com'}",
        r#"{"api":"http://localhost:3000"}{"to":"a@b"}"#,
        "postgres://user:${DB_PASSWORD}@localhost/db",
        "postgres://user:<password>@localhost/db",
        "postgres://user:{{password}}@localhost/db",
        r#"{"cors":["http://localhost:3000"],"owner":"me@example.com"}"#,
        r#"fetch("http://localhost:3000");import("@scope/pkg")"#,
    ] {
        assert_eq!(redact(text), None, "{text}");
        // Storage still leaves it out, as it did before there was a guard.
        assert!(holds_secret(text), "{text}");
    }
    let stopped = |password: &str| {
        let text = cat(&["postgres://app:", password, "@db.example.com/main"]);
        let got = found(&text);
        assert_eq!(
            got.clean,
            format!("postgres://app:{GONE}@db.example.com/main"),
            "{password}"
        );
        assert_eq!(got.kinds, [SecretKind::AddressPassword], "{password}");
    };
    for password in [
        "pa\"ss\"word",
        "it's-4-secret",
        "pa<ss>word",
        "<Passw0rd!>",
        "x<password>",
        "<password>x",
        "${DB_PASSWORD}9",
        "$uperSecret",
        "Admin!(2024)",
        "2024,Sommar!",
        "1234?abcd",
        "1234#abc",
        "2024\"x",
        "123456\",x",
        "pw3000\",x",
        "123456\")x",
        "pw3000\")x",
        "2024\"x)",
    ] {
        stopped(password);
    }
    // No quote after the digits, so these stay stopped.
    let text = "http://localhost:8080,admin@example.com";
    assert_eq!(found(text).kinds, [SecretKind::AddressPassword], "{text}");
}

#[test]
fn a_port_before_a_query_is_not_a_password() {
    for text in [
        "https://example.com:8443?user=me@example.com",
        "http://localhost:3000?email=a@b.com",
    ] {
        assert_eq!(redact(text), None, "{text}");
    }
}

#[test]
fn a_key_header_with_no_key_after_it_passes() {
    let edge = |word: &str| format!("-----{word} RSA {} KEY-----", "PRIVATE");
    let begin = edge("BEGIN");
    let body = run("QUJD", 8);
    for text in [
        format!("The file starts with a {begin} header, and then the lines."),
        format!("look for {begin}"),
        format!("{begin}\n{}", &body[..31]),
        format!("grep for `{begin}` in crates/brain/src/sessions/parse/format/handler.rs"),
        format!("`{begin}` came in at 7ddc9a35d395bf039366de812f2e9fb4257e568c"),
        format!("`{begin}` is read in /Users/someone/dev/brain/crates/brain/src"),
        format!("`{begin}` is read in ~/Documents/someone/brain/crates/brain/src"),
        // One run from the root, however long.
        format!(
            "`{begin}` is in /Users/someone/dev/brain/crates/AppleDoubleHandling/SessionParser"
        ),
    ] {
        assert_eq!(redact(&text), None, "{text}");
        assert!(holds_secret(&text), "{text}");
    }
    for key in [
        format!("{begin}\n{body}"),
        format!("{begin}\n{}", &body[..32]),
        format!("{begin}\nProc-Type: 4,ENCRYPTED\nDEK-Info: AES-128-CBC,0A\n\n{body}"),
        format!("{begin}\nComment: made up\n\n{body}"),
        format!("{begin}\\n{body}"),
        format!("{begin} {body}"),
        format!("{begin}\nQUJD\n{}", edge("END")),
        // As first lines of real keys read, with no END line: escaped as in JSON, indented,
        // quoted, and behind a path.
        format!("{begin}\\r\\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASC"),
        format!("{begin}\\nb3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAA\\n"),
        format!("{begin}\n    MC4CAQAwBQYDK2VwBCIEIPtxQUJDQUJD"),
        format!("{begin}\n> lQOYBFqujdQUJDQUJDQUJDQUJDQUJDQUJD"),
        format!("{begin} in src/keys/dev\nMIIEowIBAAKCAQEAujdQUJDQUJDQUJDQUJD"),
        // JSON may write `/` as `\/`, so that a run of key text starts with one.
        format!("{begin}\\nMIIEowIBAAKCAQEA\\/ujdQUJDQUJDQUJDQUJDQUJDQUJDQUJD"),
    ] {
        let got = found(&format!("use {key}"));
        assert_eq!(got.clean, format!("use {GONE}"), "{key}");
        assert_eq!(got.kinds, [SecretKind::PrivateKey], "{key}");
    }
    // A loose shape stays stopped: a missed secret is worse than a false alarm.
    for text in [
        cat(&["use s", "k-learn-contrib-imbalanced-ensemble"]),
        cat(&["class s", "k-cube-grid-container-item"]),
        cat(&["Bear", "er authentication-is-required"]),
        cat(&["Bear", "er YOUR_ACCESS_TOKEN_HERE"]),
    ] {
        assert_eq!(found(&text).kinds, [SecretKind::Token], "{text}");
    }
}

/// The first lines of a public test key, behind `//` with no space, and no END line.
#[test]
fn a_key_commented_with_slashes_and_cut_short_is_stopped() {
    let begin = format!("-----BEGIN {} KEY-----", "PRIVATE");
    let lines = [
        "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQC7VJTUt9Us8cKj",
        "MzEfYyjiWA4R4BCqzqDrmrYkM0GFsiDRoGXqDGVU2MMnAKoXdQn6D2R3s1NqhQ3p",
    ];
    for (lead, mark, end) in [
        ("", "//", "\n"),
        ("//", "//", "\n"),
        ("    //", "    //", "\n"),
        ("\t//", "\t//", "\r\n"),
        ("> //", "> //", "\n"),
        // A line of a diff.
        ("-//", "-//", "\n"),
        ("+//", "+//", "\n"),
        // The mark, a blank, and then the comment.
        ("+ //", "+ //", "\n"),
        ("++ //", "++ //", "\n"),
        (" * //", " * //", "\n"),
        ("# //", "# //", "\n"),
        ("| //", "| //", "\n"),
    ] {
        let body: String = lines
            .iter()
            .map(|line| format!("{end}{mark}{line}"))
            .collect();
        let got = redact(&format!("{lead}{begin}{body}")).map(|found| found.clean);
        assert_eq!(got, Some(format!("{lead}{GONE}")), "{lead:?} {end:?}");
    }
    // A path from the root stays one: after one slash, or after two that do not start a line.
    let path = "Users/someone/dev/brain/crates/AppleDoubleHandling/SessionParser";
    for text in [
        format!("`{begin}` is in\n/{path}"),
        format!("`{begin}` is in\n    /{path}"),
        format!("`{begin}` is at file:///{path}"),
    ] {
        assert_eq!(redact(&text), None, "{text}");
    }
}

/// Takes minutes when every card of a line is looked for again for every group of it.
#[test]
fn a_long_line_of_cards_is_read_in_one_pass() {
    let line = "4111 1111 1111 1111 ".repeat(50_000);
    let started = std::time::Instant::now();
    assert_eq!(found(&line).clean, format!("{GONE} ").repeat(50_000));
    let took = started.elapsed();
    assert!(took.as_secs() < 30, "{took:?}");
}

#[test]
fn markup_between_a_marker_and_its_secret_still_marks() {
    let parts = invite()["brain1-".len()..].to_string();
    for (marker, secret, kind) in [
        ("kit", kit(14), SecretKind::RecoveryKit),
        ("kit", kit(5), SecretKind::RecoveryKit),
        ("invite", parts, SecretKind::Invite),
        ("invite", invite(), SecretKind::Invite),
        ("invite", run("a1", 20), SecretKind::Invite),
        ("ticket", ticket(), SecretKind::Ticket),
        ("ticket", run("aB3_", 8), SecretKind::Ticket),
    ] {
        for (before, between, after) in [
            ("**", "** ", ""),
            ("", " `", "`"),
            ("`", "` ", ""),
            ("", "\u{a0}", ""),
            ("", " **", "**"),
            ("**", "**\n", ""),
            ("", "\n`", "`"),
            ("", "\n**", "**"),
            ("", " \"", "\""),
            ("", "'", "'"),
            ("", " (", ")"),
            ("", " [", "]"),
            ("", " {", "}"),
            ("", " <", ">"),
            ("", " \\\"", "\\\""),
            ("", " \u{201c}", "\u{201d}"),
            ("", " \u{2018}", "\u{2019}"),
            ("", " \u{ab}", "\u{bb}"),
            ("", " \u{201e}", "\u{201c}"),
            ("", " ~~", "~~"),
            ("", " | ", " |"),
            ("", " *", "*"),
            ("", "\n\"", "\""),
            ("", "\n  (\"", "\")"),
            ("\"", "\" \"", "\""),
            ("(", ") ", ""),
            ("[", "] ", ""),
        ] {
            let text = format!("{before}brain-{marker}1:{between}{secret}{after}");
            let got = found(&text);
            assert!(!got.may_send, "{text}");
            assert_eq!(got.clean, format!("{before}{GONE}{after}"), "{text}");
            assert!(got.kinds.contains(&kind), "{text}: {:?}", got.kinds);
        }
    }
}

#[test]
fn each_quote_bracket_and_mark_may_stand_after_a_marker() {
    let ticket = ticket();
    for mark in "`\"'\u{201c}\u{201d}\u{201e}\u{2018}\u{2019}\u{201a}\u{ab}\u{bb}\u{2039}\u{203a}()[]{}<>\\*~|".chars()
    {
        for between in [format!(" {mark}"), format!("\n{mark}")] {
            let text = format!("brain-ticket1:{between}{ticket}");
            let got = found(&text);
            assert!(!got.may_send, "{text}");
            assert_eq!(got.clean, GONE, "{text}");
        }
    }
}

#[test]
fn nothing_but_a_letter_or_a_digit_ends_what_stands_between_a_marker_and_its_secret() {
    let mut between: Vec<String> = (0x21..0x7f_u8)
        .map(char::from)
        .filter(char::is_ascii_punctuation)
        .flat_map(|c| {
            [
                c.to_string(),
                format!(" {c} "),
                format!("\n{c} "),
                format!("{c}\n"),
            ]
        })
        .collect();
    between.extend(
        [
            "::",
            "->",
            " -> ",
            " => ",
            " \u{2192} ",
            "\u{21d2} ",
            " \u{27a1}\u{fe0f} ",
            " \u{2022} ",
            " \u{2026} ",
            "\n---\n",
            "\r\n=> ",
        ]
        .map(String::from),
    );
    between.extend([format!("\n{}\n", run("=", 80)), run("-", 80)]);
    let mut left = Vec::new();
    for (marker, secret, kind) in [
        ("kit", kit(14), SecretKind::RecoveryKit),
        ("kit", kit(5), SecretKind::RecoveryKit),
        ("invite", invite(), SecretKind::Invite),
        ("invite", run("a1", 20), SecretKind::Invite),
        ("ticket", ticket(), SecretKind::Ticket),
        ("ticket", run("aB3_", 8), SecretKind::Ticket),
    ] {
        for sep in &between {
            let text = format!("here brain-{marker}1:{sep}{secret} now");
            let taken = redact(&text).is_some_and(|got| {
                !got.may_send
                    && got.clean == format!("here {GONE} now")
                    && got.kinds.contains(&kind)
            });
            if !taken {
                left.push(text);
            }
        }
    }
    assert!(
        left.is_empty(),
        "{} such as {:#?}",
        left.len(),
        &left[..left.len().min(3)]
    );
}

/// A ticket may itself start with `-` or `_`: read only from its first letter or digit, it is a
/// character short, and a narrow wrap is no longer followed.
#[test]
fn a_marked_ticket_that_starts_with_a_dash_or_underscore_is_taken_whole() {
    for first in ["-", "_", "-_"] {
        let ticket = cat(&[first, &ticket()[first.len()..]]);
        let rule = format!("{} ", run("-", 40));
        for sep in ["", "=", ": ", " - ", " -> ", "\n_ ", &rule] {
            for width in [1, 5, ticket.len()] {
                let text = cat(&[
                    "brain-ticket1:",
                    sep,
                    &chunked(&ticket, width, "\n"),
                    " now",
                ]);
                let got = found(&text);
                assert!(!got.may_send, "{text}");
                assert_eq!(got.clean, format!("{GONE} now"), "{text}");
            }
        }
    }
}

#[test]
fn a_marker_named_in_prose_with_punctuation_after_it_passes() {
    for prose in [
        "the marker is brain-kit1:.",
        "brain-kit1: = then the groups",
        "brain-ticket1: -> see the notes",
        "brain-invite1: \u{2192} and so on",
        "brain-kit1: - keep it safe\n- and apart",
        "set brain-ticket1: = \"\"; and then",
        "brain-kit1:, brain-invite1:, brain-ticket1:",
        "| brain-kit1: | the recovery kit |",
        "brain-ticket1:\n\n## What it holds",
    ] {
        assert_eq!(redact(prose), None, "{prose}");
    }
}

/// Only the last `-` and `_` before a secret can be its start: read from each one of a long
/// rule, a paste takes the square of its length.
#[test]
fn a_long_rule_after_a_marker_is_read_in_one_pass() {
    let text = cat(&[
        "brain-ticket1:",
        &run("-", 200_000),
        "\n",
        &ticket(),
        " now",
    ]);
    // The shapes are compiled once, outside what is timed.
    redact("");
    let started = std::time::Instant::now();
    assert_eq!(found(&text).clean, format!("{GONE} now"));
    let took = started.elapsed();
    assert!(took.as_secs() < 30, "{took:?}");
}

/// A made-up id in a UUID's shape.
fn guid() -> String {
    [
        run("a1", 4),
        run("b2", 2),
        run("c3", 2),
        run("d4", 2),
        run("e5", 6),
    ]
    .join("-")
}

#[test]
fn a_teams_webhook_is_taken_whole() {
    let tail = |at: &str| {
        cat(&[
            &guid(),
            at,
            &guid(),
            "/IncomingWebhook/",
            &run("a1", 16),
            "/",
            &guid(),
        ])
    };
    for (host, secret) in [
        (
            "https://contoso.",
            cat(&["webhook.office.com/", "webhookb2/", &tail("@")]),
        ),
        (
            "https://contoso.",
            cat(&[
                "webhook.office.com/",
                "webhookb2/",
                &tail("@"),
                "/V2",
                &run("Ab1_~", 6),
            ]),
        ),
        (
            "https://",
            cat(&["outlook.office.com/", "webhook/", &tail("@")]),
        ),
        (
            "https://",
            cat(&["outlook.office365.com/", "webhook/", &tail("%40")]),
        ),
    ] {
        let got = found(&format!("post to {host}{secret}."));
        assert_eq!(got.clean, format!("post to {host}{GONE}."), "{secret}");
    }
}

#[test]
fn a_marked_secret_wrapped_near_its_marker_is_still_marked() {
    let ticket = ticket();
    let code = run("aB3_", 14);
    let dashless = groups(14).concat();
    let spaced = groups(14).join(" ");
    let mut cases = Vec::new();
    for head in 1..16 {
        for (marker, body) in [("ticket", &ticket), ("ticket", &code), ("invite", &code)] {
            cases.push(cat(&[
                "brain-",
                marker,
                "1:",
                &body[..head],
                "\n",
                &body[head..],
            ]));
        }
        cases.push(cat(&[
            "brain-kit1:",
            &dashless[..head],
            "\n",
            &dashless[head..],
        ]));
    }
    // Spaces leave fewer than 8 groups on the marker's line.
    for head in 1..8 {
        cases.push(cat(&[
            "brain-kit1: ",
            &spaced[..head * 5 - 1],
            "\n",
            &spaced[head * 5..],
        ]));
    }
    let left: Vec<String> = cases
        .into_iter()
        .filter(|secret| {
            let text = format!("here {secret} (expires Friday)");
            !redact(&text).is_some_and(|got| {
                !got.may_send && got.clean == format!("here {GONE} (expires Friday)")
            })
        })
        .collect();
    assert!(
        left.is_empty(),
        "{} such as {:#?}",
        left.len(),
        &left[..left.len().min(3)]
    );
    // A marker named in prose before a line break is still none.
    for prose in [
        "brain-kit1: and\nthen keep it safe",
        "brain-kit1: authentication\nis broken",
        "brain-ticket1: see\nthe notes",
        "brain-invite1: version_2\nexplained-in.1 the docs",
    ] {
        assert_eq!(redact(prose), None, "{prose}");
    }
    // Wrapped as narrowly as a marker-less ticket may be, one still carries its marker.
    for width in 1..8 {
        let text = cat(&["brain-ticket1:", &chunked(&ticket, width, "\n"), " now"]);
        let got = found(&text);
        assert!(!got.may_send, "{width}");
        assert_eq!(got.clean, format!("{GONE} now"), "{width}");
    }
    // A marked ticket longer than a whole one is still read to its end.
    let text = cat(&["brain-ticket1:", &ticket, "Zq9-x now"]);
    assert_eq!(found(&text).clean, format!("{GONE} now"));
}

/// Only a key's shape is looked for again inside a match of it: an address read again from each
/// of those bytes takes the prompt hook past its budget.
#[test]
fn a_paste_of_long_addresses_is_read_in_one_pass() {
    let text = cat(&[&run("a", 300), "://u:", "hunter22x", "@db "]).repeat(1_000);
    // The shapes are compiled once, outside what is timed.
    redact("");
    let started = std::time::Instant::now();
    assert_eq!(found(&text).kinds, [SecretKind::AddressPassword]);
    let took = started.elapsed();
    assert!(took.as_secs() < 30, "{took:?}");
}

/// Each unit starts an invite that is not whole, so each was read to the end of the text.
#[test]
fn a_large_paste_of_broken_invites_is_read_in_one_pass() {
    let unit = "brain1-00000000-00000000-00000000-00000000-";
    let text = unit.repeat(600_000 / unit.len());
    // The shapes are compiled once, outside what is timed.
    redact("");
    let started = std::time::Instant::now();
    assert_eq!(found(&text).clean, GONE);
    let took = started.elapsed();
    assert!(took.as_secs() < 30, "{took:?}");
}

#[test]
fn a_port_before_a_closing_quote_is_no_password_and_what_follows_stays() {
    for text in [
        r#"{"dsn":"postgres://user:${DB_PASSWORD}@localhost:5432","owner":"me@example.com"}"#,
        r#"{"url":"jdbc:postgresql://localhost:5432","owner":"me@example.com"}"#,
        r#""http://localhost:3000";x="a@b""#,
        r#"{"http://localhost:3000":"me@example.com"}"#,
        r#"url = "http://localhost:3000"+"@me""#,
        "const api = `http://localhost:3000`,to=a@b",
    ] {
        assert_eq!(redact(text), None, "{text}");
    }
    for (before, password, after) in [
        (
            r#"{"redis":"redis://:"#,
            "mysecret",
            r#"@redis.internal:6379","alert":"ops@example.com"}"#,
        ),
        (
            "{'db':'postgres://app:",
            "pa55@w0rd",
            "@db:5432','to':'ops@example.com'}",
        ),
        (
            "postgres://app:",
            "mysecret",
            "@db.example.com?user=me@example.com",
        ),
        (
            "postgres://app:",
            "pa55@w0rd",
            "@localhost:5432?sslcert=a@b",
        ),
        // Digits, a quote and a comma are a password where no quote opened the address.
        ("postgres://app:", "2024\",Sommar", "@db.example.com/main"),
        ("postgres://app:", "1\"}x", "@db.example.com/main"),
        ("\"postgres://app:", "2024\\\",x", "@db.example.com/main\""),
        ("\"postgres://app:", "pa\",ss", "@db.example.com/main\""),
        ("'postgres://app:", "2024\",x", "@db.example.com/main'"),
        ("\"postgres://app:", "what?x=1", "@db.example.com/main\""),
        // No port has six digits, and none holds a letter.
        ("\"postgres://app:", "123456\",x", "@db.example.com/main\""),
        ("\"postgres://app:", "pw30\",x", "@db.example.com/main\""),
        // Only a quote opens a string.
        ("url=postgres://app:", "12=,x", "@db.example.com/main"),
        // A quote the string holds does not close it: escaped, or with a letter after it.
        ("\"postgres://app:", "pa@ss\\\",x", "@db.example.com/main\""),
        ("\"postgres://app:", "pa@ss\"word", "@db.example.com/main\""),
        // A query ends a password only after a host's name.
        ("postgres://app:", "pa@ss?x=1", "@db.example.com/main"),
    ] {
        let got = found(&cat(&[before, password, after]));
        assert_eq!(got.clean, cat(&[before, GONE, after]), "{password}");
    }
}

#[test]
fn a_base64_signing_secret_is_taken_whole() {
    for secret in [
        cat(&["whsec_", "MfKQ9r8G+qrTwjUD8ILPZIo2"]),
        cat(&["whsec_", &run("a1", 6), "/", &run("b2", 6)]),
        cat(&["whsec_", &run("a1", 16), "+", &run("b2", 8), "/c3=="]),
        cat(&["Bear", "er ", &run("a1", 12), "~", &run("b2", 8)]),
    ] {
        let got = found(&format!("use {secret} now"));
        assert_eq!(got.clean, format!("use {GONE} now"), "{secret}");
    }
}

/// A key longer than its shape says leaves none of itself behind.
#[test]
fn a_key_longer_than_its_shape_is_taken_whole() {
    let sendgrid = cat(&["SG.", &run("a1", 11), ".", &run("b2", 30)]);
    for secret in [
        sendgrid.clone(),
        cat(&["AKIA", &run("Q7", 10)]),
        cat(&["AIza", &run("a", 41)]),
        cat(&["npm_", &run("a1", 21)]),
        cat(&["shpat_", &run("a1", 19)]),
        cat(&["shpca_", &run("a1", 19)]),
        cat(&["shppa_", &run("a1", 19)]),
        cat(&["shpss_", &run("a1", 19)]),
        cat(&["pypi-", "AgEIcHlwaS5vcmc", &run("a1", 700)]),
        cat(&["dop_v1_", &run("a1", 35)]),
        cat(&["lin_api_", &run("a1", 23)]),
        cat(&["PMAK-", &run("a1", 12), "-", &run("b2", 20)]),
    ] {
        let got = found(&format!("use {secret} now"));
        assert_eq!(got.clean, format!("use {GONE} now"), "{secret}");
    }
    // The stop that ends a sentence is not the key's.
    let got = found(&format!("use {sendgrid}."));
    assert_eq!(got.clean, format!("use {GONE}."));
}

#[test]
fn an_invite_has_more_than_a_character_in_each_part() {
    for text in [
        "brain1-a-b-c-d-foo",
        "brain1-0-0-0-0-x",
        "brain1-add-bad-cab-fed-up",
        // A digit short of four parts of 8, and the ticket's first character is not counted.
        "brain1-0a0a0a0a-1b1b1b1b-2c2c2c2c-3d3d3d3-a",
    ] {
        assert_eq!(redact(text), None, "{text}");
    }
    // A wrap anywhere in a part still counts the part whole.
    let parts = cat(&[
        "brain1-",
        &run("68", 4),
        "-0a0a\n0a0a-1b1b1b1b-2c2c2c2c-",
        "x (soon)",
    ]);
    assert_eq!(found(&parts).kinds, [SecretKind::Invite], "{parts}");
}

/// Copied out of JSON, a line break is written `\n`, and its `n` stands against the key.
#[test]
fn a_key_with_a_letter_against_it_is_still_found() {
    let secret = cat(&["SG.", &run("a1", 11), ".", &run("b2", 22)]);
    let got = found(&format!(r"KEY:\n{secret} now"));
    assert_eq!(got.clean, format!(r"KEY:\n{GONE} now"));
}

/// A limit: with no dash to say that an unmarked kit goes on, a group alone on a line may be any
/// word.
#[test]
fn a_dashless_wrap_can_leave_a_group_of_an_unmarked_kit() {
    let all = groups(20);
    let (first, rest) = (&all[0], all[1..].join("-"));
    assert_eq!(
        found(&format!("{first}\n{rest}")).clean,
        format!("{first}\n{GONE}")
    );
    assert_eq!(
        found(&format!("{}\nQR", kit(20))).clean,
        format!("{GONE}\nQR")
    );
}

/// A double paste puts one key against the next, and a greedy shape runs into the one after it.
#[test]
fn two_keys_typed_against_each_other_are_both_taken() {
    // Each as it is, and longer than its shape says, in its own alphabet.
    let mut keys: Vec<String> = tokens()
        .into_iter()
        .flat_map(|key| [cat(&[&key, &key[key.len() - 4..]]), key])
        .collect();
    // A header of a real token is longer than the made up one above.
    keys.push(cat(&[
        "eyJ",
        &run("a", 150),
        ".",
        &run("b", 12),
        ".",
        &run("c", 12),
    ]));
    let mut left = Vec::new();
    for first in &keys {
        for second in &keys {
            for between in ["", "=", "/", "+", ".", "-", "_", ":", "@", " "] {
                // The limit `an_sk_key_typed_against_another_secret_is_left` pins.
                let bounded = second.starts_with("sk-") && !second.starts_with("sk-ant-api");
                if bounded && matches!(between, "" | "_") {
                    continue;
                }
                let text = format!("use {first}{between}{second} please");
                let rest = redact(&text).map(|got| got.clean.replace(GONE, ""));
                if !rest.is_some_and(|rest| {
                    rest == "use  please" || rest == format!("use {between} please")
                }) {
                    left.push(text);
                }
            }
        }
    }
    assert!(
        left.is_empty(),
        "{} such as {:#?}",
        left.len(),
        &left[..left.len().min(3)]
    );
}

/// A limit: `sk-` is read only at a word's start, as `task-` ends in it too.
#[test]
fn an_sk_key_typed_against_another_secret_is_left() {
    let (first, second) = (&tokens()[1], cat(&["sk-", &run("a1", 10)]));
    for between in ["", "_"] {
        let got = found(&format!("use {first}{between}{second} now"));
        assert!(got.clean.ends_with("a1a1 now"), "{}", got.clean);
    }
}

/// A part may be short where a whole ticket or the other parts say what it is.
#[test]
fn an_invite_with_a_short_part_is_still_found() {
    let parts = |relay: &str| {
        format!(
            "{relay}-{}-{}-{}",
            run("0a", 16),
            run("1b", 32),
            run("2c", 32)
        )
    };
    for invite in [
        format!("brain1-{}-{}", parts("907dff"), ticket()),
        format!("brain1-a-b-c-d-{}", ticket()),
        // Cut in its ticket.
        format!("brain1-{}-{}", parts("907dff"), &ticket()[..20]),
    ] {
        let got = found(&format!("join with {invite} now"));
        assert_eq!(got.clean, format!("join with {GONE} now"), "{invite}");
        assert_eq!(got.kinds, [SecretKind::Invite], "{invite}");
    }
    let wrapped = format!(
        "brain-invite1:brain1-abc123-{}-{}-\n{}-{} (today)",
        run("0a", 16),
        run("1b", 32),
        run("2c", 32),
        ticket()
    );
    let got = found(&wrapped);
    assert!(!got.may_send);
    assert_eq!(got.clean, format!("{GONE} (today)"));
}

#[test]
fn a_quote_where_an_addresss_password_starts_leaves_it_stopped() {
    for (before, password, after) in [
        (r#""redis://:"#, r#""+"S3cr3t9x"+""#, r#"@db.example.com""#),
        (
            r#""postgres://app:"#,
            r#"",Sommar2024"#,
            r#"@db.example.com/main""#,
        ),
    ] {
        let got = found(&cat(&[before, password, after]));
        assert_eq!(got.clean, cat(&[before, GONE, after]), "{password}");
    }
}

#[test]
fn an_empty_password_is_no_password() {
    for text in [
        r#"{"url":"redis://user:@localhost","email":"a@b.com"}"#,
        "{'url':'redis://:@db:6379','to':'a@b'}",
    ] {
        assert_eq!(redact(text), None, "{text}");
    }
    // One that only starts like a host and a query is a password still.
    let got = found("postgres://app:@t.pw?k=restofpassword@db/main");
    assert_eq!(got.clean, format!("postgres://app:{GONE}@db/main"));
}

/// A limit: a password that holds a host's name and a query after an `@` keeps that part.
#[test]
fn a_password_holding_a_host_and_a_query_keeps_that_part() {
    let got = found("postgres://app:S3cr@t.pw?k=restofpassword@db/main");
    assert_eq!(
        got.clean,
        format!("postgres://app:{GONE}@t.pw?k=restofpassword@db/main")
    );
}

/// A limit: a quote ends a port only when it is the one that opened the address.
#[test]
fn a_port_closed_by_a_quote_that_did_not_open_the_address_is_stopped() {
    let got = found(r#"see http://localhost:3000","a@b""#);
    assert_eq!(got.kinds, [SecretKind::AddressPassword]);
    assert!(got.may_send);
}

/// A limit: what follows a marker, behind any punctuation, is read as the secret: a template's
/// slot too, or a long joined word.
#[test]
fn a_long_slot_after_a_marker_is_taken_for_the_secret() {
    for text in [
        "brain-ticket1:<your-ticket-goes-here>",
        "brain-ticket1: -> authentication-and-authorisation",
    ] {
        assert!(!found(text).may_send, "{text}");
    }
}

/// A double paste of a token in three parts: the last part of the first runs into the header of
/// the second, and a match that starts inside the first could end before the second's signature.
#[test]
fn a_doubled_token_is_taken_whole_whatever_its_parts_hold() {
    // A nested object in a payload starts with `eyJ` too, and a header may be long.
    let nested = cat(&[&run("b", 200), "eyJ", &run("b", 100)]);
    for (header, payload) in [(33, nested), (300, run("b", 40))] {
        let jwt = cat(&[
            "eyJ",
            &run("a", header),
            ".eyJ",
            &payload,
            ".",
            &run("c", 43),
        ]);
        let got = found(&format!("use {jwt}{jwt} now"));
        assert_eq!(got.clean, format!("use {GONE} now"), "{header}");
    }
}

/// What is too short to be a secret is counted in letters and digits: the line breaks and the
/// quotation marks between them are none.
#[test]
fn a_marked_kit_wrapped_into_short_lines_is_stopped() {
    let dashless = groups(14).concat();
    for (first, second, wrap) in [(8, 7, "\n"), (6, 6, "\r\n> ")] {
        let (head, rest) = dashless.split_at(first);
        let (middle, last) = rest.split_at(second);
        let text = cat(&["here brain-kit1:", head, wrap, middle, wrap, last, " ok"]);
        let got = found(&text);
        assert!(!got.may_send, "{text:?}");
        assert_eq!(got.clean, format!("here {GONE} ok"), "{text:?}");
    }
    // Lines that already hold enough between them keep a last one with words on it.
    let (head, last) = dashless.split_at(30);
    let (first, middle) = head.split_at(8);
    let got = found(&cat(&[
        "brain-kit1:",
        first,
        "\n",
        middle,
        "\n",
        last,
        " ok",
    ]));
    assert_eq!(got.clean, format!("{GONE}\n{last} ok"));
}

/// A hard wrap can fall inside the prefix of an invite with no marker.
#[test]
fn an_invite_wrapped_inside_its_prefix_is_found() {
    let invite = invite();
    for at in 1.."brain1-".len() {
        for wrap in ["\n", " \r\n> "] {
            let (head, rest) = invite.split_at(at);
            let got = found(&cat(&["join ", head, wrap, rest, " now"]));
            assert_eq!(got.clean, format!("join {GONE} now"), "{at} {wrap:?}");
            assert_eq!(got.kinds, [SecretKind::Invite], "{at} {wrap:?}");
        }
    }
    // A numbered line under one that ends in the word is no invite.
    let list = "kept in brain\n1-550e8400-e29b-41d4-a716-446655440000";
    assert_eq!(redact(list), None);
}

/// A hard wrap can fall inside a marker, at its hyphen or anywhere else.
#[test]
fn a_marker_wrapped_inside_itself_still_marks() {
    let parts = invite()["brain1-".len()..].to_string();
    for (marker, secret, kind) in [
        ("brain-kit1:", kit(14), SecretKind::RecoveryKit),
        ("BRAIN-KIT1:", kit(5), SecretKind::RecoveryKit),
        ("brain-invite1:", parts, SecretKind::Invite),
        ("brain-invite1:", run("a1", 20), SecretKind::Invite),
        ("brain-ticket1:", ticket(), SecretKind::Ticket),
        ("brain-ticket1:", run("aB3_", 8), SecretKind::Ticket),
    ] {
        for at in 1..marker.len() {
            for wrap in ["\n", " \r\n> "] {
                let (head, rest) = marker.split_at(at);
                let text = cat(&["join ", head, wrap, rest, &secret, " now"]);
                let got = found(&text);
                assert!(!got.may_send, "{text:?}");
                assert_eq!(got.clean, format!("join {GONE} now"), "{text:?}");
                assert!(got.kinds.contains(&kind), "{text:?}: {:?}", got.kinds);
            }
        }
    }
    assert_eq!(redact("the marker is brain-\nticket1: see the notes"), None);
}

/// An encrypted token made with a shared key carries no key of its own: `header..iv.text.tag`.
#[test]
fn an_encrypted_token_with_an_empty_second_part_is_taken_whole() {
    // `{"alg":"dir","enc":"A256GCM"}`, and a header longer than a match is looked back for.
    let short = "eyJhbGciOiJkaXIiLCJlbmMiOiJBMjU2R0NNIn0".to_string();
    let long = cat(&["eyJ", &run("a", 300)]);
    for header in [short, long] {
        // The text may be shorter than any other part, or empty.
        for length in [80, 3, 0] {
            let jwe = cat(&[
                &header,
                "..",
                &run("i", 16),
                ".",
                &run("c", length),
                ".",
                &run("t", 22),
            ]);
            // Pasted twice with next to no text, a long header's second copy is left in part.
            let doubled = (length == 80).then(|| jwe.repeat(2));
            for pasted in [Some(jwe.clone()), doubled].into_iter().flatten() {
                let got = found(&format!("cookie {pasted} here"));
                assert_eq!(got.clean, format!("cookie {GONE} here"), "{pasted}");
                assert_eq!(got.kinds, [SecretKind::Token], "{pasted}");
            }
        }
    }
    // Two dots and no more parts are a range or a path, not such a token.
    let range = cat(&["from eyJ", &run("a", 12), "..", &run("b", 12), " on"]);
    assert_eq!(redact(&range), None);
    // Nor is one whose IV or tag is shorter than any cipher makes it.
    for (iv, tag) in [(9, 22), (16, 9)] {
        let text = cat(&[
            "eyJ",
            &run("a", 12),
            "..",
            &run("i", iv),
            ".",
            &run("c", 12),
            ".",
            &run("t", tag),
        ]);
        assert_eq!(redact(&text), None, "{text}");
    }
}

/// A partner's invite names a folder too: five parts of hex before its ticket.
fn partners_invite() -> String {
    cat(&[
        "brain1-",
        &run("68", 24),
        "-",
        &run("0a", 16),
        "-",
        &run("3d", 16),
        "-",
        &run("1b", 32),
        "-",
        &run("2c", 32),
        "-",
        &ticket(),
    ])
}

#[test]
fn a_partners_invite_is_removed_whole_at_every_width() {
    let whole = partners_invite();
    let parts = &whole["brain1-".len()..];
    let mut left = Vec::new();
    for secret in [
        whole.clone(),
        cat(&["brain-invite1:", parts]),
        cat(&["brain-invite1:", &whole]),
    ] {
        for width in 20..=120 {
            for sep in ["\n", "\r\n\r\n", "\n> "] {
                let text = format!("{} (expires Friday)", chunked(&secret, width, sep));
                let got = found(&text);
                if got.clean != format!("{GONE} (expires Friday)")
                    || got.kinds != [SecretKind::Invite]
                {
                    left.push((width, sep, secret.len(), got.kinds));
                }
            }
        }
    }
    assert!(
        left.is_empty(),
        "{} left in part, such as {:?}",
        left.len(),
        &left[..left.len().min(4)]
    );
}

/// An invite wrapped after the dash before its ticket holds no second secret.
#[test]
fn an_invite_wrapped_before_its_ticket_is_one_kind() {
    for secret in [invite(), partners_invite()] {
        let at = secret.len() - ticket().len();
        let text = format!("join {}\n{} now", &secret[..at], &secret[at..]);
        let got = found(&text);
        assert_eq!(got.clean, format!("join {GONE} now"), "{text}");
        assert_eq!(got.kinds, [SecretKind::Invite], "{text}");
    }
    // A ticket beside an invite is still said.
    let got = found(&format!("{} and {}", invite(), ticket()));
    assert_eq!(got.kinds, [SecretKind::Invite, SecretKind::Ticket]);
}

/// A secret that is not whole says nothing of its length: under two lines of one width, what is
/// too short to be a token by itself, or has words after it, is its end.
#[test]
fn the_last_line_under_two_of_one_width_goes_with_a_marked_secret() {
    for marker in ["brain-invite1:", "brain-ticket1:"] {
        let first = cat(&[marker, &run("a1", 20)[marker.len()..]]);
        let second = run("b2", 20);
        for tail in ["7", "x7Q", "aB3_x9z"] {
            for (lead, sep) in [
                ("", "\n"),
                ("", "\r\n"),
                ("> ", "\n> "),
                ("", "\n\n"),
                ("", "\r\n\r\n"),
                ("> ", "\n>\n> "),
                ("", "  \n"),
            ] {
                for after in ["", " (expires Friday)"] {
                    let text = cat(&[lead, &first, sep, &second, sep, tail, after]);
                    let got = found(&text);
                    assert!(!got.may_send, "{text:?}");
                    assert_eq!(got.clean, cat(&[lead, GONE, after]), "{text:?}");
                }
            }
        }
        // A word under them is a sentence's, and lines of two widths show no wrap.
        let text = cat(&[&first, "\n", &second, "\nThanks"]);
        assert_eq!(found(&text).clean, format!("{GONE}\nThanks"));
        let text = cat(&[&first, "\n", &run("b2", 17), "\nv2.1"]);
        assert_eq!(found(&text).clean, format!("{GONE}\nv2.1"));
    }
}

#[test]
fn a_marked_invite_wrapped_narrower_than_a_token_keeps_its_marker() {
    let invite = invite();
    for width in 1..8 {
        for text in [
            cat(&[
                "brain-invite1:brain1-\n",
                &chunked(&invite["brain1-".len()..], width, "\n"),
            ]),
            cat(&["brain-invite1:\n", &chunked(&invite, width, "\n")]),
        ] {
            let got = found(&format!("{text} (soon)"));
            assert!(!got.may_send, "{width} {text:?}");
            assert_eq!(got.clean, format!("{GONE} (soon)"), "{width} {text:?}");
        }
    }
    // Cut short as well, with no ticket to count out, and whatever parts the lines.
    for sep in ["\n", "\r\n", "\n\n", "\r\n\r\n", "\n>\n> ", " \n", "\t\r\n"] {
        let cut = chunked(&invite[7..250], 7, sep);
        let got = found(&cat(&["brain-invite1:brain1-", sep, &cut, " (soon)"]));
        assert!(!got.may_send, "{sep:?}");
        assert_eq!(got.clean, format!("{GONE} (soon)"), "{sep:?}");
        // A marked one need not hold the prefix, so that only its marker finds it.
        let got = found(&cat(&["brain-invite1:", sep, &cut, " (soon)"]));
        assert_eq!(got.clean, format!("{GONE} (soon)"), "{sep:?}");
        // With no marker the same lines go.
        let got = found(&cat(&["brain1-", sep, &cut, " (soon)"]));
        assert_eq!(got.clean, format!("{GONE} (soon)"), "{sep:?}");
    }
}

/// The line above is looked for however long the line under it is.
#[test]
fn a_cut_short_invite_in_lines_near_the_widest_keeps_no_tail() {
    let cut = cat(&[
        "brain1-",
        &run("68", 300),
        "-",
        &run("0a", 16),
        "-",
        &run("1b", 16),
        "-",
        &run("2c", 16),
        "-",
        &run("a1", 400),
    ]);
    for width in [448, 500, 510, 511] {
        for sep in ["\n", "\r\n", "\n\n"] {
            let text = cat(&[&chunked(&cut[..2 * width], width, sep), sep, "x7Q (soon)"]);
            assert_eq!(
                found(&text).clean,
                format!("{GONE} (soon)"),
                "{width} {sep:?}"
            );
        }
    }
}

#[test]
fn a_cut_short_invite_wrapped_inside_its_parts_is_removed_whole() {
    let parts = |tail: &str| {
        cat(&[
            "686868686868-0a\n0a0a0a-1b1b1b1b-2c2c2c2c-",
            tail,
            " (soon)",
        ])
    };
    for marker in ["brain1-", "brain-invite1:brain1-", "brain-invite1:"] {
        for tail in ["secret9", "\nsecret9", "\nse9"] {
            let text = cat(&["join ", marker, &parts(tail)]);
            assert_eq!(
                found(&text).clean,
                format!("join {GONE} (soon)"),
                "{text:?}"
            );
        }
    }
    // One cut short invite, and on its second line another, whose parts go on to a third.
    let text = cat(&[
        "join brain1-",
        &parts("x").replace(" (soon)", ""),
        "\nbrain1-",
        &run("68", 16),
        "-\n",
        &run("0a", 8),
        "-",
        &run("1b", 8),
        "-",
        &run("2c", 8),
        "-secret9 (soon)",
    ]);
    let got = found(&text);
    assert_eq!(got.clean, format!("join {GONE} (soon)"), "{text:?}");
}

/// A first line too short to be a secret takes the long run under it, and no more after that.
#[test]
fn a_short_first_line_takes_only_until_it_holds_a_secret() {
    let prose = "version-2-of-the-notes is out";
    for marker in ["brain-ticket1:", "brain-invite1:"] {
        let text = cat(&[marker, "aB3_\n", &run("cD4_", 10), "\n", prose]);
        assert_eq!(found(&text).clean, format!("{GONE}\n{prose}"), "{text}");
    }
    // A rule of punctuation alone on its line is no line of a secret.
    for rule in ["--------", "________", "........"] {
        let text = cat(&["brain-invite1:", &run("a1", 7), "\n", rule, "\nv2.1-beta"]);
        assert_eq!(redact(&text), None, "{text}");
    }
    // A rule of punctuation is no rest of a secret, nor is a short word with more after it.
    for under in ["----------------v2.1 of it", "version-12 of it"] {
        let text = cat(&["brain-invite1:", &run("a1", 7), "\n", under]);
        assert_eq!(redact(&text), None, "{text}");
    }
    // A line wider than any wrap shows none.
    let text = cat(&["brain-invite1:", &run("a1", 300), "\nv2.1"]);
    assert_eq!(found(&text).clean, format!("{GONE}\nv2.1"));
}

/// A kit's line may end in a short group and holds none before that.
#[test]
fn a_short_word_in_the_middle_of_a_line_is_no_group() {
    let spaced = groups(14).join(" ");
    for after in ["\nKeep it safe", "\nThe end is near"] {
        let got = found(&cat(&["brain-kit1: ", &spaced, after]));
        assert_eq!(got.clean, format!("{GONE}{after}"), "{after:?}");
    }
    // Double spaces part groups too.
    let parted = cat(&["brain-kit1: ", &spaced, "\n", &groups(4).join("  "), " QR"]);
    assert_eq!(found(&parted).clean, GONE);
    // A line break after a dashed kit's first group is no space in it.
    let all = groups(14);
    let dashed = cat(&["brain-kit1: ", &all[0], "\n", &all[1..].join("-")]);
    for after in ["\nKeep safe", "\nKeep this"] {
        let got = found(&cat(&[&dashed, after]));
        assert_eq!(got.clean, format!("{GONE}{after}"), "{after:?}");
    }
}

/// Unicode folds `k` to the Kelvin sign.
#[test]
fn a_kit_marker_typed_with_a_kelvin_sign_is_a_kits() {
    let got = found(&cat(&["brain-\u{212a}it1:", &groups(14).concat()]));
    assert!(!got.may_send);
    assert_eq!(got.clean, GONE);
    assert_eq!(got.kinds, [SecretKind::RecoveryKit]);
}

#[test]
fn an_encrypted_token_with_a_short_text_is_taken_whole() {
    let header = cat(&["eyJ", &run("a", 30)]);
    for length in [0, 1, 9] {
        let jwe = cat(&[
            &header,
            ".",
            &run("k", 40),
            ".",
            &run("i", 16),
            ".",
            &run("c", length),
            ".",
            &run("t", 22),
        ]);
        for pasted in [jwe.clone(), jwe.repeat(2)] {
            let got = found(&format!("cookie {pasted} here"));
            assert_eq!(got.clean, format!("cookie {GONE} here"), "{length}");
        }
    }
}

/// A backslash that is itself escaped escapes no quote.
#[test]
fn a_quote_after_an_escaped_backslash_closes_an_address() {
    let start = "\"postgres://app:";
    for backslashes in ["\\\\", "\\\\\\\\"] {
        let rest = cat(&["@db.example.com", backslashes, "\";x=a@b"]);
        let text = cat(&[start, "hunter22x", &rest]);
        assert_eq!(found(&text).clean, cat(&[start, GONE, &rest]), "{text}");
    }
    for backslashes in ["\\", "\\\\\\"] {
        let password = cat(&["pa", backslashes, "\",ss"]);
        let text = cat(&[start, &password, "@db.example.com\""]);
        let got = found(&text);
        assert_eq!(
            got.clean,
            cat(&[start, GONE, "@db.example.com\""]),
            "{text}"
        );
    }
}

/// The slowest new shapes: many markers on one long line, and many short lines under a marker.
#[test]
fn a_large_paste_of_markers_and_short_lines_is_read_in_one_pass() {
    // The shapes are compiled once, outside what is timed.
    redact("");
    let started = std::time::Instant::now();
    for text in [
        "brain-invite1:a1a1 ".repeat(10_000),
        cat(&["brain-invite1:", &run("a1", 20), "\n"]).repeat(5_000),
        cat(&["brain-invite1:", &run("a1", 20), &"\na1".repeat(60_000)]),
    ] {
        redact(&text);
    }
    let took = started.elapsed();
    assert!(took.as_secs() < 30, "{took:?}");
}

/// Each case a reviewer read as left in part.
#[test]
fn a_secret_beside_what_a_reviewer_named_is_taken() {
    let ticket = ticket();
    for width in [7, 16] {
        let text = format!(
            "{} (expires Friday)",
            chunked(&cat(&["brain-ticket1:", &ticket]), width, "\n")
        );
        let got = found(&text);
        assert!(!got.may_send, "{width}");
        assert_eq!(got.clean, format!("{GONE} (expires Friday)"), "{width}");
    }
    let visa = "4111 1111 1111 1111";
    for (before, after) in [
        ("charge 19.99 ", ""),
        ("", " 12.26"),
        ("card1 ", ""),
        ("", " 5pm"),
    ] {
        let text = cat(&[before, visa, after]);
        assert_eq!(found(&text).clean, cat(&[before, GONE, after]), "{text}");
    }
    let got = found(&cat(&["brain-kit1:\n-", &kit(14)]));
    assert!(!got.may_send);
    assert_eq!(got.clean, GONE);
    let json = |password: &str| {
        cat(&[
            r#"{"dsn":"postgres://app:"#,
            password,
            r#"@db.example.com","contact":"ops@company.com"}"#,
        ])
    };
    assert_eq!(found(&json("hunter22x")).clean, json(GONE));
}

/// A key is read again from inside its last match, which can be inside a character.
#[test]
fn a_key_after_a_wide_space_is_read_again_without_fault() {
    for space in ["\u{a0}", "\u{3000}"] {
        let token = cat(&["Bear", "er", space, &run("a1", 128)[..255]]);
        assert_eq!(found(&token).clean, GONE);
    }
}

/// What a person types under a secret stays: two lines of one width are a wrap only where both
/// are the secret's, and words after a token make it a sentence's.
#[test]
fn prose_under_a_marked_secret_stays() {
    // Two tickets, one a line, and then what the person says about them.
    let ticket = cat(&["brain-ticket1:", &ticket()]);
    let two = format!("{ticket}\n{ticket}");
    let gone = format!("{GONE}\n{GONE}");
    // A line of prose that happens to be as wide as the secret under it.
    let short = cat(&["brain-invite1:", &run("a1", 13)]);
    let prose = "Here is the one Sam sent me on Tuesdays:";
    assert_eq!(prose.len(), short.len());
    let beside = format!("{prose}\n{short}");
    let kept = format!("{prose}\n{GONE}");
    // A secret wrapped over two lines of one width.
    let first = cat(&["brain-invite1:", &run("a1", 13)]);
    let wrapped = format!("{first}\n{}", run("b2", 20));
    for (secret, left) in [
        (&two, &gone),
        (&beside, &kept),
        (&wrapped, &GONE.to_string()),
    ] {
        for after in [
            "1. send it to him",
            "2 questions before I use it",
            "PR-1234 is merged",
            "v2.1 is out now",
            "- and the kit too",
            "---",
        ] {
            let text = format!("{secret}\n{after}");
            assert_eq!(found(&text).clean, format!("{left}\n{after}"), "{text}");
        }
    }
    // A short line alone, under a secret that no wrap of its own shows to go on.
    for (secret, left) in [(&two, &gone), (&beside, &kept)] {
        for after in ["2.", "v2"] {
            let text = format!("{secret}\n{after}");
            assert_eq!(found(&text).clean, format!("{left}\n{after}"), "{text}");
        }
    }
}

#[test]
fn a_last_group_before_a_long_blank_stretch_is_taken() {
    let gap = format!("\n{}\n", " ".repeat(70));
    let ticket = cat(&["brain-ticket1:", &ticket()]);
    for secret in [
        cat(&["brain-kit1:\n", &kit(12), "\n", &group(12)]),
        cat(&["brain-kit1: ", &kit(12), "-AB"]),
        cat(&["brain-invite1:", &run("a1", 13), "\n", &run("b2", 20)]),
        cat(&[
            &ticket[..ticket.len() - 6],
            "\n",
            &ticket[ticket.len() - 6..],
        ]),
    ] {
        let text = cat(&[&secret, &gap, "next"]);
        assert_eq!(found(&text).clean, cat(&[GONE, &gap, "next"]), "{secret}");
    }
}

#[test]
fn a_spaced_kit_closed_by_punctuation_is_taken_whole() {
    let start = cat(&[
        "brain-kit1: ",
        &groups(8).join(" "),
        "\n",
        &groups(6).join(" "),
    ]);
    for end in ["\"", "`", "'", ")", "]", "."] {
        let got = found(&cat(&[&start, end]));
        assert_eq!(got.clean, format!("{GONE}{end}"), "{end:?}");
    }
}

#[test]
fn an_address_beside_an_email_in_json_or_markup_keeps_no_false_password() {
    for text in [
        r#"{"api":"http://localhost:3000?v=1","owner":"me@example.com"}"#,
        r#"<a href="http://localhost:3000">me@example.com</a>"#,
        r#"{"api":"http://[::1]:3000","owner":"me@example.com"}"#,
        r#"{"registry":"http://[::1]:4873","@acme/ui":"1.2.0"}"#,
    ] {
        assert_eq!(redact(text), None, "{text}");
    }
}

#[test]
fn a_password_after_a_user_name_with_brackets_is_taken() {
    let text = cat(&["https://app[bot]:", "FAKEPASSWORD123", "@example.com/x.git"]);
    assert_eq!(
        found(&text).clean,
        cat(&["https://app[bot]:", GONE, "@example.com/x.git"])
    );
}

#[test]
fn a_password_after_a_user_name_that_opens_with_a_bracket_is_taken() {
    let text = cat(&["https://[bot]:", "FAKEPASSWORD123", "@example.com/x.git"]);
    assert_eq!(
        found(&text).clean,
        cat(&["https://[bot]:", GONE, "@example.com/x.git"])
    );
}

#[test]
fn a_user_name_with_brackets_does_not_hide_a_password_from_storage() {
    let text = cat(&["https://app[bot]:", "FAKEPASSWORD123", "@example.com/x.git"]);
    assert!(holds_secret(&text));
}

/// A limit: a user name is as wide as storage's, so it runs on from a host into what follows.
#[test]
fn an_address_followed_by_a_colon_and_an_email_is_stopped() {
    for text in [
        r#"{"site":"https://example.com","owner":"me@example.com"}"#,
        r#"{"cors":["https://example.com"],"owner":"me@example.com"}"#,
        "[https://example.com](mailto:me@example.org)",
    ] {
        let got = found(text);
        assert_eq!(got.kinds, [SecretKind::AddressPassword], "{text}");
        assert!(got.may_send, "{text}");
    }
}

#[test]
fn a_password_in_a_quoted_address_is_taken() {
    for quote in ["\"", "'", "`"] {
        let start = cat(&[quote, "https://app:"]);
        let end = cat(&["@example.com/x.git", quote]);
        let got = found(&cat(&[&start, "FAKEPASSWORD123", &end]));
        assert_eq!(got.clean, cat(&[&start, GONE, &end]));
    }
}

#[test]
fn a_quote_or_a_bracket_pair_in_a_user_name_hides_no_password() {
    for (before, user) in [
        ("", "o'brien"),
        ("psql ", "\"$DB_USER\""),
        ("f\"", "{cfg['user']}"),
        ("", "{cfg[db.user]}"),
        ("\"", "o'brien"),
        ("", "app[bot]"),
        ("", "[bot]"),
        ("psql \"", "\"$DB_USER\""),
        ("f\"", r#"{cfg["user"]}"#),
        ("\"", r#"\"app\""#),
        ("\"", "\"+user+\""),
        ("\"", "\"+process.env.DB_USER+\""),
        ("\"", "\",user,\""),
        ("\"", r#"${lookup(var.m,"user")}"#),
        ("", "a[b"),
        ("", "a]b"),
    ] {
        let start = cat(&[before, "postgres://", user, ":"]);
        let end = "@db.example.com/main";
        let text = cat(&[&start, "FAKEPASSWORD123", end]);
        assert_eq!(found(&text).clean, cat(&[&start, GONE, end]), "{text}");
        assert!(holds_secret(&text), "{text}");
    }
}

/// Storage judges an address as it did before the guard: none of these may be let in again,
/// whatever the send check makes of them.
#[test]
fn storage_holds_every_address_with_a_password_it_held_before() {
    for start in [
        "postgres://o'brien:",
        "postgres://\"$DB_USER\":",
        "postgres://{cfg['user']}:",
        "postgres://{cfg[db.user]}:",
        "postgres://a]b:",
        "postgres://a[b:",
        "postgres://a`b:",
        "https://app[bot]:",
        "https://[bot]:",
        "[https://example.com](mailto:",
        r#"{"site":"https://example.com","owner":"#,
    ] {
        let text = cat(&[start, "FAKEPASSWORD123", "@example.com"]);
        assert!(holds_secret(&text), "{text}");
    }
}

/// A limit: a `[` that opens a user name and never closes is an IPv6 host's.
#[test]
fn a_user_name_opening_a_bracket_it_never_closes_is_sent() {
    let text = cat(&["postgres://[ab:", "FAKEPASSWORD123", "@example.com"]);
    assert_eq!(redact(&text), None);
    assert!(holds_secret(&text));
}

#[test]
fn a_card_on_a_removed_line_of_a_diff_is_taken() {
    for card in [
        "4111 1111 1111 1111",
        "4111-1111-1111-1111",
        "4111111111111111",
    ] {
        for before in ["-", "@@ -1 +0,0 @@\n-"] {
            let text = cat(&[before, card]);
            assert_eq!(found(&text).clean, cat(&[before, GONE]), "{text}");
        }
    }
}

#[test]
fn a_dotted_name_ending_in_sg_is_no_sendgrid_key() {
    for text in [
        cat(&["ERROR_MSG.", &"validation_failed_".repeat(5)]),
        cat(&["LOG_MSG.com.example.service.auth.", &"Refresh".repeat(10)]),
    ] {
        assert_eq!(redact(&text), None, "{text}");
    }
}

/// The limits `docs/limits.md` names: a spaced kit in small letters closed by punctuation keeps
/// its last line, a kit part dashed and part spaced can keep its spaced part, and a key's header
/// named in prose takes what follows it.
#[test]
fn a_spaced_kit_in_small_letters_keeps_a_closed_last_line() {
    let lower = |count: usize| groups(count).join(" ").to_ascii_lowercase();
    for end in ["\"", ")", ",", "."] {
        let got = found(&cat(&["brain-kit1: ", &lower(8), "\n", &lower(6), end]));
        assert!(
            got.clean.ends_with(&cat(&["\n", &lower(6), end])),
            "{}",
            got.clean
        );
    }
}

#[test]
fn a_kit_part_dashed_and_part_spaced_is_left_in_part() {
    let spaced = groups(10).join(" ");
    let got = found(&cat(&["brain-kit1: ", &kit(4), "\n", &spaced]));
    assert!(got.clean.contains(&spaced), "{}", got.clean);
}

#[test]
fn a_key_header_named_before_key_like_text_takes_the_rest() {
    let header = format!("-----{} RSA {} KEY-----", "BEGIN", "PRIVATE");
    let text = cat(&[
        "the ",
        &header,
        " line, then ",
        &run("QUJD", 10),
        " and more",
    ]);
    assert_eq!(found(&text).clean, cat(&["the ", GONE]));
}

/// Limits `docs/limits.md` names: a password shaped as a port and a query is sent, and a spaced
/// kit closed by punctuation keeps a short last group, or its last line where a blank follows.
#[test]
fn a_password_shaped_as_a_port_and_a_named_query_passes() {
    assert_eq!(
        redact("postgres://app:2024?x=Vinter@db.example.com/main"),
        None
    );
}

#[test]
fn a_short_last_group_closed_by_punctuation_stays() {
    let text = cat(&[
        "brain-kit1: ",
        &groups(8).join(" "),
        "\n",
        &groups(6).join(" "),
        " AB\"",
    ]);
    assert_eq!(found(&text).clean, format!("{GONE} AB\""));
}

#[test]
fn a_blank_after_the_closing_mark_keeps_the_last_line() {
    let last = cat(&[&groups(6).join(" "), ". "]);
    let text = cat(&["brain-kit1: ", &groups(8).join(" "), "\n", &last]);
    assert!(found(&text).clean.ends_with(&last));
}

/// The guard stops more than brain keeps out of storage. What only the guard knows is still stored,
/// and an upgrade deletes no turn for it.
#[test]
fn what_only_the_guard_finds_does_not_change_what_is_stored() {
    for text in [
        "charge 4111 1111 1111 1111 today".to_string(),
        format!("use GOCSPX-{} now", "a1".repeat(14)),
    ] {
        assert!(redact(&text).is_some(), "{text}");
        assert!(!holds_secret(&text), "{text}");
        assert!(!holds_secret_as_written(&text), "{text}");
    }
}

#[test]
fn an_email_as_a_user_name_does_not_hide_the_password() {
    let text = cat(&[
        "smtp://jo@example.com:",
        "Fake-Pass-123",
        "@smtp.example.com",
    ]);
    let got = found(&text);
    assert_eq!(got.kinds, [SecretKind::AddressPassword]);
    assert_eq!(
        got.clean,
        format!("smtp://jo@example.com:{GONE}@smtp.example.com")
    );
}

#[test]
fn a_password_holding_a_slash_is_sent() {
    let text = cat(&["postgres://app:", "Fake/Pass9x", "@db.example.com/main"]);
    assert_eq!(redact(&text), None);
}

#[test]
fn a_key_after_a_written_escape_is_taken() {
    let key = cat(&["sk-", "proj-", &run("A1b2", 8)]);
    let oat = cat(&["sk-", "ant-oat01-", &run("A1b2", 8)]);
    for (before, secret) in [(r"ok\n", &key), ("k%3D", &key), (r"ok\t", &oat)] {
        let got = found(&format!("{before}{secret} end"));
        assert_eq!(got.clean, format!("{before}{GONE} end"));
    }
}

#[test]
fn an_authorization_header_is_taken_in_any_case_and_in_json() {
    let basic = cat(&["Basic ", &run("QWJj", 4)]);
    let bearer = cat(&["bearer ", &run("x9", 12)]);
    for text in [
        format!("authorization: {bearer}"),
        format!(r#""Authorization": "{bearer}""#),
        format!(r#""Authorization": "{basic}""#),
    ] {
        assert_eq!(found(&text).kinds, [SecretKind::Token], "{text}");
    }
}

#[test]
fn a_card_after_a_written_escape_is_taken() {
    for escape in [r"\n", r"\r", r"\t"] {
        // A public test number.
        let text = format!("\"note\":\"pay{escape}{}\"", cat(&["41111111", "11111111"]));
        assert_eq!(found(&text).kinds, [SecretKind::Card], "{escape}");
    }
}
