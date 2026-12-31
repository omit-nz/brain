/// A host as it is compared: no port, no closing dot, lowercase, an IPv6 address without its
/// brackets in one form however it was written, and a name outside ASCII in the `xn--` form a
/// browser gives it in. A label that has no such form is only lowercased, so the rest of the host
/// still matches the rule of its parent domain; the never list refuses such a name.
pub fn normalise_host(host: &str) -> String {
    let host = match host.rsplit_once(':') {
        Some((h, port))
            if (h.ends_with(']') || !h.contains(':'))
                && port.bytes().all(|b| b.is_ascii_digit()) =>
        {
            h
        }
        _ => host,
    };
    let host = host.trim_end_matches('.');
    let host = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    let host = match host.parse::<std::net::Ipv6Addr>() {
        Ok(address) => address.to_string(),
        Err(_) => idna::domain_to_ascii(host).unwrap_or_else(|_| {
            // Every dot the conversion knows, so a wide full stop ends a label too.
            (host.split(['.', '\u{3002}', '\u{ff0e}', '\u{ff61}']))
                .map(|l| idna::domain_to_ascii(l).unwrap_or_else(|_| l.to_lowercase()))
                .collect::<Vec<_>>()
                .join(".")
        }),
    };
    // The conversion turns an ideographic full stop into a dot, so a closing one goes after it.
    host.trim_end_matches('.').to_string()
}

/// Whether `host` is `rule` or a host under it.
pub fn domain_rule_matches(rule: &str, host: &str) -> bool {
    let rule = normalise_host(rule);
    let host = normalise_host(host);
    host.strip_suffix(&rule)
        .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
}

/// The host and path of a web page's address, without its query; `None` for any other address.
pub fn split_web_url(url: &str) -> Option<(String, &str)> {
    let url = url.trim();
    let (scheme, rest) = url.split_once("://")?;
    if !matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https") {
        return None;
    }
    let rest = &rest[..rest.find(['?', '#']).unwrap_or(rest.len())];
    let (authority, path) = rest.split_at(rest.find(['/', '\\']).unwrap_or(rest.len()));
    Some((normalise_host(authority.rsplit('@').next()?), path))
}

/// The OS whose column of the catalogue an app id is looked up in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Mac,
    Windows,
    Linux,
}

impl Os {
    pub const HERE: Os = if cfg!(target_os = "macos") {
        Os::Mac
    } else if cfg!(windows) {
        Os::Windows
    } else {
        Os::Linux
    };
}

/// What a browser is built on. Every Chromium browser is read as Chrome is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine {
    Chromium,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppKind {
    Browser(Engine),
    Editor,
    Terminal,
    PersonalChat,
    Mail,
    Finance,
    Health,
    Password,
    System,
    /// Catalogued and not sensitive.
    Other,
}

impl AppKind {
    /// Whether a window of this kind is read before the person has said anything about it.
    pub fn on_by_default(self) -> bool {
        !matches!(
            self,
            Self::PersonalChat
                | Self::Mail
                | Self::Finance
                | Self::Health
                | Self::Password
                | Self::System
        )
    }
}

/// One app and its ids: the macOS bundle id, the Windows executable or app user model id,
/// and the Linux desktop id (without `.desktop`) or `WM_CLASS`. An X11 window is named by its
/// program, so a sensitive app listed by desktop id lists that name too, and a browser the name
/// its process runs under, which the kernel cuts at 15 bytes. An id ending in `*` is
/// a family: every id that starts with what comes before it.
struct App {
    kind: AppKind,
    mac: &'static [&'static str],
    windows: &'static [&'static str],
    linux: &'static [&'static str],
}

const fn app(
    kind: AppKind,
    mac: &'static [&'static str],
    windows: &'static [&'static str],
    linux: &'static [&'static str],
) -> App {
    App {
        kind,
        mac,
        windows,
        linux,
    }
}

const CHROMIUM: AppKind = AppKind::Browser(Engine::Chromium);
const BROWSER: AppKind = AppKind::Browser(Engine::Other);

use AppKind::{Editor, Finance, Health, Mail, Other, Password, PersonalChat, System, Terminal};

