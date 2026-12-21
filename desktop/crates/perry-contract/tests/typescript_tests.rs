use std::path::PathBuf;

fn checked_in() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../ui/src/contract.ts")
}

#[test]
fn checked_in_contract_matches_a_fresh_export() {
    let fresh = perry_contract::typescript();
    if std::env::var_os("PERRY_UPDATE_CONTRACT").is_some() {
        std::fs::write(checked_in(), &fresh).unwrap();
    }
    let saved = std::fs::read_to_string(checked_in()).unwrap().replace("\r\n", "\n");
    assert!(
        saved == fresh,
        "desktop/ui/src/contract.ts differs from the contract; if the change is intended, run PERRY_UPDATE_CONTRACT=1 cargo test -p perry-contract --test typescript_tests"
    );
}

#[test]
fn every_referenced_type_is_declared() {
    let mut text = String::new();
    let mut in_comment = false;
    for line in perry_contract::typescript().lines() {
        let mut rest = line;
        loop {
            if in_comment {
                match rest.find("*/") {
                    Some(end) => {
                        rest = &rest[end + 2..];
                        in_comment = false;
                    }
                    None => break,
                }
            } else if let Some(start) = rest.find("/**") {
                text.push_str(&rest[..start]);
                rest = &rest[start + 3..];
                in_comment = true;
            } else {
                if !rest.trim_start().starts_with("//") {
                    text.push_str(rest);
                }
                break;
            }
        }
        text.push('\n');
    }
    let declared: std::collections::BTreeSet<&str> = text
        .lines()
        .filter_map(|line| line.strip_prefix("export type "))
        .filter_map(|rest| rest.split([' ', '<']).next())
        .collect();
    let builtins = ["string", "number", "boolean", "null", "Array", "Record", "JsonValue", "Partial"];
    let mut missing = Vec::new();
    for word in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '"')) {
        if word.starts_with(|c: char| c.is_ascii_uppercase()) && !declared.contains(word) && !builtins.contains(&word) {
            missing.push(word.to_owned());
        }
    }
    missing.sort();
    missing.dedup();
    assert!(missing.is_empty(), "undeclared types: {missing:?}");
}
