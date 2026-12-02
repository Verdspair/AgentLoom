use regex::Regex;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;
use thiserror::Error;

#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
pub enum DeniedCategory {
    #[error("platform_login")]
    PlatformLogin,
    #[error("credential_store")]
    CredentialStore,
    #[error("private_key")]
    PrivateKey,
    #[error("environment_secrets")]
    EnvironmentSecrets,
    #[error("authentication_token")]
    AuthenticationToken,
    #[error("unknown_blob")]
    UnknownBlob,
    #[error("unapproved_source")]
    UnapprovedSource,
    #[error("invalid_path")]
    InvalidPath,
}

type Decision = Result<(), DeniedCategory>;

static PRIVATE_KEY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)-----BEGIN (?:[A-Z0-9]+[ -])*PRIVATE KEY(?: BLOCK)?-----|\bage-secret-key-1[0-9a-z]{16,}|\bputty-user-key-file-\d+:")
        .expect("private key pattern")
});

static AUTHENTICATION_VALUE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)\b(?:bearer|authorization[\x22']?\s*[:=]\s*[\x22']?\s*basic)\s+[a-z0-9._~+/=-]{8,}",
        r"|\b(?:gh[pousr]_[a-z0-9]{20,}|github_pat_[a-z0-9_]{20,}|glpat-[a-z0-9_-]{16,}",
        r"|xox[baprs]-[a-z0-9-]{16,}|(?:akia|asia)[a-z0-9]{16}|aiza[a-z0-9_-]{35}",
        r"|sk-(?:proj-|svcacct-|ant-)[a-z0-9_-]{16,}|eyj[a-z0-9_-]{8,}\.[a-z0-9_-]{8,}\.[a-z0-9_-]{8,})\b",
        r"|\b[a-z][a-z0-9+.-]*:\x2f{2}[^\s/@]+:[^\s/@]+@"
    ))
    .expect("authentication value pattern")
});

static LOGIN_ASSIGNMENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)\b(?:[a-z0-9_]*[_-])?(?:authorization|cookie|set[-_]?cookie|oauth(?:2)?[-_]?(?:access[-_]?|refresh[-_]?)?token",
        r"|(?:access|refresh|session|auth|id|bearer|login)[-_]?token|session[-_]?cookie|client[-_]?secret|password|passwd)",
        r#"[\x22']?\s*[:=][ \t]*[\x22']?[^\x22'\s,;}#][^\x22'\s,;}]{2,}"#
    ))
    .expect("login assignment pattern")
});

static SECRET_ASSIGNMENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)\b(?:[a-z0-9_]*[_-])?(?:api[-_]?key|secret[-_]?key|private[-_]?key|token|access[-_]?key)",
        r#"[\x22']?\s*[:=][ \t]*[\x22']?[^\x22'\s,;}#][^\x22'\s,;}]{2,}"#
    ))
    .expect("secret assignment pattern")
});

pub struct SecretFirewall;

impl SecretFirewall {
    pub fn inspect_path(path: &str) -> Decision {
        let path = normalized_path(path)?;
        for component in path.split('/') {
            let name = component.to_ascii_lowercase();
            match name.as_str() {
                "auth.json"
                | "oauth.json"
                | "tokens.json"
                | "login.json"
                | "session.json"
                | "sessions.json"
                | "authentication.json"
                | "accounts.json"
                | ".netrc"
                | "_netrc"
                | ".npmrc"
                | ".pypirc"
                | ".git-credentials"
                | ".gitcookies" => {
                    return Err(DeniedCategory::PlatformLogin);
                }
                "cookies"
                | "cookies.sqlite"
                | "cookies.json"
                | "login data"
                | "login data for account"
                | "local state"
                | "safestorage"
                | "safe storage"
                | "keychain"
                | "keychains"
                | "key4.db"
                | "logins.json"
                | "web data"
                | "credential manager"
                | "credentials"
                | "credentials.db"
                | "credentials.json"
                | "credentials.xml"
                | ".aws"
                | ".azure"
                | "gcloud"
                | ".kube"
                | ".docker"
                | "local storage"
                | "session storage"
                | "indexeddb"
                | "leveldb" => {
                    return Err(DeniedCategory::CredentialStore);
                }
                ".ssh" | ".gnupg" | "id_rsa" | "id_dsa" | "id_ecdsa" | "id_ed25519"
                | "identity" => return Err(DeniedCategory::PrivateKey),
                _ => {}
            }
            if [".key", ".pem", ".p12", ".pfx", ".keychain", ".keychain-db"]
                .iter()
                .any(|suffix| name.ends_with(suffix))
            {
                return Err(DeniedCategory::PrivateKey);
            }
            if name.starts_with("cookies-")
                || name.starts_with("login data-")
                || name.starts_with("credentials.db-")
                || name.starts_with("cookies.sqlite-")
            {
                return Err(DeniedCategory::CredentialStore);
            }
            if name == ".env" || name.starts_with(".env.") || name.ends_with(".env") {
                return Err(DeniedCategory::EnvironmentSecrets);
            }
        }
        Ok(())
    }

