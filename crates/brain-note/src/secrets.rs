//! The shapes of a credential the prompt guard stops. Wider than what `holds_secret` keeps out
//! of storage, which stays as it was.

use std::sync::LazyLock;

use regex::Regex;

use crate::redact::SecretKind::{self, AddressPassword, PrivateKey, Token};

/// The credential shapes brain knows: learning-loop's, bounded and widened. Not every secret; a
/// key written in prose with no name before it passes. The group named `value` is what a name was
/// given, which may only stand in for a secret.
pub(crate) static SECRETS: LazyLock<Vec<(Option<SecretKind>, Regex)>> = LazyLock::new(|| {
    [
        (Some(Token), r"(?:AKIA|ASIA)[0-9A-Z]{16,}"),
        (Some(Token), r"gh[posur]_[A-Za-z0-9]{36,}"),
        (Some(Token), r"github_pat_[A-Za-z0-9_]{22,}"),
        (Some(Token), r"glpat-[A-Za-z0-9_-]{20,}"),
        (Some(Token), r"AIza[0-9A-Za-z_-]{35,}"),
        (Some(Token), r"sk-ant-api[A-Za-z0-9_-]{20,}"),
        (Some(Token), r"(?:sk|rk)_(?:live|test)_[A-Za-z0-9]{20,}"),
        // At a word's start: `task-` and `risk-` end in the same three letters.
        (Some(Token), r"\bsk-[A-Za-z0-9_-]{20,}"),
        (Some(Token), r"whsec_[A-Za-z0-9+/=]{20,}"),
        (Some(Token), r"npm_[A-Za-z0-9]{36,}"),
        (Some(Token), r"hf_[A-Za-z0-9]{30,}"),
        (Some(Token), r"cfpat-[A-Za-z0-9_-]{20,}"),
        (Some(Token), r"Bearer\s+[A-Za-z0-9._~\-/+=]{20,}"),
        (Some(Token), r"xox[abprs]-[A-Za-z0-9-]{10,}"),
        // An encrypted token has five parts, the second empty when both ends already hold the key.
        // Any further parts too: one typed against this one is taken with it.
        (Some(Token), r"eyJ[A-Za-z0-9_-]{10,}\.(?:[A-Za-z0-9_-]{10,}|\.[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]*)\.[A-Za-z0-9_-]{10,}(?:\.{1,2}[A-Za-z0-9_-]{10,}|\.[A-Za-z0-9_-]{1,9}\.[A-Za-z0-9_-]{10,})*"),
        // A webhook address that carries its key: whoever holds it can post. A host named alone,
        // or with a slot where the key goes, is none.
        (Some(Token), r"(?i)hooks\.slack\.com/(?:services|workflows|triggers)/(?:[A-Za-z0-9_-]+/)*[A-Za-z0-9_-]{16,}"),
        (Some(Token), r"(?i)discord(?:app)?\.com/api/(?:v\d+/)?webhooks/\d+/[A-Za-z0-9_-]{16,}"),
        (Some(Token), r"(?i)hooks\.zapier\.com/hooks/catch/\d+/[A-Za-z0-9]{5,}"),
        (Some(Token), r"(?i)(?:webhook\.office|outlook\.office(?:365)?)\.com/webhook(?:b2)?/[A-Za-z0-9-]{16,}(?:(?:@|%40|/)[A-Za-z0-9_~-]+)*"),
        (Some(Token), r"(?i)api\.telegram\.org/(?:file/)?bot\d+:[A-Za-z0-9_-]{30,}"),
        // A key with no END line runs to the end of the text.
        (Some(PrivateKey), r"(?s:-----BEGIN [A-Z ]*PRIVATE KEY(?: BLOCK)?-----.*?(?:-----END [A-Z ]*PRIVATE KEY(?: BLOCK)?-----|\z))"),
        (Some(AddressPassword), r"(?i)[a-z][a-z0-9+.-]*://[^\s/:@]*:(?P<secret>[^\s/]+)@"),
        // A name given a value: `DB_PASSWORD=v`, `**API key:** v`, `'token' => v`. No word
        // boundary before the name, so `accessToken` counts. The value is capped so that looking
        // again behind a placeholder stays linear.
        (None, r#"(?i)(?P<name>password|passwd|passphrase|pwd|secret[_ -]?access[_ -]?key|secret[_ -]?key|secret|token|api[_ -]?key|access[_ -]?key|private[_ -]?key|client[_ -]?secret)["'*_`]*[^\S\n]*(?:=>|[:=])[*_`]*[^\S\n]*(?:\n[^\S\n]*)?(?P<value>["']?[^\s"']{6,256})"#),
        (Some(Token), r"(?i)Authorization:\s*Basic\s+[A-Za-z0-9+/=]{8,}"),
        // gitleaks v8.28.0: SendGrid, Shopify, PyPI, DigitalOcean, Linear and Postman.
        (Some(Token), r"SG\.[A-Za-z0-9_-]{22}\.[A-Za-z0-9_-]{43,}"),
        (Some(Token), r"shpat_[a-fA-F0-9]{32,}"),
        (Some(Token), r"shpca_[a-fA-F0-9]{32,}"),
        (Some(Token), r"shppa_[a-fA-F0-9]{32,}"),
        (Some(Token), r"shpss_[a-fA-F0-9]{32,}"),
        (Some(Token), r"pypi-AgEIcHlwaS5vcmc[A-Za-z0-9_-]{50,}"),
        (Some(Token), r"dop_v1_[a-f0-9]{64,}"),
        (Some(Token), r"lin_api_[A-Za-z0-9]{40,}"),
        (Some(Token), r"PMAK-[A-Fa-f0-9]{24}-[A-Fa-f0-9]{34,}"),
        // Google's OAuth client secret, which gitleaks has no rule for.
        (Some(Token), r"GOCSPX-[A-Za-z0-9_-]{20,}"),
    ]
    .into_iter()
    .map(|(kind, p)| (kind, Regex::new(p).expect("secret pattern compiles")))
    .collect()
});
