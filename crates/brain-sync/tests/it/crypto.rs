use brain_log::WorkspaceId;
use brain_sync::codes::{JoinCode, RecoveryCode, check_name, commit, computer_name, join_codes};
use brain_sync::crypto::{Aad, Computer, EpochKey, open, open_from, seal, seal_to, unwrap, wrap};

fn aad(seq: u64) -> Aad {
    Aad {
        workspace: [1; 16],
        epoch: 2,
        author: [3; 32],
        seq,
    }
}

#[test]
fn a_wrapped_key_opens_only_for_its_owner() {
    let (a, b) = (Computer::generate(), Computer::generate());
    let key = EpochKey([7; 32]);
    let w = wrap(&key, &a.wrapping_public(), b"ws");
    assert_eq!(unwrap(&w, &a.wrapping, b"ws"), Some(key));
    assert_eq!(unwrap(&w, &b.wrapping, b"ws"), None);
    assert_eq!(unwrap(&w, &a.wrapping, b"other"), None);
}

#[test]
fn a_sealed_payload_moved_to_another_sequence_does_not_open() {
    let key = EpochKey([9; 32]);
    let (nonce, ct) = seal(&key, &aad(5), b"a note");
    assert_eq!(open(&key, &aad(5), &nonce, &ct), Some(b"a note".to_vec()));
    assert_eq!(open(&key, &aad(6), &nonce, &ct), None);
    assert_eq!(open(&EpochKey([8; 32]), &aad(5), &nonce, &ct), None);
}

#[test]
fn two_seals_use_two_nonces() {
    let key = EpochKey([9; 32]);
    let (n1, c1) = seal(&key, &aad(1), b"same");
    let (n2, c2) = seal(&key, &aad(1), b"same");
    assert_ne!(n1, n2);
    assert_ne!(c1, c2);
}

#[test]
fn a_box_opens_only_for_the_one_it_is_sealed_to() {
    let (a, b) = (Computer::generate(), Computer::generate());
    let sealed = seal_to(&a.wrapping_public(), b"ctx", b"the reveal");
    assert_eq!(
        open_from(&sealed, &a.wrapping, b"ctx"),
        Some(b"the reveal".to_vec())
    );
    assert_eq!(open_from(&sealed, &b.wrapping, b"ctx"), None);
}

#[test]
fn a_code_survives_being_retyped_with_spaces_and_lower_case() {
    let code = RecoveryCode {
        workspace: WorkspaceId([4; 16]),
        seed: [5; 32],
    };
    let shown = code.to_string();
    assert!(
        shown.contains('-')
            && shown
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '-')
    );
    let retyped = shown.to_lowercase().replace('-', "  ");
    let back: RecoveryCode = retyped.parse().unwrap();
    assert_eq!(back, code);
}

#[test]
fn a_mistyped_code_is_refused() {
    let code = RecoveryCode {
        workspace: WorkspaceId([4; 16]),
        seed: [5; 32],
    };
    let shown: Vec<char> = code.to_string().chars().collect();
    for at in [0, 20, shown.len() - 3] {
        let mut broken = shown.clone();
        broken[at] = if broken[at] == 'A' { 'B' } else { 'A' };
        let broken: String = broken.into_iter().collect();
        assert!(broken.parse::<RecoveryCode>().is_err(), "position {at}");
    }
    assert!("".parse::<RecoveryCode>().is_err());
}

#[test]
fn the_recovery_seed_gives_the_same_keys_each_time_and_not_the_workspaces() {
    let code = RecoveryCode {
        workspace: WorkspaceId([4; 16]),
        seed: [5; 32],
    };
    let (k1, k2) = (code.keys(), code.keys());
    assert_eq!(k1.signing.to_bytes(), k2.signing.to_bytes());
    let other = RecoveryCode {
        workspace: WorkspaceId([4; 16]),
        seed: [6; 32],
    };
    assert_ne!(other.keys().signing.to_bytes(), k1.signing.to_bytes());
}

