use brain_whatsapp::media::media_path;
use std::path::Path;

const CHAT: &str = "0190f3a4-7b1c-7d2e-9f00-1a2b3c4d5e6f";

#[test]
fn media_path_refuses_hostile_parts() {
    let d = Path::new("/data");
    assert_eq!(
        media_path(d, CHAT, "3EB0C431C26A1916E1", "ogg"),
        Some(d.join("media").join(CHAT).join("3EB0C431C26A1916E1.ogg"))
    );
    for (chat, id, ext) in [
        (CHAT, "../x", "ogg"),
        (CHAT, "a/b", "ogg"),
        (CHAT, "a\0b", "ogg"),
        (CHAT, "", "ogg"),
        (CHAT, &"A".repeat(65), "ogg"),
        (CHAT, "a.b", "ogg"),
        ("../../etc", "A", "ogg"),
        ("0190f3a4-7b1c-7d2e-9f00-1a2b3c4d5e6", "A", "ogg"),
        ("0190f3a4/7b1c-7d2e-9f00-1a2b3c4d5e6f", "A", "ogg"),
        ("0190f3a47b1c-7d2e-9f00-1a2b3c4d5e6f-", "A", "ogg"),
        (CHAT, "A", "sh"),
        (CHAT, "A", "ogg/../x"),
    ] {
        assert_eq!(media_path(d, chat, id, ext), None, "{chat} {id} {ext}");
    }
    assert!(media_path(d, CHAT, &"A".repeat(64), "bin").is_some());
    for ext in ["ogg", "jpg", "mp4", "webp", "bin"] {
        assert!(media_path(d, CHAT, "A", ext).is_some(), "{ext}");
    }
}
