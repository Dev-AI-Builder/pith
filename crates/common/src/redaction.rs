use std::fmt;

/// Prefix for all Pith API keys.
pub const API_KEY_PREFIX: &str = "pith_live_";

/// Wrapper that prevents accidental printing of secrets via `Debug` or `Display`.
#[derive(Clone, PartialEq, Eq)]
pub struct Redacted<T>(T);

impl<T> Redacted<T> {
    pub fn new(value: T) -> Self {
        Self(value)
    }

    /// Explicitly borrows the inner secret value. Call sites must never log it.
    pub fn expose(&self) -> &T {
        &self.0
    }
}

impl<T> fmt::Debug for Redacted<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

impl<T> fmt::Display for Redacted<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

/// Scrubs Pith API keys and Bearer authorization tokens from log or error strings.
pub fn scrub_secrets(input: &str) -> String {
    let after_keys = redact_after_marker(input, API_KEY_PREFIX, "pith_live_[REDACTED]", |c| {
        c.is_ascii_alphanumeric() || c == '_' || c == '-'
    });
    let after_bearer_upper =
        redact_after_marker(&after_keys, "Bearer ", "Bearer [REDACTED]", |c| {
            !c.is_whitespace() && c != '"' && c != '\'' && c != ',' && c != ';'
        });
    redact_after_marker(&after_bearer_upper, "bearer ", "bearer [REDACTED]", |c| {
        !c.is_whitespace() && c != '"' && c != '\'' && c != ',' && c != ';'
    })
}

fn redact_after_marker<F>(input: &str, marker: &str, replacement: &str, is_token_char: F) -> String
where
    F: Fn(char) -> bool,
{
    let mut out = String::with_capacity(input.len());
    let mut remaining = input;

    while let Some(idx) = remaining.find(marker) {
        out.push_str(&remaining[..idx]);
        let after_marker = &remaining[idx + marker.len()..];
        let token_len = after_marker
            .char_indices()
            .find(|(_, c)| !is_token_char(*c))
            .map_or(after_marker.len(), |(pos, _)| pos);

        if token_len == 0 {
            out.push_str(marker);
            remaining = after_marker;
        } else {
            out.push_str(replacement);
            remaining = &after_marker[token_len..];
        }
    }

    out.push_str(remaining);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacted_hides_value_in_debug_and_display() {
        let secret = Redacted::new("pith_live_supersecret");
        assert_eq!(format!("{secret}"), "[REDACTED]");
        assert_eq!(format!("{secret:?}"), "[REDACTED]");
        assert_eq!(*secret.expose(), "pith_live_supersecret");
    }

    #[test]
    fn scrub_secrets_redacts_keys_and_bearer_tokens() {
        let raw = "auth failed for pith_live_9876543210_xyz header=\"Bearer eyJhbGciOiJIUzI1NiJ9\"";
        let scrubbed = scrub_secrets(raw);
        assert!(!scrubbed.contains("9876543210_xyz"));
        assert!(!scrubbed.contains("eyJhbGciOiJIUzI1NiJ9"));
        assert!(scrubbed.contains("pith_live_[REDACTED]"));
        assert!(scrubbed.contains("Bearer [REDACTED]"));
    }

    #[test]
    fn scrub_secrets_leaves_plain_text_untouched() {
        let raw = "server bound to 127.0.0.1:1234";
        assert_eq!(scrub_secrets(raw), raw);
    }
}