#[test]
fn a_reveal_that_does_not_match_its_commitment_is_refused() {
    let c = Computer::generate();
    let (sp, wp) = (c.signing_public(), c.wrapping_public());
    let h = commit(&sp, &wp, "sam-mac", &[1; 16]);
    assert!(brain_sync::codes::reveal_matches(
        &h, &sp, &wp, "sam-mac", &[1; 16]
    ));
    assert!(!brain_sync::codes::reveal_matches(
        &h, &sp, &wp, "sam-mac", &[2; 16]
    ));
    assert!(!brain_sync::codes::reveal_matches(
        &h, &sp, &wp, "other", &[1; 16]
    ));
    let d = Computer::generate();
    assert!(!brain_sync::codes::reveal_matches(
        &h,
        &d.signing_public(),
        &wp,
        "sam-mac",
        &[1; 16]
    ));
}

#[test]
fn both_codes_change_with_the_workspace_the_keys_the_reply_key_and_either_number() {
    let c = Computer::generate();
    let (sp, wp) = (c.signing_public(), c.wrapping_public());
    let reply = [8u8; 32];
    let ws = WorkspaceId([4; 16]);
    let base = join_codes(&ws, &sp, &wp, &reply, &[1; 16], &[2; 16]);
    let pair = |x: (JoinCode, JoinCode)| (x.0.to_string(), x.1.to_string());
    let base_s = pair(base.clone());
    assert_ne!(base_s.0, base_s.1, "the two codes differ");
    for changed in [
        join_codes(&WorkspaceId([5; 16]), &sp, &wp, &reply, &[1; 16], &[2; 16]),
        join_codes(
            &ws,
            &Computer::generate().signing_public(),
            &wp,
            &reply,
            &[1; 16],
            &[2; 16],
        ),
        join_codes(
            &ws,
            &sp,
            &Computer::generate().wrapping_public(),
            &reply,
            &[1; 16],
            &[2; 16],
        ),
        join_codes(&ws, &sp, &wp, &[9; 32], &[1; 16], &[2; 16]),
        join_codes(&ws, &sp, &wp, &reply, &[3; 16], &[2; 16]),
        join_codes(&ws, &sp, &wp, &reply, &[1; 16], &[3; 16]),
    ] {
        let s = pair(changed);
        assert_ne!(s.0, base_s.0);
        assert_ne!(s.1, base_s.1);
    }
    assert!(base.0.matches(&base_s.0.to_lowercase().replace('-', " ")));
    assert!(!base.0.matches("AAAA-AAAA"));
    assert_eq!(base_s.0.len(), 9);
}

#[test]
fn a_name_is_cleaned_and_made_unique() {
    assert_eq!(
        computer_name("Sam's MacBook Pro!", &[]),
        "sam-s-macbook-pro"
    );
    assert_eq!(
        computer_name("Sam's MacBook Pro!", &["sam-s-macbook-pro".into()]),
        "sam-s-macbook-pro-2"
    );
    assert_eq!(computer_name("", &[]), "computer");
    assert!(computer_name(&"x".repeat(99), &[]).len() <= 30);
}

#[test]
fn a_person_name_must_be_one_clean_line() {
    assert!(check_name("Sam Lee").is_ok());
    assert!(check_name("").is_err());
    assert!(check_name("  ").is_err());
    assert!(check_name("a\nb").is_err());
    assert!(check_name(&"x".repeat(61)).is_err());
}

#[test]
fn key_files_are_owner_only_and_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let c = Computer::generate();
    c.save(dir.path()).unwrap();
    let back = Computer::load(dir.path()).unwrap().unwrap();
    assert_eq!(back.signing_public(), c.signing_public());
    assert_eq!(back.wrapping_public(), c.wrapping_public());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.path().join("sync").join("computer.key"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0);
    }
    assert!(
        Computer::load(tempfile::tempdir().unwrap().path())
            .unwrap()
            .is_none()
    );
}