    pub fn inspect_table(table: &str) -> Decision {
        let name = source_name(table)?;
        for segment in name.split('.') {
            let parts: Vec<_> = segment.split(['_', '-', ' ']).collect();
            let compact = compact_name(segment);
            if parts.iter().any(|part| {
                matches!(
                    *part,
                    "credential"
                        | "credentials"
                        | "cookie"
                        | "cookies"
                        | "auth"
                        | "oauth"
                        | "token"
                        | "tokens"
                        | "logins"
                        | "passwords"
                        | "secrets"
                )
            }) || compact.ends_with("credentials")
                || matches!(
                    compact.as_str(),
                    "authsessions" | "apikeys" | "privatekeys" | "refreshtokens" | "accesstokens"
                )
            {
                return Err(DeniedCategory::CredentialStore);
            }
        }
        Ok(())
    }

    pub fn inspect_field(field: &str) -> Decision {
        let name = source_name(field)?;
        inspect_project_field(&name)?;
        let compact = compact_name(&name);
        if ["apikey", "secretkey", "accesskey", "secret", "token"]
            .iter()
            .any(|term| compact.ends_with(term))
        {
            return Err(DeniedCategory::AuthenticationToken);
        }
        Ok(())
    }

    pub fn inspect_text(bytes: &[u8]) -> Decision {
        let text = inspect_payload(bytes)?;
        if SECRET_ASSIGNMENT.is_match(text) {
            return Err(DeniedCategory::AuthenticationToken);
        }
        Ok(())
    }

    pub fn inspect_project_field(field: &str) -> Decision {
        inspect_project_field(&source_name(field)?)
    }

    pub fn inspect_project_secret(field: &str, bytes: &[u8]) -> Decision {
        Self::inspect_project_field(field)?;
        let text = inspect_payload(bytes)?;
        let content = text.trim();
        if content.is_empty() || content.starts_with(['{', '[']) || text.contains(['\r', '\n']) {
            return Err(DeniedCategory::UnknownBlob);
        }
        Ok(())
    }
}

#[derive(Default)]
pub struct ApprovedSources {
    text_paths: BTreeSet<String>,
    table_fields: BTreeMap<String, BTreeSet<String>>,
}

impl ApprovedSources {
    pub fn approve_text_path(&mut self, path: &str) -> Decision {
        SecretFirewall::inspect_path(path)?;
        self.text_paths.insert(normalized_path(path)?);
        Ok(())
    }

    pub fn approve_table_field(&mut self, table: &str, field: &str) -> Decision {
        SecretFirewall::inspect_table(table)?;
        SecretFirewall::inspect_field(field)?;
        self.table_fields
            .entry(source_name(table)?)
            .or_default()
            .insert(source_name(field)?);
        Ok(())
    }

    pub fn inspect_text_file(&self, path: &str, content: &[u8]) -> Decision {
        SecretFirewall::inspect_path(path)?;
        if !self.text_paths.contains(&normalized_path(path)?) {
            return Err(DeniedCategory::UnapprovedSource);
        }
        SecretFirewall::inspect_text(content)
    }

    pub fn inspect_text_field(&self, table: &str, field: &str, content: &[u8]) -> Decision {
        SecretFirewall::inspect_table(table)?;
        SecretFirewall::inspect_field(field)?;
        let fields = self.table_fields.get(&source_name(table)?);
        if !fields.is_some_and(|fields| fields.contains(&field.to_ascii_lowercase())) {
            return Err(DeniedCategory::UnapprovedSource);
        }
        SecretFirewall::inspect_text(content)
    }
}

fn normalized_path(path: &str) -> Result<String, DeniedCategory> {
    if path.is_empty() || path.len() > 4096 || path.contains(':') {
        return Err(DeniedCategory::InvalidPath);
    }
    if path.split(['/', '\\']).any(|part| {
        part.is_empty()
            || matches!(part, "." | "..")
            || part.ends_with([' ', '.'])
            || part.chars().any(char::is_control)
    }) {
        return Err(DeniedCategory::InvalidPath);
    }
    Ok(path.replace('\\', "/"))
}

fn source_name(name: &str) -> Result<String, DeniedCategory> {
    if name.is_empty()
        || name.len() > 255
        || name.trim() != name
        || name.chars().any(char::is_control)
    {
        return Err(DeniedCategory::UnapprovedSource);
    }
    Ok(name.to_ascii_lowercase())
}

fn compact_name(name: &str) -> String {
    name.chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .collect()
}

fn inspect_project_field(name: &str) -> Decision {
    let compact = compact_name(name);
    if compact.is_empty() {
        return Err(DeniedCategory::UnapprovedSource);
    }
    if [
        "credential",
        "oauth",
        "sessioncookie",
        "sessiontoken",
        "authorization",
        "accesstoken",
        "refreshtoken",
        "bearertoken",
        "authtoken",
        "logintoken",
        "clientsecret",
        "privatekey",
        "password",
        "passwd",
        "cookie",
        "platformlogin",
        "platformtoken",
        "platformkey",
        "login",
        "devicekey",
    ]
    .iter()
    .any(|term| compact.contains(term))
        || [
            "aws",
            "azure",
            "gcp",
            "googlecloud",
            "gcloud",
            "openai",
            "anthropic",
            "gemini",
            "github",
            "gitlab",
            "huggingface",
            "slack",
            "cloudflare",
            "kubernetes",
        ]
        .iter()
        .any(|vendor| {
            compact.contains(vendor)
                && ["secret", "token", "key", "auth", "credential"]
                    .iter()
                    .any(|term| compact.contains(term))
        })
    {
        return Err(DeniedCategory::PlatformLogin);
    }
    Ok(())
}