#[rustfmt::skip]
const APPS: &[App] = &[
    app(CHROMIUM, &["com.google.Chrome", "com.google.Chrome.*"],
        &["chrome.exe"],
        &["google-chrome", "google-chrome-beta", "google-chrome-unstable", "chrome",
          "com.google.Chrome"]),
    app(CHROMIUM, &["org.chromium.Chromium", "org.chromium.Chromium.*"], &[],
        &["chromium", "chromium-browser", "chromium-browse", "org.chromium.Chromium"]),
    app(CHROMIUM, &["com.microsoft.edgemac", "com.microsoft.edgemac.*"], &["msedge.exe"],
        &["microsoft-edge", "microsoft-edge-beta", "microsoft-edge-dev", "msedge",
          "com.microsoft.Edge"]),
    app(CHROMIUM, &["com.brave.Browser", "com.brave.Browser.*"], &["brave.exe"],
        &["brave-browser", "brave-browser-beta", "brave-browser-nightly", "brave",
          "com.brave.Browser"]),
    app(CHROMIUM, &["company.thebrowser.Browser", "company.thebrowser.dia"], &["Arc.exe"], &[]),
    app(CHROMIUM, &["com.operasoftware.Opera*"], &["opera.exe"], &["opera", "com.opera.Opera"]),
    app(CHROMIUM, &["com.vivaldi.Vivaldi", "com.vivaldi.Vivaldi.*"], &["vivaldi.exe"],
        &["vivaldi-stable", "vivaldi-snapshot", "vivaldi", "vivaldi-bin",
          "com.vivaldi.Vivaldi"]),
    app(BROWSER,
        &["com.apple.Safari", "com.apple.Safari.WebApp.*", "com.apple.SafariTechnologyPreview",
          "com.kagi.kagimacOS", "com.kagi.kagimacOS.RC", "com.duckduckgo.macos.browser"],
        &[], &["org.gnome.Epiphany", "epiphany"]),
    app(BROWSER,
        &["org.mozilla.firefox", "org.mozilla.firefoxdeveloperedition", "org.mozilla.nightly",
          "org.torproject.torbrowser", "org.torproject.torbrowseralpha"],
        &["firefox.exe"], &["firefox", "firefox-esr", "org.mozilla.firefox"]),
    app(BROWSER,
        &["net.librewolf.librewolf", "org.mozilla.librewolf",
          "io.gitlab.librewolf-community.librewolf", "net.mullvad.mullvadbrowser",
          "net.waterfox.waterfox"],
        &[],
        &["librewolf", "LibreWolf", "io.gitlab.librewolf-community", "Mullvad Browser",
          "waterfox", "net.waterfox.waterfox", "Tor Browser"]),
    app(BROWSER, &["app.zen-browser.zen"], &["zen.exe"], &["zen", "app.zen_browser.zen"]),

    app(Editor, &["com.microsoft.VSCode"], &["Code.exe"], &["code", "com.visualstudio.code"]),
    app(Editor, &["dev.zed.Zed"], &["Zed.exe"], &["dev.zed.Zed"]),
    app(Editor, &["com.todesktop.230313mzl4w4u92"], &["Cursor.exe"], &["cursor"]),
    app(Editor, &["com.apple.dt.Xcode"], &[], &[]),
    app(Terminal, &["com.apple.Terminal", "com.googlecode.iterm2", "dev.warp.Warp-Stable"],
        &["WindowsTerminal.exe", "warp.exe"],
        &["org.gnome.Terminal", "gnome-terminal-server", "org.kde.konsole", "dev.warp.Warp"]),
    app(Terminal, &["com.mitchellh.ghostty", "org.alacritty"], &["alacritty.exe"],
        &["com.mitchellh.ghostty", "Alacritty", "kitty"]),
    app(Other, &["us.zoom.xos"], &["Zoom.exe"], &["zoom", "us.zoom.Zoom"]),
    app(Other, &["com.figma.Desktop"], &["Figma.exe"], &[]),
    app(Other, &["notion.id"], &["Notion.exe"], &[]),
    app(Other, &["md.obsidian"], &["Obsidian.exe"], &["obsidian", "md.obsidian.Obsidian"]),
    app(Other, &["com.tinyspeck.slackmacgap"], &["slack.exe"], &["slack", "com.slack.Slack"]),
    app(Other, &["com.microsoft.teams2", "com.microsoft.teams"], &["ms-teams.exe", "Teams.exe"],
        &[]),

    app(PersonalChat, &["net.whatsapp.WhatsApp"],
        &["WhatsApp.exe", "5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App"], &[]),
    app(PersonalChat,
        &["org.whispersystems.signal-desktop", "org.whispersystems.signal-desktop-beta"],
        &["Signal.exe"],
        &["signal", "signal-desktop", "org.signal.Signal"]),
    app(PersonalChat,
        &["ru.keepcoder.Telegram", "org.telegram.desktop", "com.tdesktop.Telegram"],
        &["Telegram.exe"],
        &["org.telegram.desktop", "TelegramDesktop"]),
    app(PersonalChat,
        &["com.hnc.Discord", "com.hnc.DiscordCanary", "com.hnc.DiscordPTB",
          "com.hnc.DiscordDevelopment"],
        &["Discord.exe"],
        &["discord", "com.discordapp.Discord"]),
    app(PersonalChat, &["com.apple.MobileSMS", "com.facebook.archon"], &["Messenger.exe"], &[]),
    app(PersonalChat, &["com.tencent.xinWeChat"], &["WeChat.exe", "Weixin.exe"],
        &["wechat", "com.tencent.WeChat"]),
    app(PersonalChat, &["jp.naver.line.mac"], &["LINE.exe"], &[]),
    app(PersonalChat, &["com.viber.osx"], &["Viber.exe"], &["viber", "com.viber.Viber"]),

    app(Mail, &["com.apple.mail", "com.readdle.smartemail-Mac", "com.mimestream.Mimestream"],
        &["HxOutlook.exe"],
        &["org.gnome.Geary", "geary", "org.gnome.Evolution", "evolution", "org.kde.kmail2",
          "kmail2", "org.kde.kontact", "kontact", "Proton Mail",
          "proton-mail"]),
    app(Mail, &["com.microsoft.Outlook"], &["OUTLOOK.EXE", "olk.exe"], &[]),
    app(Mail, &["org.mozilla.thunderbird"], &["thunderbird.exe"],
        &["thunderbird", "org.mozilla.thunderbird"]),

    app(Password,
        &["com.1password.1password", "com.agilebits.onepassword*"],
        &["1Password.exe"], &["1password", "com.onepassword.OnePassword"]),
    app(Password, &["com.bitwarden.desktop"], &["Bitwarden.exe"],
        &["bitwarden", "com.bitwarden.desktop"]),
    app(Password, &["org.keepassxc.keepassxc"], &["KeePassXC.exe", "KeePass.exe"],
        &["keepassxc", "org.keepassxc.KeePassXC", "keepass2"]),
    app(Password, &["me.proton.pass.electron"], &["ProtonPass.exe"], &["proton-pass", "Proton Pass"]),
    app(Password, &["com.nordsec.nordpass"], &["NordPass.exe"], &["nordpass"]),
    app(Password, &["in.sinew.Enpass-Desktop"], &["Enpass.exe"], &["enpass"]),
    app(Password,
        &["com.apple.keychainaccess", "com.apple.Passwords", "com.lastpass.lastpassmacdesktop",
          "com.dashlane.dashlanephonefinal", "com.callpod.keepermac.lite",
          "com.keepersecurity.passwordmanager"],
        &["keeperpasswordmanager.exe"],
        &["org.gnome.World.Secrets", "secrets", "org.gnome.seahorse.Application", "seahorse",
          "org.kde.kwalletmanager5", "kwalletmanager5", "org.kde.kwalletmanager",
          "kwalletmanager"]),

    app(Finance, &["org.gnucash.Gnucash"], &["gnucash.exe"], &["gnucash", "org.gnucash.GnuCash"]),
    app(Finance, &["com.infinitekind.MoneydanceOSX"], &["Moneydance.exe"], &["moneydance"]),
    app(Finance, &["com.intuit.QuickBooks*"], &["QBW.EXE", "qbw32.exe"], &[]),
    app(Finance, &["com.quicken.Quicken*"], &["qw.exe"], &[]),
    app(Finance, &["com.iggsoftware.banktivity*", "com.moneymoney-app.retail"], &[], &[]),
    app(Finance, &[], &["tally.exe"], &[]),
    app(Finance, &[], &["mmex.exe"], &["mmex", "org.moneymanagerex.MMEX"]),
    app(Finance, &["fr.free.Homebank"], &["homebank.exe"], &["homebank", "fr.free.Homebank"]),
    app(Finance, &[], &[], &["org.kde.kmymoney", "kmymoney", "org.kde.skrooge", "skrooge"]),
    app(Finance,
        &["nz.co.anz.goMoneynz", "nz.co.asb.mobile.asbmobile", "nz.co.bnz.MobileBanking",
          "nz.co.bnz.BusinessBanking", "nz.co.westpac.mobilebanking", "nz.co.kiwibank.mobile"],
        &[], &[]),

    app(Health, &["com.horosproject.horos", "com.rossetantoine.osirix"],
        &["RadiAntViewer.exe", "mDicom.exe"], &["dev.Cogitri.Health", "health", "weasis"]),

    app(System, &["com.apple.systempreferences"],
        &["SystemSettings.exe", "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel"],
        &["org.gnome.Settings", "gnome-control-center", "systemsettings"]),
];

