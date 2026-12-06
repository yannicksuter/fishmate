//! Strips things that look like secrets from text before it leaves the machine.
//!
//! This is a safety net, not a guarantee: it catches the common shapes (API
//! tokens, passwords in assignments and flags, credentials in URLs) and long
//! random-looking strings. It errs towards redacting.

use std::sync::LazyLock;

use regex::{Captures, Regex};

const REDACTED: &str = "[redacted]";

/// Words that mark the value next to them as secret. `pwd` is left out on
/// purpose: $PWD is the working directory.
const SECRET_NAME: &str = r"[A-Za-z0-9_.\-]*(?:password|passwd|passphrase|secret|token|api[_\-]?key|access[_\-]?key|private[_\-]?key|credentials?)[A-Za-z0-9_.\-]*";

static PRIVATE_KEY_BLOCK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?-----END [A-Z ]*PRIVATE KEY-----")
        .unwrap()
});

static KNOWN_TOKENS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"sk-ant-[A-Za-z0-9_\-]{10,}",
        r"|sk-(?:proj-)?[A-Za-z0-9_\-]{20,}",
        r"|gh[pousr]_[A-Za-z0-9]{20,}",
        r"|github_pat_[A-Za-z0-9_]{20,}",
        r"|glpat-[A-Za-z0-9_\-]{20,}",
        r"|xox[abposr]-[A-Za-z0-9\-]{10,}",
        r"|\b(?:AKIA|ASIA)[0-9A-Z]{16}\b",
        r"|AIza[0-9A-Za-z_\-]{35}",
        r"|\b[rs]k_(?:live|test)_[0-9A-Za-z]{16,}",
        r"|\bnpm_[A-Za-z0-9]{36}",
        r"|pypi-[A-Za-z0-9_\-]{50,}",
        r"|\bhf_[A-Za-z0-9]{30,}",
        r"|eyJ[A-Za-z0-9_\-]{10,}\.eyJ[A-Za-z0-9_\-]{10,}\.[A-Za-z0-9_\-]{10,}",
    ))
    .unwrap()
});

/// user:password@ in URLs.
static URL_CREDENTIALS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"([a-zA-Z][a-zA-Z0-9+.\-]*://[^/\s:@]+):[^/\s@]+@").unwrap());

/// Authorization: Bearer xyz, Authorization: Basic xyz
static AUTH_HEADER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(authorization:\s*(?:bearer|basic|token)?\s*)[A-Za-z0-9._~+/\-]{8,}=*")
        .unwrap()
});

/// A bearer token outside a header. Needs 16+ characters so prose like
/// "bearer authentication" survives.
static BEARER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(\bbearer\s+)[A-Za-z0-9._~+/\-]{16,}=*").unwrap());

/// curl -u user:password. Only on curl and wget lines: `docker run -u 1000:1000` is a uid.
static CURL_USER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(\b(?:curl|wget)\b[^\n]*?\s(?:-u|--user)\s+[^\s:]+:)\S+").unwrap()
});

/// NAME=value, NAME: value, "name": "value", --password=value
static ASSIGNMENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r#"(?i)({SECRET_NAME}["']?\s*[:=]\s*)(["']?)[^\s"',;]+"#
    ))
    .unwrap()
});

/// --password value, --token value
static FLAG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)(\s--?(?:password|passwd|passphrase|secret|token|api[_\-]?key|access[_\-]?key|auth[_\-]?token|client[_\-]?secret)\s+)(["']?)[^\s"']+"#)
        .unwrap()
});

/// fish: set -gx GITHUB_TOKEN value
static FISH_SET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r#"(?i)(\bset\s+(?:-{{1,2}}[a-z]+\s+)*{SECRET_NAME}\s+)(["']?)[^\s"']+"#
    ))
    .unwrap()
});

/// Candidates for the entropy check. No `/`, so paths split into short pieces.
static LONG_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[A-Za-z0-9_\-+=]{32,}").unwrap());

