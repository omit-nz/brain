//! The commitment, the two codes, the names and the recovery kit's text.

use brain_seal::codes::{
    JoinCode, JoinCodes, Number, RecoveryCode, check_name, commit, computer_name,
};
use brain_seal::join::{Asked, Reveal};
use brain_seal::{Device, DeviceSeed, Error, JoinSeed, WrapPublic};

use sha2::{Digest, Sha256};

use crate::control::device;
use crate::support::{array, vector};

const ORG: [u8; 16] = [0x22; 16];
const LOG: [u8; 16] = [0x33; 16];

fn joiner() -> Device {
    device(0x51, "laptop", 0x52, 0x54, 0x55)
}

fn reply(first: u8) -> WrapPublic {
    WrapPublic(Box::new([first; 1216]))
}

fn number(byte: u8) -> Number {
    Number::from_bytes(&[byte; 32]).unwrap()
}

fn approver() -> Number {
    Number::for_request(&JoinSeed::from_bytes(&[0xa1; 32]), ORG, LOG, 4)
}

/// The codes as the joiner comes by them: its own reveal checked against its own request.
pub fn codes_of(
    org: [u8; 16],
    device: &Device,
    reply: &WrapPublic,
    new: &Number,
    approver: &Number,
) -> JoinCodes {
    let reveal = Reveal {
        device: device.clone(),
        old_name: None,
        number: new.clone(),
    };
    let asked = Asked {
        org,
        log: LOG,
        request: 4,
        commitment: commit(device, reply, None, new),
        reply: reply.clone(),
    };
    reveal.check(&asked, &device.access, approver).unwrap()
}

fn text(name: &str) -> String {
    String::from_utf8(vector(name)).unwrap()
}

fn grouped(code: &str) -> String {
    format!("{}-{}", &code[..4], &code[4..])
}

#[test]
fn the_approvers_number_comes_from_its_seed() {
    assert_eq!(*approver().to_bytes(), array::<32>("join.approver_number"));
    let seed = JoinSeed::from_bytes(&[0xa1; 32]);
    assert_ne!(Number::for_request(&seed, ORG, LOG, 5), approver());
    assert_ne!(Number::for_request(&seed, ORG, ORG, 4), approver());
    assert_ne!(Number::for_request(&seed, [0x23; 16], LOG, 4), approver());
    assert_ne!(Number::random(), Number::random());
}

#[test]
fn an_approvers_reply_key_comes_from_its_seed_and_is_no_computers() {
    let seed = JoinSeed::from_bytes(&[0xa1; 32]);
    let (_, public) = seed.reply_key(ORG);
    assert_eq!(
        Sha256::digest(&public.0[..]).to_vec(),
        vector("join.approver_reply.sha256")
    );
    let device = DeviceSeed::from_bytes(&[0xa1; 32]).wrap_key(ORG).1;
    assert_ne!(public, device);
    assert_eq!(*seed.to_bytes(), [0xa1; 32]);
    assert_eq!(format!("{seed:?}"), "JoinSeed(..)");
    assert_ne!(
        *JoinSeed::random().to_bytes(),
        *JoinSeed::random().to_bytes()
    );
}

#[test]
fn a_commitment_has_the_bytes_design_writes() {
    let named = commit(&joiner(), &reply(0x93), Some("Ada"), &number(0x91));
    assert_eq!(named, array("join.commitment"));
    let unnamed = commit(&joiner(), &reply(0x93), None, &number(0x91));
    assert_eq!(unnamed, array("join.commitment_unnamed"));
}

#[test]
fn a_commitment_covers_every_part() {
    let base = commit(&joiner(), &reply(0x93), Some("Ada"), &number(0x91));
    let mut renamed = joiner();
    renamed.computer = "desk".into();
    let mut other_key = joiner();
    other_key.access[0] ^= 1;
    for other in [
        commit(&renamed, &reply(0x93), Some("Ada"), &number(0x91)),
        commit(&other_key, &reply(0x93), Some("Ada"), &number(0x91)),
        commit(&joiner(), &reply(0x95), Some("Ada"), &number(0x91)),
        commit(&joiner(), &reply(0x93), Some("Ad"), &number(0x91)),
        commit(&joiner(), &reply(0x93), None, &number(0x91)),
        commit(&joiner(), &reply(0x93), Some("Ada"), &number(0x92)),
    ] {
        assert_ne!(other, base);
    }
}

