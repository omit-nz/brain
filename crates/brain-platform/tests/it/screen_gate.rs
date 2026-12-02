use brain_platform::screen::{
    AppType, ChatKind, DEFAULT_OFF_DOMAINS, PERSONAL_CHAT_DOMAINS, default_domain_enabled,
    default_for, domain_rule_matches, is_personal_chat_domain, is_webmail, split_url,
};

#[test]
fn defaults_turn_off_password_finance_keychain_settings_and_desk() {
    for (id, app_type) in [
        ("com.1password.1password", AppType::Password),
        ("com.bitwarden.desktop", AppType::Password),
        ("com.apple.keychainaccess", AppType::Password),
        ("com.apple.systempreferences", AppType::System),
        ("nz.omit.desk", AppType::System),
        ("nz.co.anz.goMoneynz", AppType::Finance),
        ("nz.co.asb.mobile.asbmobile", AppType::Finance),
        ("nz.co.bnz.MobileBanking", AppType::Finance),
        ("nz.co.westpac.mobilebanking", AppType::Finance),
        ("nz.co.kiwibank.mobile", AppType::Finance),
    ] {
        let d = default_for(id);
        assert_eq!(d.app_type, app_type, "{id}");
        assert!(!d.enabled, "{id}");
    }
}

#[test]
fn chat_apps_are_classified() {
    for id in [
        "net.whatsapp.WhatsApp",
        "com.apple.MobileSMS",
        "com.hnc.Discord",
        "org.whispersystems.signal-desktop",
        "ru.keepcoder.Telegram",
        "com.facebook.archon",
        "com.tencent.xinWeChat",
        "jp.naver.line.mac",
        "com.viber.osx",
    ] {
        let d = default_for(id);
        assert_eq!(
            (d.app_type, d.chat_kind),
            (AppType::Chat, Some(ChatKind::Personal)),
            "{id}"
        );
        assert!(d.enabled, "{id}");
    }
    for id in ["com.tinyspeck.slackmacgap", "com.microsoft.teams2"] {
        let d = default_for(id);
        assert_eq!(
            (d.app_type, d.chat_kind),
            (AppType::Chat, Some(ChatKind::Work)),
            "{id}"
        );
    }
}

#[test]
fn browsers_are_catalogued() {
    for id in [
        "com.apple.Safari",
        "com.google.Chrome",
        "com.google.Chrome.beta",
        "com.google.Chrome.canary",
        "company.thebrowser.Browser",
        "company.thebrowser.dia",
        "com.brave.Browser",
        "com.microsoft.edgemac",
        "org.mozilla.firefox",
        "org.mozilla.firefoxdeveloperedition",
        "com.operasoftware.Opera",
        "com.vivaldi.Vivaldi",
        "com.kagi.kagimacOS",
        "app.zen-browser.zen",
        "com.duckduckgo.macos.browser",
    ] {
        let d = default_for(id);
        assert_eq!(d.app_type, AppType::Browser, "{id}");
        assert!(d.enabled, "{id}");
    }
}

#[test]
fn unknown_app_is_other_and_on() {
    let d = default_for("com.example.unheard-of");
    assert_eq!(
        (d.app_type, d.chat_kind, d.enabled),
        (AppType::Other, None, true)
    );
}

#[test]
fn domain_rule_covers_subdomains() {
    assert!(domain_rule_matches("anz.co.nz", "anz.co.nz"));
    assert!(domain_rule_matches("anz.co.nz", "digital.anz.co.nz"));
    assert!(!domain_rule_matches("anz.co.nz", "notanz.co.nz"));
    assert!(!domain_rule_matches("anz.co.nz", "co.nz"));
}

#[test]
fn default_off_domains_cover_the_banks() {
    for bank in [
        "anz.co.nz",
        "asb.co.nz",
        "bnz.co.nz",
        "westpac.co.nz",
        "kiwibank.co.nz",
    ] {
        assert!(DEFAULT_OFF_DOMAINS.contains(&bank), "{bank}");
    }
}

#[test]
fn domain_rule_ignores_case() {
    assert!(domain_rule_matches("anz.co.nz", "Digital.ANZ.co.nz"));
    assert!(domain_rule_matches("ANZ.co.nz", "anz.co.nz"));
}

#[test]
fn webmail_matches_host_and_path_prefix() {
    assert!(is_webmail("mail.google.com", "/mail/u/0"));
    assert!(is_webmail("www.icloud.com", "/mail"));
    assert!(is_webmail("icloud.com", "/mail"));
    assert!(is_webmail("outlook.office365.com", "/mail/inbox"));
    assert!(!is_webmail("outlook.office365.com", "/calendar"));
    assert!(is_webmail("outlook.office365.com", "/owa/projection.aspx"));
    assert!(is_webmail("mail.proton.me", "/u/0/inbox"));
    for id in [
        "com.microsoft.Outlook",
        "com.readdle.smartemail-Mac",
        "com.mimestream.Mimestream",
    ] {
        assert_eq!(default_for(id).app_type, AppType::Mail, "{id}");
    }
    assert!(is_webmail("www.icloud.com", "/mail/"));
    assert!(is_webmail("www.icloud.com", "/mail/inbox"));
    assert!(!is_webmail("www.icloud.com", "/notes"));
    assert!(!is_webmail("www.icloud.com", "/mailbox"));
    assert!(!is_webmail("example.com", "/mail"));
}

