use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppType {
    Browser,
    Editor,
    Terminal,
    Chat,
    Mail,
    Meeting,
    Design,
    Docs,
    Finance,
    Password,
    System,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatKind {
    Work,
    Personal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Defaults {
    pub app_type: AppType,
    pub chat_kind: Option<ChatKind>,
    pub enabled: bool,
}

use AppType::*;

/// The browsers capture asks by AppleScript for the URL and private mode: the only apps it
/// ever needs Automation permission for.
pub const AUTOMATED_BROWSERS: &[&str] = &[
    "com.google.Chrome",
    "com.google.Chrome.beta",
    "com.google.Chrome.canary",
];

const BROWSERS: &[&str] = &[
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
];

const PERSONAL_CHAT: &[&str] = &[
    "net.whatsapp.WhatsApp",
    "com.apple.MobileSMS",
    "com.hnc.Discord",
    "org.whispersystems.signal-desktop",
    "ru.keepcoder.Telegram",
    "org.telegram.desktop",
    "com.facebook.archon",
    "com.tencent.xinWeChat",
    "jp.naver.line.mac",
    "com.viber.osx",
];

const WORK_CHAT: &[&str] = &[
    "com.tinyspeck.slackmacgap",
    "com.microsoft.teams2",
    "com.microsoft.teams",
];

const OTHERS: &[(&str, AppType)] = &[
    ("com.microsoft.VSCode", Editor),
    ("dev.zed.Zed", Editor),
    ("com.todesktop.230313mzl4w4u92", Editor),
    ("com.apple.dt.Xcode", Editor),
    ("com.apple.Terminal", Terminal),
    ("com.googlecode.iterm2", Terminal),
    ("com.mitchellh.ghostty", Terminal),
    ("org.alacritty", Terminal),
    ("dev.warp.Warp-Stable", Terminal),
    ("com.apple.mail", Mail),
    ("com.microsoft.Outlook", Mail),
    ("com.readdle.smartemail-Mac", Mail),
    ("com.mimestream.Mimestream", Mail),
    ("us.zoom.xos", Meeting),
    ("com.figma.Desktop", Design),
    ("notion.id", Docs),
    ("md.obsidian", Docs),
    ("com.1password.1password", Password),
    ("com.bitwarden.desktop", Password),
    ("com.apple.keychainaccess", Password),
    ("com.apple.Passwords", Password),
    ("com.agilebits.onepassword7", Password),
    ("com.agilebits.onepassword-osx", Password),
    ("com.agilebits.onepassword", Password),
    ("com.lastpass.lastpassmacdesktop", Password),
    ("org.keepassxc.keepassxc", Password),
    ("me.proton.pass.electron", Password),
    ("com.dashlane.dashlanephonefinal", Password),
    ("com.nordsec.nordpass", Password),
    ("com.callpod.keepermac.lite", Password),
    ("com.keepersecurity.passwordmanager", Password),
    ("nz.co.anz.goMoneynz", Finance),
    ("nz.co.asb.mobile.asbmobile", Finance),
    ("nz.co.bnz.MobileBanking", Finance),
    ("nz.co.bnz.BusinessBanking", Finance),
    ("nz.co.westpac.mobilebanking", Finance),
    ("nz.co.kiwibank.mobile", Finance),
    ("com.apple.systempreferences", System),
    ("nz.omit.desk", System),
];

pub fn default_for(bundle_id: &str) -> Defaults {
    let listed = |ids: &[&str]| ids.iter().any(|id| id.eq_ignore_ascii_case(bundle_id));
    let (app_type, chat_kind) = if listed(BROWSERS) {
        (Browser, None)
    } else if listed(PERSONAL_CHAT) {
        (Chat, Some(ChatKind::Personal))
    } else if listed(WORK_CHAT) {
        (Chat, Some(ChatKind::Work))
    } else {
        let app_type = OTHERS
            .iter()
            .find_map(|(id, t)| id.eq_ignore_ascii_case(bundle_id).then_some(*t))
            .unwrap_or(Other);
        (app_type, None)
    };
    Defaults {
        app_type,
        chat_kind,
        enabled: !matches!(app_type, Password | Finance | System),
    }
}

pub const DEFAULT_OFF_DOMAINS: &[&str] = &[
    "anz.co.nz",
    "asb.co.nz",
    "bnz.co.nz",
    "westpac.co.nz",
    "kiwibank.co.nz",
    "tsb.co.nz",
    "co-operativebank.co.nz",
    "sbsbank.co.nz",
    "heartland.co.nz",
    "rabobank.co.nz",
    "hsbc.co.nz",
    "ird.govt.nz",
    "acc.co.nz",
    "workandincome.govt.nz",
    "my.msd.govt.nz",
    "realme.govt.nz",
    "managemyhealth.co.nz",
    "southerncross.co.nz",
    "healthpoint.co.nz",
    "myindici.co.nz",
    "paypal.com",
    "wise.com",
    "1password.com",
    "bitwarden.com",
    "keepersecurity.com",
    "nordpass.com",
    "pass.proton.me",
    "lastpass.com",
    "dashlane.com",
    "accounts.google.com",
    "myaccount.google.com",
    "account.microsoft.com",
    "login.microsoftonline.com",
    "appleid.apple.com",
];

pub const PERSONAL_CHAT_DOMAINS: &[&str] = &[
    "web.whatsapp.com",
    "messenger.com",
    "discord.com",
    "instagram.com",
    "web.telegram.org",
    "teams.live.com",
    "facebook.com/messages",
    "messages.google.com/web",
];

pub const WEBMAIL_DOMAINS: &[&str] = &[
    "mail.google.com",
    "outlook.live.com",
    "outlook.office.com",
    "outlook.office365.com/mail",
    "outlook.office365.com/owa",
    "app.fastmail.com",
    "icloud.com/mail",
    "mail.proton.me",
];

pub(crate) fn normalise_host(host: &str) -> String {
    let host = match host.rsplit_once(':') {
        Some((h, port)) if !h.contains(':') && port.bytes().all(|b| b.is_ascii_digit()) => h,
        _ => host,
    };
    host.trim_end_matches('.').to_ascii_lowercase()
}

pub fn split_url(url: &str) -> (String, String) {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let (authority, path) = rest.split_once(['/', '\\']).unwrap_or((rest, ""));
    let authority = authority.split(['?', '#']).next().unwrap_or_default();
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let host = authority.rsplit('@').next().unwrap_or_default();
    (normalise_host(host), path.to_string())
}

pub fn domain_rule_matches(rule: &str, host: &str) -> bool {
    let rule = normalise_host(rule);
    let host = normalise_host(host);
    host.strip_suffix(&rule)
        .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
}

pub fn is_webmail(host: &str, path: &str) -> bool {
    url_listed(WEBMAIL_DOMAINS, host, path)
}

fn url_listed(entries: &[&str], host: &str, path: &str) -> bool {
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let path = path.trim_start_matches('/').to_ascii_lowercase();
    entries.iter().any(|entry| {
        let (rule_host, prefix) = entry.split_once('/').unwrap_or((entry, ""));
        domain_rule_matches(rule_host, host)
            && path
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.is_empty() || prefix.is_empty() || rest.starts_with('/'))
    })
}

pub fn default_domain_enabled(host: &str) -> Option<bool> {
    DEFAULT_OFF_DOMAINS
        .iter()
        .any(|rule| domain_rule_matches(rule, host))
        .then_some(false)
}

pub fn is_personal_chat_domain(host: &str, path: &str) -> bool {
    url_listed(PERSONAL_CHAT_DOMAINS, host, path)
}