#[test]
fn the_two_codes_are_the_ones_design_writes() {
    let codes = codes_of(ORG, &joiner(), &reply(0x93), &number(0x91), &approver());
    assert_eq!(codes.approve.text(), grouped(&text("join.approve_code")));
    assert_eq!(codes.finish.text(), grouped(&text("join.finish_code")));
}

#[test]
fn the_codes_change_with_every_part() {
    let of = |org, device: &Device, key: u8, new: u8, seed: u8| {
        let approver = Number::from_bytes(&[seed; 32]).unwrap();
        let codes = codes_of(org, device, &reply(key), &number(new), &approver);
        (
            codes.approve.text().to_owned(),
            codes.finish.text().to_owned(),
        )
    };
    let base = of(ORG, &joiner(), 0x93, 0x91, 1);
    assert_ne!(base.0, base.1);
    let mut moved = joiner();
    moved.identity.ed25519[0] ^= 1;
    for other in [
        of([0x23; 16], &joiner(), 0x93, 0x91, 1),
        of(ORG, &moved, 0x93, 0x91, 1),
        of(ORG, &joiner(), 0x95, 0x91, 1),
        of(ORG, &joiner(), 0x93, 0x92, 1),
        of(ORG, &joiner(), 0x93, 0x91, 2),
    ] {
        assert_ne!(other.0, base.0);
        assert_ne!(other.1, base.1);
    }
}

#[test]
fn a_digit_typed_for_a_letter_reads_as_the_letter() {
    let kit = text("kit");
    let typed = kit.replace('O', "0").replace('I', "1").replace('B', "8");
    assert_ne!(typed, kit);
    assert!(same(&RecoveryCode::parse(&typed).unwrap(), &self::kit()));
}

#[test]
fn a_typed_code_takes_a_digit_for_its_letter() {
    let approver = approver();
    let (shown, code) = (0..=255u8)
        .map(|n| codes_of(ORG, &joiner(), &reply(0x93), &number(n), &approver).approve)
        .map(|code| (code.text().to_owned(), code))
        .find(|(shown, _)| shown.contains(['O', 'I', 'B']))
        .unwrap();
    let typed = shown.replace('O', "0").replace('I', "1").replace('B', "8");
    assert_ne!(typed, shown);
    assert!(code.matches(&typed));
}

#[test]
fn a_typed_code_matches_however_it_is_spaced_or_cased() {
    let code: JoinCode = codes_of(ORG, &joiner(), &reply(0x93), &number(0x91), &approver()).approve;
    let shown = code.text().to_owned();
    let plain = shown.replace('-', "");
    assert_eq!(plain.len(), 8);
    for typed in [
        shown.clone(),
        plain.clone(),
        plain.to_lowercase(),
        format!("  {} {}\n", &plain[..4], &plain[4..]),
        format!("{}\u{2013}{}", &plain[..4], &plain[4..]),
        format!("{}\u{2212}{}", &plain[..4], &plain[4..]),
    ] {
        assert!(code.matches(&typed));
    }
    let mut wrong = plain.into_bytes();
    wrong[0] = if wrong[0] == b'A' { b'B' } else { b'A' };
    for typed in [
        String::from_utf8(wrong).unwrap(),
        String::new(),
        shown[..7].into(),
    ] {
        assert!(!code.matches(&typed));
    }
}

fn kit() -> RecoveryCode {
    RecoveryCode {
        seed: DeviceSeed::from_bytes(&array("device_seed")),
        org: ORG,
        genesis: [0x61; 32],
        relay: "https://relay.example".into(),
        ticket: "dGlja2V0.c2lnbmF0dXJl".into(),
    }
}

