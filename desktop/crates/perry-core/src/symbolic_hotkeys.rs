use perry_platform::SymbolicHotkey;
use serde_json::{Map, Value};

/// An `NSNumber` read `as? Int`: integers, integral floats and booleans.
fn as_int(value: &Value) -> Option<i64> {
    match value {
        Value::Bool(flag) => Some(i64::from(*flag)),
        Value::Number(number) => number
            .as_i64()
            .or_else(|| number.as_f64().filter(|double| double.fract() == 0.0).map(|double| double as i64)),
        _ => None,
    }
}

/// Reads the enabled entries of a `com.apple.symbolichotkeys` property list.
pub fn entries(plist: &Map<String, Value>) -> Vec<SymbolicHotkey> {
    let Some(Value::Object(hotkeys)) = plist.get("AppleSymbolicHotKeys") else {
        return Vec::new();
    };
    hotkeys
        .values()
        .filter_map(|raw| {
            let entry = raw.as_object()?;
            as_int(entry.get("enabled")?).filter(|enabled| *enabled != 0)?;
            let parameters: Vec<i64> = entry
                .get("value")?
                .as_object()?
                .get("parameters")?
                .as_array()?
                .iter()
                .map(as_int)
                .collect::<Option<_>>()?;
            (parameters.len() >= 3).then(|| SymbolicHotkey { key_code: parameters[1], modifiers: parameters[2] })
        })
        .collect()
}

pub fn conflicts(key_code: i64, modifiers: i64, entries: &[SymbolicHotkey]) -> bool {
    entries.iter().any(|entry| entry.key_code == key_code && entry.modifiers == modifiers)
}
