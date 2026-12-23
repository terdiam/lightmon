//! Blanks out secrets before anything leaves the host.

use std::sync::LazyLock;

use regex::Regex;

const GONE: &str = "[redacted]";

static RULES: LazyLock<Vec<(Regex, &str)>> = LazyLock::new(|| {
    [
        // -----BEGIN ... PRIVATE KEY----- and all after it
        (r"(?s)-----BEGIN [A-Z ]*PRIVATE KEY-----.*", GONE),
        // scheme://user:password@host
        (r"(?i)([a-z][a-z0-9+.-]*://[^\s:/@]*):[^\s@/]+@", "$1:[redacted]@"),
        // Authorization: Bearer xxx, Basic xxx
        (r"(?i)\b(bearer|basic)\s+[a-z0-9._~+/=-]{8,}", "$1 [redacted]"),
        // password=x, "token": "x", SECRET_KEY=x
        (
            r#"(?i)([a-z0-9_.-]*(?:password|passwd|passphrase|pwd|secret|token|api[_-]?key|access[_-]?key|private[_-]?key|credential|cookie)[a-z0-9_.-]*["']?\s*[=:]\s*)("[^"]*"|'[^']*'|[^\s,;&"']+)"#,
            "$1[redacted]",
        ),
        // --api-key x; without the dash it is a sentence, like "failed password for root"
        (
            r#"(?i)((?:^|\s)-{1,2}[a-z0-9_.-]*(?:password|passwd|passphrase|pwd|secret|token|api[_-]?key|access[_-]?key|private[_-]?key|credential|cookie)[a-z0-9_.-]*\s+)("[^"]*"|'[^']*'|[^\s-][^\s]*)"#,
            "$1[redacted]",
        ),
        // mysql -pSecret
        (r"(\s-p)[^\s-][^\s]*", "$1[redacted]"),
        // JWT, AWS access key ids, GitHub and Slack tokens
        (r"\beyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]*", GONE),
        (r"\b(?:AKIA|ASIA)[A-Z0-9]{16}\b", GONE),
        (r"\b(?:gh[pousr]_|github_pat_|xox[abprs]-)[A-Za-z0-9_-]{10,}", GONE),
    ]
    .into_iter()
    .map(|(pattern, with)| (Regex::new(pattern).expect("fixed pattern"), with))
    .collect()
});

static CARD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b[3-6](?:[ -]?\d){12,18}\b").expect("fixed pattern"));

/// The check digit of payment cards, so that ids and timestamps mostly stay.
fn is_card(digits: &str) -> bool {
    let digits = digits.bytes().filter(u8::is_ascii_digit).rev();
    let sum: u32 = digits
        .enumerate()
        .map(|(i, d)| u32::from(d - b'0') * (1 + i as u32 % 2))
        .map(|d| d / 10 + d % 10)
        .sum();
    sum.is_multiple_of(10)
}

pub fn redact(text: &str) -> String {
    let card = |found: &regex::Captures| match is_card(&found[0]) {
        true => GONE.to_string(),
        false => found[0].to_string(),
    };
    let mut out = CARD.replace_all(text, card).into_owned();
    for (rule, with) in RULES.iter() {
        if let std::borrow::Cow::Owned(changed) = rule.replace_all(&out, *with) {
            out = changed;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::redact;

    #[test]
    fn secrets_are_blanked() {
        for (text, secret) in [
            ("postgres://app:hunter2@db:5432/x", "hunter2"),
            (
                "curl -H 'Authorization: Bearer abcdef123456'", // gitleaks:allow
                "abcdef123456",
            ),
            ("app --password hunter2 --port 80", "hunter2"),
            ("app --db-password=hunter2", "hunter2"),
            ("DB_PASSWORD='hunter 2' app", "hunter 2"),
            (r#"{"access_token": "hunter2", "a": 1}"#, "hunter2"),
            ("GET /cb?api_key=hunter2&x=1", "hunter2"),
            ("mysql -u root -phunter2 app", "hunter2"),
            ("jwt eyJhbGciOi.eyJzdWIi.sig-na_ture end", "eyJzdWIi"),
            ("key AKIAIOSFODNN7EXAMPLE used", "AKIAIOSFODNN7EXAMPLE"),
            ("push ghp_abcdefghijklmnopqrstuv", "ghp_abc"),
            ("card 4111 1111 1111 1111 declined", "4111 1111"),
            ("-----BEGIN RSA PRIVATE KEY----- MIIE", "MIIE"),
            ("Cookie: session=hunter2", "hunter2"),
        ] {
            let out = redact(text);
            assert!(!out.contains(secret), "{text} -> {out}");
            assert!(out.contains("[redacted]"), "{text} -> {out}");
        }
    }

    #[test]
    fn the_rest_stays() {
        for text in [
            "nginx: worker process",
            "/usr/sbin/sshd -D -p 2222",
            "GET /index.html 200 1234 1.5ms",
            "https://example.com:8443/path",
            "2026-12-22 19:01:37.123456 started pid 12345",
            "Failed password for root from 10.0.0.1 port 4022 ssh2",
            "session token expired after 1797968496000 ms",
        ] {
            assert_eq!(redact(text), text);
        }
        let out = redact("app --password hunter2 --port 80");
        assert!(out.ends_with("--port 80"), "{out}");
    }
}