fn same(a: &RecoveryCode, b: &RecoveryCode) -> bool {
    a.seed.to_bytes() == b.seed.to_bytes()
        && (a.org, a.genesis, &a.relay, &a.ticket) == (b.org, b.genesis, &b.relay, &b.ticket)
}

#[test]
fn a_kit_is_the_text_design_writes_and_reads_back() {
    assert_eq!(*kit().to_text(), text("kit"));
    assert!(same(&RecoveryCode::parse(&text("kit")).unwrap(), &kit()));
}

#[test]
fn a_kit_reads_back_however_it_is_typed() {
    let typed = text("kit").to_lowercase().replace('-', " \r\n");
    assert!(same(&RecoveryCode::parse(&typed).unwrap(), &kit()));
}

#[test]
fn a_kit_reads_back_with_any_dash_an_editor_writes() {
    for dash in "\u{2010}\u{2011}\u{2012}\u{2013}\u{2014}\u{2015}\u{2212}".chars() {
        let typed = text("kit").replace('-', &dash.to_string());
        let read = RecoveryCode::parse(&typed);
        assert!(read.is_ok_and(|read| same(&read, &kit())), "{dash:?}");
    }
}

#[test]
fn a_kit_with_a_mistake_is_refused() {
    let good = text("kit");
    let plain = good.replace('-', "");
    // Every single character mistake, each place.
    for at in 0..plain.len() {
        let mut wrong = plain.clone().into_bytes();
        wrong[at] = if wrong[at] == b'A' { b'B' } else { b'A' };
        let wrong = String::from_utf8(wrong).unwrap();
        assert!(RecoveryCode::parse(&wrong).is_err(), "at {at}");
    }
    // Two neighbours swapped, each place.
    for at in 1..plain.len() {
        let mut wrong = plain.clone().into_bytes();
        wrong.swap(at - 1, at);
        let wrong = String::from_utf8(wrong).unwrap();
        assert_eq!(
            RecoveryCode::parse(&wrong).is_ok(),
            wrong == plain,
            "at {at}"
        );
    }
    for wrong in [
        String::new(),
        plain[..plain.len() - 1].to_owned(),
        plain[..plain.len() - 8].to_owned(),
        format!("{plain}A"),
        format!("{plain}AAAAAAAA"),
        format!("1{}", &plain[1..]),
        format!("{plain}="),
    ] {
        assert!(RecoveryCode::parse(&wrong).is_err(), "{wrong}");
    }
}

#[test]
fn a_kit_with_bits_or_bytes_left_over_is_refused() {
    // A kit whose last character has bits past the last byte, which must be zero.
    let plain = (1..=5)
        .map(|n| {
            let mut kit = kit();
            kit.relay = "x".repeat(n);
            kit.to_text().replace('-', "")
        })
        .find(|plain| plain.len() % 8 != 0)
        .unwrap();
    assert!(RecoveryCode::parse(&plain).is_ok());
    let alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let (head, last) = plain.split_at(plain.len() - 1);
    let at = alphabet.find(last).unwrap();
    let flipped = format!("{head}{}", &alphabet[at ^ 1..][..1]);
    assert_eq!(RecoveryCode::parse(&flipped).err(), Some(Error::Malformed));
    let bytes = data_encoding::BASE32_NOPAD
        .decode(text("kit").replace('-', "").as_bytes())
        .unwrap();
    let longer = [&bytes[..bytes.len() - 4], &[0]].concat();
    assert_eq!(
        RecoveryCode::parse(&texted(&longer)).err(),
        Some(Error::Malformed)
    );
}

/// The kit's text for `body`, with the check `DESIGN.md` writes.
fn texted(body: &[u8]) -> String {
    let framed = [&[12][..], b"brain kit v1", body].concat();
    let check = Sha256::digest(framed);
    data_encoding::BASE32_NOPAD.encode(&[body, &check[..4]].concat())
}

