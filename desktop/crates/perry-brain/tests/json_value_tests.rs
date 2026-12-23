mod common;

use common::{obj, s};
use perry_brain::json_value::JsonValue;

#[test]
fn test_round_trip() {
    let value = obj([
        ("s", s("x")),
        ("n", JsonValue::Number(1.5)),
        ("b", JsonValue::Bool(true)),
        ("z", JsonValue::Null),
        ("a", JsonValue::Array(vec![JsonValue::Number(1.0), JsonValue::Number(2.0)])),
        ("o", obj([("k", s("v"))])),
    ]);
    let decoded = JsonValue::parse(&value.data()).unwrap();
    assert_eq!(value, decoded);
}

#[test]
fn test_sorted_keys() {
    let data = obj([("b", JsonValue::Number(1.0)), ("a", JsonValue::Number(2.0))]).data();
    assert_eq!(String::from_utf8(data).unwrap(), r#"{"a":2,"b":1}"#);
}

#[test]
fn test_number_vs_bool() {
    let parsed = JsonValue::parse(br#"{"t":true,"n":1}"#).unwrap();
    assert_eq!(parsed.get("t"), Some(&JsonValue::Bool(true)));
    assert_eq!(parsed.get("n"), Some(&JsonValue::Number(1.0)));
    assert_ne!(parsed.get("n"), Some(&JsonValue::Bool(true)));
}

#[test]
fn test_fragment_string() {
    let parsed = JsonValue::parse(br#""hi""#).unwrap();
    assert_eq!(parsed, s("hi"));
}