fn inspect_payload(bytes: &[u8]) -> Result<&str, DeniedCategory> {
    let text = std::str::from_utf8(bytes).map_err(|_| DeniedCategory::UnknownBlob)?;
    if text
        .chars()
        .any(|character| character.is_control() && !matches!(character, '\t' | '\r' | '\n'))
    {
        return Err(DeniedCategory::UnknownBlob);
    }
    if PRIVATE_KEY.is_match(text) {
        return Err(DeniedCategory::PrivateKey);
    }
    if AUTHENTICATION_VALUE.is_match(text) || LOGIN_ASSIGNMENT.is_match(text) {
        return Err(DeniedCategory::AuthenticationToken);
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn denied_paths_and_tables_cannot_be_approved() {
        let mut sources = ApprovedSources::default();
        for path in [
            "Auth.JSON",
            "profile/network/Cookies",
            "profile/Login Data",
            "Local State",
            "SafeStorage",
            "vault/server.Key",
            "vault/certificate.pem",
            "package/.env",
            "package/.env.local",
            "keys\\.ssh\\config",
            "profile/Cookies-wal",
        ] {
            assert!(SecretFirewall::inspect_path(path).is_err(), "{path}");
            assert!(sources.approve_text_path(path).is_err(), "{path}");
        }
        for path in [
            "/workspace/note",
            "docs/../note",
            "C:\\note",
            "profile/Cookies.",
            "docs/file:stream",
        ] {
            assert_eq!(
                SecretFirewall::inspect_path(path),
                Err(DeniedCategory::InvalidPath)
            );
        }
        assert_eq!(
            sources.approve_table_field("platform_credentials", "value"),
            Err(DeniedCategory::CredentialStore)
        );
        assert_eq!(
            sources.approve_table_field("chat_event", "internal_auth_token"),
            Err(DeniedCategory::PlatformLogin)
        );
    }

    #[test]
    fn allowed_sources_are_explicit_and_still_scanned() {
        let mut sources = ApprovedSources::default();
        assert_eq!(
            sources.inspect_text_file("docs/note.txt", b"summary"),
            Err(DeniedCategory::UnapprovedSource)
        );
        sources.approve_text_path("docs/note.txt").unwrap();
        sources.approve_table_field("chat_event", "body").unwrap();
        assert!(
            sources
                .inspect_text_file("docs\\note.txt", b"summary")
                .is_ok()
        );
        assert!(
            sources
                .inspect_text_field("CHAT_EVENT", "BODY", b"summary")
                .is_ok()
        );
        assert_eq!(
            sources.inspect_text_file("docs/NOTE.txt", b"summary"),
            Err(DeniedCategory::UnapprovedSource)
        );
        assert_eq!(
            sources.inspect_text_file("docs/note.txt", b"\xff\x00"),
            Err(DeniedCategory::UnknownBlob)
        );
        assert_eq!(
            sources.inspect_text_field(
                "chat_event",
                "body",
                b"Authorization: Bearer invented-long-example"
            ),
            Err(DeniedCategory::AuthenticationToken)
        );
        assert_eq!(
            sources.inspect_text_field("chat_event", "extra", b"summary"),
            Err(DeniedCategory::UnapprovedSource)
        );
    }

    #[test]
    fn ordinary_and_independent_channels_apply_hard_denials() {
        assert_eq!(
            SecretFirewall::inspect_text(b"-----BEGIN OPENSSH PRIVATE KEY-----"),
            Err(DeniedCategory::PrivateKey)
        );
        let example_pat = [b"ghp_".as_slice(), b"synthetic".repeat(4).as_slice()].concat();
        assert_eq!(
            SecretFirewall::inspect_text(&example_pat),
            Err(DeniedCategory::AuthenticationToken)
        );
        assert_eq!(
            SecretFirewall::inspect_text(b"PROJECT_KEY_API_TOKEN=synthetic-only"),
            Err(DeniedCategory::AuthenticationToken)
        );
        assert_eq!(
            SecretFirewall::inspect_project_secret("OPENAI_API_KEY", b"synthetic-only"),
            Err(DeniedCategory::PlatformLogin)
        );
        assert_eq!(
            SecretFirewall::inspect_project_secret("PROJECT_SERVICE_KEY", &example_pat),
            Err(DeniedCategory::AuthenticationToken)
        );
        assert!(
            SecretFirewall::inspect_project_secret("PROJECT_SERVICE_KEY", b"synthetic-only")
                .is_ok()
        );
        assert_eq!(
            DeniedCategory::AuthenticationToken.to_string(),
            "authentication_token"
        );
    }
}
