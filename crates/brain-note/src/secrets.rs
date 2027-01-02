//! The shapes of a credential the prompt guard stops. Wider than `holds_secret` on makers'
//! shapes, though storage also catches a name with its value, which the guard does not.

use std::sync::LazyLock;

use regex::Regex;

use crate::redact::SecretKind::{self, AddressPassword, PrivateKey, Token};

/// The guard's shapes: learning-loop's, bounded and widened. Not every secret. Storage keeps its
/// own list in `disclosure.rs`, so a maker's shape added there is added here too, or not stopped.
pub(crate) static SECRETS: LazyLock<Vec<(SecretKind, Regex)>> = LazyLock::new(|| {
    [
        (Token, r"(?:AKIA|ASIA)[0-9A-Z]{16,}"),
        (Token, r"gh[posur]_[A-Za-z0-9]{36,}"),
        (Token, r"github_pat_[A-Za-z0-9_]{22,}"),
        (Token, r"glpat-[A-Za-z0-9_-]{20,}"),
        (Token, r"AIza[0-9A-Za-z_-]{35,}"),
        (Token, r"sk-ant-api[A-Za-z0-9_-]{20,}"),
        (Token, r"(?:sk|rk)_(?:live|test)_[A-Za-z0-9]{20,}"),
        // At a word's start: `task-` and `risk-` end in the same three letters.
        // A key in pasted JSON or an address may follow a written `\n` or `%3D`. A word is ASCII's:
        // Chinese and Japanese are typed with no space before a key.
        (Token, r"(?:(?-u:\b)|\\[nrt]|%[0-9A-Fa-f]{2})(?P<secret>sk-[A-Za-z0-9_-]{20,})"),
        (Token, r"whsec_[A-Za-z0-9+/=]{20,}"),
        (Token, r"npm_[A-Za-z0-9]{36,}"),
        (Token, r"hf_[A-Za-z0-9]{30,}"),
        (Token, r"cfpat-[A-Za-z0-9_-]{20,}"),
        (Token, r"Bearer\s+[A-Za-z0-9._~\-/+=]{20,}"),
        (Token, r"xox[abprs]-[A-Za-z0-9-]{10,}"),
        // An encrypted token has five parts, the second empty when both ends already hold the key.
        // Any further parts too: one typed against this one is taken with it.
        (Token, r"eyJ[A-Za-z0-9_-]{10,}\.(?:[A-Za-z0-9_-]{10,}|\.[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]*)\.[A-Za-z0-9_-]{10,}(?:\.{1,2}[A-Za-z0-9_-]{10,}|\.[A-Za-z0-9_-]{1,9}\.[A-Za-z0-9_-]{10,})*"),
        // A webhook address that carries its key: whoever holds it can post. A host named alone,
        // or with a slot where the key goes, is none.
        (Token, r"(?i)hooks\.slack\.com/(?:services|workflows|triggers)/(?:[A-Za-z0-9_-]+/)*[A-Za-z0-9_-]{16,}"),
        (Token, r"(?i)discord(?:app)?\.com/api/(?:v\d+/)?webhooks/\d+/[A-Za-z0-9_-]{16,}"),
        (Token, r"(?i)hooks\.zapier\.com/hooks/catch/\d+/[A-Za-z0-9]{5,}"),
        (Token, r"(?i)(?:webhook\.office|outlook\.office(?:365)?)\.com/webhook(?:b2)?/[A-Za-z0-9-]{16,}(?:(?:@|%40|/)[A-Za-z0-9_~-]+)*"),
        (Token, r"(?i)api\.telegram\.org/(?:file/)?bot\d+:[A-Za-z0-9_-]{30,}"),
        // A key with no END line runs to the end of the text.
        (PrivateKey, r"(?s:-----BEGIN [A-Z ]*PRIVATE KEY(?: BLOCK)?-----.*?(?:-----END [A-Z ]*PRIVATE KEY(?: BLOCK)?-----|\z))"),
        // The user name may be an email address: the last `@` ends the password.
        (AddressPassword, r"(?i)[a-z][a-z0-9+.-]*://[^\s/:]*:(?P<secret>[^\s/]+)@"),
        // With the quotes JSON puts round the name and the value.
        (Token, r#"(?i)Authorization["']?\s*:\s*["']?(?:Basic\s+[A-Za-z0-9+/=]{8,}|Bearer\s+[A-Za-z0-9._~\-/+=]{20,})"#),
        // gitleaks v8.28.0: SendGrid, Shopify, PyPI, DigitalOcean, Linear and Postman.
        (Token, r"SG\.[A-Za-z0-9_-]{22}\.[A-Za-z0-9_-]{43,}"),
        (Token, r"shpat_[a-fA-F0-9]{32,}"),
        (Token, r"shpca_[a-fA-F0-9]{32,}"),
        (Token, r"shppa_[a-fA-F0-9]{32,}"),
        (Token, r"shpss_[a-fA-F0-9]{32,}"),
        (Token, r"pypi-AgEIcHlwaS5vcmc[A-Za-z0-9_-]{50,}"),
        (Token, r"dop_v1_[a-f0-9]{64,}"),
        (Token, r"lin_api_[A-Za-z0-9]{40,}"),
        (Token, r"PMAK-[A-Fa-f0-9]{24}-[A-Fa-f0-9]{34,}"),
        // Google's OAuth client secret, which gitleaks has no rule for.
        (Token, r"GOCSPX-[A-Za-z0-9_-]{20,}"),
    ]
    .into_iter()
    .map(|(kind, p)| (kind, Regex::new(p).expect("secret pattern compiles")))
    .collect()
});