#[test]
fn a_kit_of_another_version_or_with_no_relay_is_refused() {
    let plain = text("kit").replace('-', "");
    let bytes = data_encoding::BASE32_NOPAD
        .decode(plain.as_bytes())
        .unwrap();
    let mut body = bytes[..bytes.len() - 4].to_vec();
    assert!(RecoveryCode::parse(&texted(&body)).is_ok());
    body[0] = 2;
    assert_eq!(
        RecoveryCode::parse(&texted(&body)).err(),
        Some(Error::Suite)
    );
    let mut empty = kit();
    empty.relay = String::new();
    assert_eq!(
        RecoveryCode::parse(&empty.to_text()).err(),
        Some(Error::Malformed)
    );
}

#[test]
fn a_computer_name_is_plain_and_unique() {
    assert_eq!(computer_name("Ada's MacBook Pro", &[]), "ada-s-macbook-pro");
    assert_eq!(computer_name("  --  ", &[]), "computer");
    assert_eq!(computer_name("ｄｅｓｋ", &[]), "computer");
    let long = computer_name(&"a".repeat(80), &[]);
    assert_eq!(long, "a".repeat(30));
    let taken = vec!["desk".to_owned(), "desk-2".to_owned()];
    assert_eq!(computer_name("Desk", &taken), "desk-3");
    let full = computer_name(&"a".repeat(80), std::slice::from_ref(&long));
    assert_eq!(full, format!("{}-2", "a".repeat(28)));
    let dashed = format!("{} bc", "a".repeat(27));
    let taken = vec![computer_name(&dashed, &[])];
    let second = computer_name(&dashed, &taken);
    assert_eq!(second, format!("{}-2", "a".repeat(27)));
    assert_eq!(computer_name(&second, &[]), second);
}

#[test]
fn a_persons_name_is_one_clean_line() {
    for good in [
        "Ada",
        "Ada Lovelace",
        "Zoë",
        "می\u{200c}شود",
        "क\u{94d}\u{200d}ष",
        "\u{d1c}\u{d4b}\u{d23}\u{d4d}\u{200d}",
        "\u{d1c}\u{d4b}\u{d23}\u{d4d}\u{200d} Lane",
        "R2-D2",
        &"a".repeat(60),
    ] {
        assert_eq!(check_name(good), Ok(()), "{good}");
    }
    for bad in [
        "",
        " ",
        " Ada",
        "Ada ",
        "A\nB",
        "A\rB",
        "A\u{2028}B",
        "A\u{202e}B",
        "A\u{2066}B",
        "A\u{200b}B",
        "A\u{feff}",
        "A\u{7}B",
        "-",
        "...",
        "\u{200d}",
        "\u{200c}\u{200c}",
        "\u{3164}",
        "\u{115f}",
        "\u{ffa0}",
        "\u{2800}",
        "A\u{200d}da",
        "A \u{200d} B",
        "Zo\u{eb}\u{200d} Lane",
        "\u{634}\u{200d}a",
        "a\u{200d}\u{634}",
        "\u{634}\u{200d}7",
        "\u{634}\u{200d}.\u{634}",
        "\u{634}\u{200c}\u{200c}\u{634}",
        "\u{d23}\u{200d}",
        "\u{d23}\u{d4d}\u{200d}\u{200d}",
        "\u{d23}\u{d4d}\u{200d}a",
        "Ada\u{17b4}",
        "Ada\u{2065}",
        "Ada\u{fff0}",
        "Ada\u{e0080}",
        "Ada\u{e0fff}",
        "Ada\u{16fe4}",
        "Ada\u{1d159}",
        "می\u{200c}",
        "\u{200c}می",
        "A\u{34f}da",
        "Ada\u{fe0f}",
        "A\u{180b}da",
        "\u{600}Ada",
        "A\u{e0061}",
        &"a".repeat(61),
    ] {
        assert_eq!(check_name(bad), Err(Error::Malformed), "{bad:?}");
    }
}
