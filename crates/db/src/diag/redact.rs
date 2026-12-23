//! Redaction (PLAN §9C): the Deepgram key, the database key and any token never reach the
//! log. Runs before an event is stored and again at export.
//!
//! What goes:
//! - every secret the app registered at runtime ([`register_secret`]: the DB key's hex, the
//!   Deepgram key once entered);
//! - the value after `key=`, `token:`, `"api_key": "…"`, `password=`, `secret=` and the like;
//! - the credential after `Token ` / `Bearer ` / `Basic ` (HTTP authorization);
//! - any run of 32+ letters and digits that mixes both (keys, tokens), except the published
//!   SHA-256 of a catalog model, which the log is meant to show.

use std::sync::RwLock;

use serde_json::Value;

const MASK: &str = "[redacted]";

static SECRETS: RwLock<Vec<String>> = RwLock::new(Vec::new());

/// Remembers a secret so it is masked wherever it shows up. Short strings are ignored.
pub fn register_secret(s: &str) {
    let s = s.trim();
    if s.len() < 8 {
        return;
    }
    if let Ok(mut v) = SECRETS.write() {
        if !v.iter().any(|x| x == s) {
            v.push(s.to_string());
        }
    }
}

const KEY_WORDS: &[&str] = &[
    "api_key", "apikey", "api-key", "access_token", "refresh_token", "token", "secret", "password", "passwd", "key", "dg_key",
    "deepgram_key", "authorization",
];
const AUTH_WORDS: &[&str] = &["token", "bearer", "basic"];

fn is_tok(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | '+' | '=')
}

fn allowed(run: &str) -> bool {
    budget_ai::models::CATALOG.iter().any(|e| e.sha256.eq_ignore_ascii_case(run))
}

pub fn redact(s: &str) -> String {
    let mut out = s.to_string();
    if let Ok(v) = SECRETS.read() {
        for sec in v.iter() {
            if out.contains(sec.as_str()) {
                out = out.replace(sec.as_str(), MASK);
            }
        }
    }
    let out = mask_pairs(&out);
    let out = mask_auth(&out);
    mask_runs(&out)
}

/// `word` + optional quote + `=` or `:` + optional quote/space + value.
fn mask_pairs(s: &str) -> String {
    let lower = s.to_ascii_lowercase();
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        let mut matched = None;
        let at_word_start = i == 0 || !(b[i - 1] as char).is_ascii_alphanumeric() && b[i - 1] != b'_';
        if at_word_start {
            for w in KEY_WORDS {
                if lower[i..].starts_with(w) {
                    let mut j = i + w.len();
                    // Allow `"key"`, then spaces, then = or :, then quotes/spaces.
                    if j < s.len() && matches!(b[j], b'"' | b'\'') {
                        j += 1;
                    }
                    while j < s.len() && b[j] == b' ' {
                        j += 1;
                    }
                    if j < s.len() && matches!(b[j], b'=' | b':') {
                        j += 1;
                        while j < s.len() && matches!(b[j], b' ' | b'"' | b'\'') {
                            j += 1;
                        }
                        let start = j;
                        while j < s.len() && s[j..].chars().next().is_some_and(is_tok) {
                            j += s[j..].chars().next().map(char::len_utf8).unwrap_or(1);
                        }
                        // "Authorization: Token abc…" is left to the auth rule.
                        if j > start && !AUTH_WORDS.contains(&lower[start..j].as_ref()) {
                            matched = Some((start, j));
                        }
                    }
                    break;
                }
            }
        }
        match matched {
            Some((start, end)) => {
                out.push_str(&s[i..start]);
                out.push_str(MASK);
                i = end;
            }
            None => {
                let c = s[i..].chars().next().unwrap_or(' ');
                out.push(c);
                i += c.len_utf8();
            }
        }
    }
    out
}

/// `Token abc…`, `Bearer abc…`, `Basic abc…`: the credential after the scheme.
fn mask_auth(s: &str) -> String {
    let lower = s.to_ascii_lowercase();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        let mut hit = None;
        let start_ok = i == 0 || !s.as_bytes()[i - 1].is_ascii_alphanumeric();
        if start_ok {
            for w in AUTH_WORDS {
                if lower[i..].starts_with(w) && lower[i + w.len()..].starts_with(' ') {
                    let v0 = i + w.len() + 1;
                    let mut j = v0;
                    while j < s.len() && s[j..].chars().next().is_some_and(is_tok) {
                        j += 1;
                    }
                    // Long enough to be a credential, not a word ("token limit").
                    if j - v0 >= 16 {
                        hit = Some((v0, j));
                    }
                    break;
                }
            }
        }
        match hit {
            Some((v0, j)) => {
                out.push_str(&s[i..v0]);
                out.push_str(MASK);
                i = j;
            }
            None => {
                let c = s[i..].chars().next().unwrap_or(' ');
                out.push(c);
                i += c.len_utf8();
            }
        }
    }
    out
}

/// Runs of 32+ ASCII letters/digits (with `_`/`-`) that have both letters and digits.
fn mask_runs(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut run = String::new();
    let flush = |run: &mut String, out: &mut String| {
        let letters = run.chars().any(|c| c.is_ascii_alphabetic());
        let digits = run.chars().any(|c| c.is_ascii_digit());
        if run.len() >= 32 && letters && digits && !allowed(run) {
            out.push_str(MASK);
        } else {
            out.push_str(run);
        }
        run.clear();
    };
    for c in s.chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
            run.push(c);
        } else {
            flush(&mut run, &mut out);
            out.push(c);
        }
    }
    flush(&mut run, &mut out);
    out
}

/// Redacts every string in a JSON value, and masks the value of any key that names a secret.
pub fn redact_value(v: &Value) -> Value {
    match v {
        Value::String(s) => Value::String(redact(s)),
        Value::Array(a) => Value::Array(a.iter().map(redact_value).collect()),
        Value::Object(m) => Value::Object(
            m.iter()
                .map(|(k, v)| {
                    let kl = k.to_ascii_lowercase();
                    // Not plain "key" (a model's catalog key is fine to log).
                    let secret = (kl != "key" && KEY_WORDS.contains(&kl.as_str()))
                        || kl.ends_with("api_key")
                        || kl.ends_with("_token")
                        || kl.contains("password")
                        || kl.contains("secret")
                        || kl == "db_key";
                    let v = if secret && !v.is_null() { Value::String(MASK.into()) } else { redact_value(v) };
                    (k.clone(), v)
                })
                .collect(),
        ),
        other => other.clone(),
    }
}