/// The kind of the app with this id on `os`; `None` for an app the catalogue does not name.
pub fn app_kind(os: Os, id: &str) -> Option<AppKind> {
    APPS.iter()
        .find(|a| {
            let ids = match os {
                Os::Mac => a.mac,
                Os::Windows => a.windows,
                Os::Linux => a.linux,
            };
            ids.iter().any(|known| is_id(known, id))
        })
        .map(|a| a.kind)
}

/// Whether `id` is the catalogued id `known`, or one of its family.
fn is_id(known: &str, id: &str) -> bool {
    match known.strip_suffix('*') {
        Some(family) => id
            .get(..family.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(family)),
        None => known.eq_ignore_ascii_case(id),
    }
}

/// Sensitive sites by kind: a host, or a host and the first part of a path.
#[rustfmt::skip]
const SITES: &[(AppKind, &[&str])] = &[
    (Password, &[
        "1password.com", "bitwarden.com", "lastpass.com", "dashlane.com", "keepersecurity.com",
        "nordpass.com", "pass.proton.me", "accounts.google.com", "myaccount.google.com",
        "account.microsoft.com", "login.microsoftonline.com", "login.live.com",
        "appleid.apple.com", "account.apple.com",
    ]),
    (Finance, &[
        "paypal.com", "wise.com", "revolut.com", "venmo.com", "stripe.com", "xero.com", "ynab.com",
        "anz.co.nz", "asb.co.nz", "bnz.co.nz", "westpac.co.nz", "kiwibank.co.nz", "tsb.co.nz",
        "co-operativebank.co.nz", "sbsbank.co.nz", "heartland.co.nz", "rabobank.co.nz",
        "hsbc.co.nz", "ird.govt.nz", "workandincome.govt.nz", "my.msd.govt.nz",
        "realme.govt.nz",
        "commbank.com.au", "westpac.com.au", "anz.com.au", "nab.com.au", "ato.gov.au",
        "barclays.co.uk", "hsbc.co.uk", "lloydsbank.com", "natwest.com", "monzo.com",
        "tax.service.gov.uk",
        "chase.com", "bankofamerica.com", "wellsfargo.com", "citi.com", "capitalone.com",
        "americanexpress.com", "fidelity.com", "schwab.com", "vanguard.com", "irs.gov",
        "rbcroyalbank.com", "td.com", "scotiabank.com",
        "ing.com", "deutsche-bank.de", "sparkasse.de", "bnpparibas.net", "santander.com",
    ]),
    (Health, &[
        "acc.co.nz", "managemyhealth.co.nz", "southerncross.co.nz", "healthpoint.co.nz",
        "myindici.co.nz", "nhs.uk", "mychart.org", "mychart.com", "followmyhealth.com",
        "patient.info", "healthcare.gov", "medicare.gov", "kaiserpermanente.org", "doctolib.fr",
        "doctolib.de",
    ]),
    (Mail, &[
        "mail.google.com", "outlook.live.com", "outlook.office.com",
        "outlook.office365.com/mail", "outlook.office365.com/owa", "app.fastmail.com",
        "icloud.com/mail", "mail.proton.me", "mail.yahoo.com", "mail.aol.com", "mail.zoho.com",
    ]),
    (PersonalChat, &[
        "web.whatsapp.com", "messenger.com", "discord.com", "instagram.com", "web.telegram.org",
        "teams.live.com", "facebook.com/messages", "messages.google.com/web",
    ]),
];

/// The kind of a sensitive site, or `None`. `path` is as [`split_web_url`] gives it, with or
/// without its leading `/`.
pub fn site_kind(host: &str, path: &str) -> Option<AppKind> {
    // A browser reads `\` as `/`, as `split_web_url` does.
    let path = path.replace('\\', "/").to_ascii_lowercase();
    let path = path.trim_start_matches('/');
    SITES
        .iter()
        .find(|(_, entries)| {
            entries.iter().any(|entry| {
                let (rule_host, prefix) = entry.split_once('/').unwrap_or((entry, ""));
                domain_rule_matches(rule_host, host)
                    && path.strip_prefix(prefix).is_some_and(|rest| {
                        rest.is_empty() || prefix.is_empty() || rest.starts_with('/')
                    })
            })
        })
        .map(|(kind, _)| *kind)
}

// These two names may be written in this file only, so their test is here.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_names_allowed_only_here_are_catalogued() {
        for os in [Os::Mac, Os::Linux] {
            let kind = app_kind(os, "com.mitchellh.ghostty");
            assert_eq!(kind, Some(AppKind::Terminal), "{os:?}");
        }
        assert_eq!(site_kind("revolut.com", ""), Some(AppKind::Finance));
    }
}
