use std::borrow::Cow;
use std::sync::LazyLock;

use regex::Regex;

pub const REDACTED: &str = "[redactado]";

static SECRET_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(sk-[A-Za-z0-9_-]{16,}|ghp_[A-Za-z0-9]{20,}|github_pat_\w{20,}|AKIA[0-9A-Z]{16}|xox[bp]-[\w-]{10,}",
        r"|-----BEGIN [A-Z ]*PRIVATE KEY-----|eyJ[A-Za-z0-9_-]{20,}\.[A-Za-z0-9_-]{20,}|AIza[0-9A-Za-z_-]{35})",
    ))
    .expect("valid secret pattern")
});

pub fn contains_secret(text: &str) -> bool {
    SECRET_PATTERN.is_match(text)
}

pub fn redact_secrets(text: &str) -> Cow<'_, str> {
    SECRET_PATTERN.replace_all(text, REDACTED)
}

pub fn bounded_text(text: &str, limit: usize) -> String {
    match redact_secrets(text) {
        Cow::Borrowed(text) => text[..text.floor_char_boundary(limit)].to_owned(),
        Cow::Owned(mut text) => {
            text.truncate(text.floor_char_boundary(limit));
            text
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{bounded_text, contains_secret, redact_secrets};

    fn case(text: String, secret: bool, redacted: &str) {
        assert_eq!(contains_secret(&text), secret, "{text}");
        assert_eq!(redact_secrets(&text), redacted, "{text}");
    }

    #[test]
    fn matches_python_pattern_boundaries() {
        let a = |n| "a".repeat(n);
        let upper = |n| "A".repeat(n);
        case(format!("sk-{}", a(15)), false, &format!("sk-{}", a(15)));
        case(format!("sk-{}", a(16)), true, "[redactado]");
        case(
            "clave sk-ABCDEFGHIJKLMNOP_-x fin".into(),
            true,
            "clave [redactado] fin",
        );
        case(
            format!("ghp_{}", upper(19)),
            false,
            &format!("ghp_{}", upper(19)),
        );
        case(format!("ghp_{}", upper(20)), true, "[redactado]");
        case(
            format!("github_pat_{}", a(19)),
            false,
            &format!("github_pat_{}", a(19)),
        );
        case(
            format!("github_pat_{}", "ñ".repeat(20)),
            true,
            "[redactado]",
        );
        case(
            format!("AKIA{}", upper(15)),
            false,
            &format!("AKIA{}", upper(15)),
        );
        case("AKIAABCDEFGHIJ123456".into(), true, "[redactado]");
        case(
            format!("akia{}", upper(16)),
            false,
            &format!("akia{}", upper(16)),
        );
        case(format!("xoxb-{}", a(9)), false, &format!("xoxb-{}", a(9)));
        case("xoxp-a-b_ca-b_c".into(), true, "[redactado]");
        case(format!("xoxa-{}", a(10)), false, &format!("xoxa-{}", a(10)));
        case(
            "-----BEGIN RSA PRIVATE KEY-----".into(),
            true,
            "[redactado]",
        );
        case("-----BEGIN PRIVATE KEY-----".into(), true, "[redactado]");
        case(
            "-----BEGIN PUBLIC KEY-----".into(),
            false,
            "-----BEGIN PUBLIC KEY-----",
        );
        case(
            format!("eyJ{}.{}", a(20), "b".repeat(20)),
            true,
            "[redactado]",
        );
        let short_header = format!("eyJ{}.{}", a(19), "b".repeat(20));
        case(short_header.clone(), false, &short_header);
        let short_payload = format!("eyJ{}.{}", a(20), "b".repeat(19));
        case(short_payload.clone(), false, &short_payload);
        case("texto normal".into(), false, "texto normal");
        case(String::new(), false, "");
    }

    #[test]
    fn recognizes_google_api_keys() {
        let key = format!("AIza{}-_9", "a".repeat(32));
        case(format!("clave {key} fin"), true, "clave [redactado] fin");
        for text in [&key[..key.len() - 1], &key.replacen("AIza", "aiza", 1)] {
            case(text.into(), false, text);
        }
    }

    #[test]
    fn bounds_redacted_and_plain_text_at_utf8_boundaries() {
        assert_eq!(bounded_text("sk-ABCDEFGHIJKLMNOPñ!", 12), "[redactado]");
        assert_eq!(bounded_text("sk-ABCDEFGHIJKLMNOPñ!", 13), "[redactado]ñ");
        assert_eq!(bounded_text("año", 2), "a");
    }
}