pub fn redact(text: &str) -> String {
    let text = PRIVATE_KEY_BLOCK.replace_all(text, "[redacted private key]");
    let text = KNOWN_TOKENS.replace_all(&text, REDACTED);
    let text = URL_CREDENTIALS.replace_all(&text, format!("$1:{REDACTED}@"));
    let text = AUTH_HEADER.replace_all(&text, format!("${{1}}{REDACTED}"));
    let text = BEARER.replace_all(&text, format!("${{1}}{REDACTED}"));
    let text = CURL_USER.replace_all(&text, format!("${{1}}{REDACTED}"));
    let keep_quote = |caps: &Captures| format!("{}{}{REDACTED}", &caps[1], &caps[2]);
    let text = ASSIGNMENT.replace_all(&text, keep_quote);
    let text = FLAG.replace_all(&text, keep_quote);
    let text = FISH_SET.replace_all(&text, keep_quote);
    let text = LONG_WORD.replace_all(&text, |caps: &Captures| {
        let word = &caps[0];
        if looks_random(word) {
            REDACTED.to_string()
        } else {
            word.to_string()
        }
    });
    text.into_owned()
}

/// Mixed case plus digits reads as a key. Hex strings (hashes, UUIDs, commit
/// ids) are left alone because they are useful and rarely secret.
fn looks_random(word: &str) -> bool {
    let hex_only = word.chars().all(|c| c.is_ascii_hexdigit() || c == '-');
    !hex_only
        && word.chars().any(|c| c.is_ascii_uppercase())
        && word.chars().any(|c| c.is_ascii_lowercase())
        && word.chars().any(|c| c.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::redact;

    #[track_caller]
    fn hides(input: &str, secret: &str) {
        let output = redact(input);
        assert!(
            !output.contains(secret),
            "{secret:?} survived in {output:?}"
        );
        assert!(output.contains("[redacted"), "nothing marked in {output:?}");
    }

    #[track_caller]
    fn keeps(input: &str) {
        assert_eq!(redact(input), input);
    }

    #[test]
    fn known_token_formats() {
        hides(
            "curl -H 'x-api-key: sk-ant-api03-AbC123dEf456gHi789' ...",
            "AbC123dEf456",
        );
        hides(
            "gh auth login --with-token ghp_aBcDeFgHiJkLmNoPqRsTuVwXyZ0123456789",
            "aBcDeFgH",
        );
        hides(
            "aws configure set aws_access_key_id AKIAIOSFODNN7EXAMPLE",
            "IOSFODNN7",
        );
        hides(
            "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U",
            "dozjgNryP4J3",
        );
    }

    #[test]
    fn assignments_and_flags() {
        hides("export DB_PASSWORD=hunter2", "hunter2");
        hides(
            "set -gx OPENAI_API_KEY abc123secretvalue",
            "abc123secretvalue",
        );
        hides("set -x GITHUB_TOKEN 'quoted-value'", "quoted-value");
        hides("mysql --password=hunter2 -u root", "hunter2");
        hides("restic --password hunter2 backup", "hunter2");
        hides(r#"{"client_secret": "s3cr3t"}"#, "s3cr3t");
    }

    #[test]
    fn credentials_in_urls_and_headers() {
        hides("git clone https://me:hunter2@github.com/me/repo", "hunter2");
        hides("psql postgres://app:s3cret@localhost/db", "s3cret");
        hides(
            "curl -H 'Authorization: Bearer abcdefghijklmnop' api.example.com",
            "ijklmnop",
        );
        hides("curl -u admin:hunter2 https://example.com", "hunter2");
        hides(
            "http GET example.com 'Authorization: token abcdefgh12345'",
            "abcdefgh12345",
        );
        assert_eq!(
            redact("git clone https://me:hunter2@github.com/me/repo"),
            "git clone https://me:[redacted]@github.com/me/repo"
        );
    }

    #[test]
    fn long_random_strings() {
        hides("my key is Xk29fLq8ZpW3nV7bR4tY1uE6oA5sD0gHj", "Xk29fLq8");
    }

    #[test]
    fn leaves_ordinary_commands_alone() {
        keeps("du -ah ~ | sort -rh | head -20");
        keeps("git checkout 3f2a9c1e5b7d4a6f8e0c2b4d6f8a0c2e4b6d8f0a");
        keeps("podman rm c9a3e1d2-4b5f-4a6e-8c7d-9e0f1a2b3c4d");
        keeps("echo $PWD");
        keeps("cd ~/code/fishmate; find . -name '*.log' -size +100M");
        keeps("cat ~/.local/share/applications/org.kde.konsole.desktop");
        keeps("my keyboard stopped working after the update");
        keeps("how do I change my password?");
        keeps("passwd");
        keeps("explain token expiration in oauth");
        keeps("what is bearer authentication");
        keeps("docker run -u 1000:1000 alpine id");
    }
}
