//! Swift `String` and `Double` behavior the runtime code relies on.

use perry_core::json::swift_double;

/// Swift `==` on strings: canonical equivalence.
pub fn same_text(a: &str, b: &str) -> bool {
    perry_core::text::canonically_equal(a, b)
}

/// Swift's `"\(double)"`: shortest round-trip digits, `.0` on whole numbers, exponent outside 1e-4...2^53.
pub fn double_description(value: f64) -> String {
    if value.is_nan() {
        return "nan".into();
    }
    if value.is_infinite() {
        return if value < 0.0 { "-inf".into() } else { "inf".into() };
    }
    let text = swift_double(value);
    if text.contains(['.', 'e']) { text } else { format!("{text}.0") }
}

/// Swift's `"\(string)"` inside a value's description: quoted, with Swift escapes.
pub fn debug_string(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\0' => out.push_str("\\0"),
            c if c.is_control() => out.push_str(&format!("\\u{{{:x}}}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Swift's `Int(text)`: an optional sign, then one or more ASCII digits, within 64 bits.
pub fn parse_swift_int(text: &str) -> Option<i64> {
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.strip_prefix('+').unwrap_or(text).parse().ok()
}
