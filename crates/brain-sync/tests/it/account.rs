use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use brain_log::{Key, Ticket, WorkspaceId, ticket};
use brain_sync::account::{Account, AccountError, SignIn, renewal_due};
use ed25519_dalek::SigningKey;
use serde_json::json;

use crate::support::{Stand, TOKEN};

const KEY: Key = Key([7; 32]);

fn sign_in(stand: &Stand) -> SignIn {
    Account::start(&stand.url, "mac-studio", &KEY).unwrap()
}

fn signed_in(stand: &Stand) -> Account {
    sign_in(stand).poll().unwrap().unwrap()
}

#[test]
fn the_device_flow_waits_for_the_person_then_signs_in() {
    let stand = Stand::start();
    stand.service.lock().unwrap().pending_polls = 2;
    let mut s = sign_in(&stand);
    assert_eq!(s.user_code, "WDJB-MJHT");
    assert_eq!(s.verify_url, "https://account.example/device");
    assert!(s.poll().unwrap().is_none());
    assert!(s.poll().unwrap().is_none());
    let account = s.poll().unwrap().unwrap();
    stand.service.lock().unwrap().spaces = vec![B64.encode([1u8; 16])];
    let (spaces, email) = account.spaces().unwrap();
    assert_eq!(
        (spaces, email.as_str()),
        (vec![WorkspaceId([1; 16])], "a@example.com")
    );
    // the computer's name and key went with the first call, the token with the later ones
    let calls = stand.calls();
    assert_eq!(
        calls[0].body,
        json!({"name": "mac-studio", "key": B64.encode(KEY.0)})
    );
    assert_eq!(calls.last().unwrap().auth, format!("Bearer {TOKEN}"));
}

#[test]
fn a_slow_down_answer_is_obeyed() {
    let stand = Stand::start();
    stand.service.lock().unwrap().slow_down_once = true;
    let mut s = sign_in(&stand);
    assert_eq!(s.interval, 5);
    assert!(s.poll().unwrap().is_none());
    assert_eq!(s.interval, 10);
    assert!(s.poll().unwrap().is_some());
    assert_eq!(s.interval, 10);
}

#[test]
fn a_denied_or_expired_sign_in_ends() {
    let stand = Stand::start();
    stand.service.lock().unwrap().deny = true;
    assert_eq!(sign_in(&stand).poll().unwrap_err(), AccountError::Denied);
    let mut s = stand.service.lock().unwrap();
    s.deny = false;
    s.expire = true;
    drop(s);
    assert_eq!(sign_in(&stand).poll().unwrap_err(), AccountError::Expired);
}

#[test]
fn a_removed_computer_gets_no_new_ticket() {
    let stand = Stand::start();
    let account = signed_in(&stand);
    assert_eq!(
        account.ticket(&WorkspaceId([1; 16])).unwrap(),
        "ticket-text"
    );
    stand.service.lock().unwrap().revoked = true;
    assert_eq!(
        account.ticket(&WorkspaceId([1; 16])).unwrap_err(),
        AccountError::Refused {
            status: 403,
            code: "revoked".into()
        }
    );
}

#[test]
fn a_space_another_account_holds_is_refused() {
    let stand = Stand::start();
    let account = signed_in(&stand);
    account.claim(&WorkspaceId([1; 16])).unwrap();
    stand.service.lock().unwrap().held_by_other = true;
    assert_eq!(
        account.claim(&WorkspaceId([2; 16])).unwrap_err(),
        AccountError::Refused {
            status: 409,
            code: "space_taken".into()
        }
    );
}

#[test]
fn each_call_reaches_its_route_with_ids_as_base64url() {
    let stand = Stand::start();
    let account = signed_in(&stand);
    let ws = WorkspaceId([9; 16]);
    account.claim(&ws).unwrap();
    account.revoke(&Key([3; 32])).unwrap();
    account.release().unwrap();
    account.free(&ws).unwrap();
    account.delete().unwrap();
    let seen: Vec<(String, String)> = stand.calls()[1..]
        .iter()
        .map(|c| (c.method.clone(), c.path.clone()))
        .collect();
    assert_eq!(
        seen,
        vec![
            ("POST".to_string(), "/v1/token".to_string()),
            ("POST".into(), "/v1/spaces".into()),
            (
                "DELETE".into(),
                format!("/v1/computers/{}", B64.encode([3u8; 32]))
            ),
            ("POST".into(), "/v1/release".into()),
            (
                "DELETE".into(),
                format!("/v1/spaces/{}", B64.encode([9u8; 16]))
            ),
            ("DELETE".into(), "/v1/account".into()),
        ]
    );
    assert_eq!(
        stand.calls()[2].body,
        json!({"space": B64.encode([9u8; 16])})
    );
}

#[test]
fn the_token_is_private_on_disk_and_never_in_a_message() {
    let stand = Stand::start();
    let account = signed_in(&stand);
    let dir = tempfile::tempdir().unwrap();
    account
        .save(dir.path(), std::path::Path::new("account.token"))
        .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.path().join("account.token"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0, "owner-only");
    }
    let again = Account::load(
        &stand.url,
        dir.path(),
        std::path::Path::new("account.token"),
    )
    .unwrap();
    assert!(again.spaces().is_ok());
    // nothing a person or a log could be shown carries it
    stand.service.lock().unwrap().revoked = true;
    let refusal = again.ticket(&WorkspaceId([1; 16])).unwrap_err();
    for shown in [
        format!("{account:?}"),
        format!("{refusal}"),
        format!("{refusal:?}"),
    ] {
        assert!(!shown.contains(TOKEN), "{shown}");
    }
}

#[test]
fn an_unreachable_service_is_offline_not_a_refusal() {
    let stand = Stand::start();
    let account = signed_in(&stand);
    let gone = Account::load(
        "http://127.0.0.1:1",
        tempfile::tempdir().unwrap().path(),
        "x".as_ref(),
    );
    assert!(gone.is_err(), "no token file, no account");
    let dir = tempfile::tempdir().unwrap();
    account.save(dir.path(), "t".as_ref()).unwrap();
    let nowhere = Account::load("http://127.0.0.1:1", dir.path(), "t".as_ref()).unwrap();
    assert_eq!(nowhere.spaces().unwrap_err(), AccountError::Offline);
}

#[test]
fn a_ticket_is_renewed_before_it_expires() {
    let key = SigningKey::from_bytes(&[5; 32]);
    let now = 1_800_000_000u64;
    let made = |expires| {
        ticket::sign(
            &key,
            &Ticket {
                workspace: WorkspaceId([1; 16]),
                computer: KEY,
                max_bytes: 1,
                max_computers: 3,
                expires,
            },
        )
    };
    assert!(!renewal_due(&made(now + 7 * 86_400), now), "fresh");
    assert!(renewal_due(&made(now + 5 * 86_400), now), "a day old");
    assert!(renewal_due(&made(now - 1), now), "expired");
    assert!(renewal_due("garbage", now));
    assert!(renewal_due("", now));
}