#[test]
fn host_normalisation_cannot_slip_past_a_rule() {
    assert!(domain_rule_matches("anz.co.nz", "digital.anz.co.nz."));
    assert!(domain_rule_matches("anz.co.nz", "anz.co.nz:443"));
    assert!(domain_rule_matches("anz.co.nz", "Digital.ANZ.co.nz.:8443"));
    assert!(!domain_rule_matches("anz.co.nz", "notanz.co.nz:443"));
    assert!(is_webmail("mail.google.com.", "/mail"));
    assert!(is_webmail("mail.google.com:443", "/mail"));
}

#[test]
fn a_backslash_ends_the_authority_like_a_slash() {
    assert_eq!(
        split_url("https://bank.co.nz\\@evil.com/x"),
        ("bank.co.nz".to_string(), "@evil.com/x".to_string())
    );
}

#[test]
fn webmail_ignores_query_fragment_and_case() {
    assert!(is_webmail("www.icloud.com", "/MAIL/inbox"));
    assert!(is_webmail("www.icloud.com", "/mail?x=1"));
    assert!(is_webmail("www.icloud.com", "/mail#top"));
    assert!(!is_webmail("www.icloud.com", "/notes?next=/mail"));
    assert!(!is_webmail("www.icloud.com", "/mailbox?a=/mail/"));
}

#[test]
fn every_default_off_domain_is_off() {
    for rule in DEFAULT_OFF_DOMAINS {
        assert_eq!(default_domain_enabled(rule), Some(false), "{rule}");
        assert_eq!(
            default_domain_enabled(&format!("login.{rule}")),
            Some(false),
            "{rule}"
        );
    }
    for rule in [
        "tsb.co.nz",
        "co-operativebank.co.nz",
        "sbsbank.co.nz",
        "heartland.co.nz",
        "rabobank.co.nz",
        "hsbc.co.nz",
        "acc.co.nz",
        "workandincome.govt.nz",
        "my.msd.govt.nz",
        "realme.govt.nz",
        "ird.govt.nz",
        "managemyhealth.co.nz",
        "southerncross.co.nz",
        "healthpoint.co.nz",
        "myindici.co.nz",
        "paypal.com",
        "wise.com",
        "my.1password.com",
        "vault.bitwarden.com",
        "keepersecurity.com",
        "nordpass.com",
        "pass.proton.me",
        "lastpass.com",
        "myaccount.google.com",
        "account.microsoft.com",
        "accounts.google.com",
        "login.microsoftonline.com",
        "appleid.apple.com",
    ] {
        assert!(default_domain_enabled(rule) == Some(false), "{rule}");
    }
}

#[test]
fn every_personal_chat_domain_is_personal() {
    for entry in PERSONAL_CHAT_DOMAINS {
        let (host, path) = entry.split_once('/').unwrap_or((entry, ""));
        assert!(is_personal_chat_domain(host, path), "{entry}");
        assert!(
            is_personal_chat_domain(&format!("www.{host}"), path),
            "{entry}"
        );
    }
    assert!(!is_personal_chat_domain("notdiscord.com", ""));
    assert!(!is_personal_chat_domain("slack.com", ""));
    assert!(!is_personal_chat_domain("facebook.com", "/marketplace"));
    assert!(is_personal_chat_domain("m.facebook.com", "/messages/t/123"));
    assert!(is_personal_chat_domain(
        "messages.google.com",
        "/web/conversations"
    ));
    assert!(!is_personal_chat_domain("linkedin.com", "/messaging"));
    assert_eq!(default_domain_enabled("example.com"), None);
}

#[test]
fn password_manager_apps_are_off() {
    for id in [
        "com.apple.Passwords",
        "com.agilebits.onepassword7",
        "com.agilebits.onepassword-osx",
        "com.lastpass.lastpassmacdesktop",
        "org.keepassxc.keepassxc",
        "me.proton.pass.electron",
        "com.dashlane.dashlanephonefinal",
        "com.nordsec.nordpass",
        "com.callpod.keepermac.lite",
    ] {
        let d = default_for(id);
        assert_eq!(d.app_type, AppType::Password, "{id}");
        assert!(!d.enabled, "{id}");
    }
}

#[test]
fn work_chat_apps_stay_on() {
    for id in [
        "com.tinyspeck.slackmacgap",
        "com.microsoft.teams2",
        "com.microsoft.teams",
    ] {
        let d = default_for(id);
        assert_eq!(d.chat_kind, Some(ChatKind::Work), "{id}");
        assert!(d.enabled, "{id}");
    }
    let d = default_for("org.telegram.desktop");
    assert_eq!(d.chat_kind, Some(ChatKind::Personal));
}
