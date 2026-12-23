use std::path::PathBuf;

use perry_contract::fixtures::StateFixture;
use perry_contract::state::AppState;
use perry_contract::ui::WindowKind;
use perry_core::date::Date;
use perry_engine::shell::Shell;
use perry_engine::store::Store;
use perry_platform::defaults::MemoryDefaults;
use serde_json::Value;

#[derive(Debug, Clone, Default)]
pub struct Launch {
    state: Option<StateFixture>,
    surface: Option<String>,
}

impl Launch {
    pub fn parse(arguments: &[String]) -> Self {
        let value = |flag: &str| {
            let index = arguments.iter().position(|argument| argument == flag)?;
            arguments.get(index + 1).cloned()
        };
        Self { state: StateFixture::from_arguments(arguments), surface: value("--perry-ui-fixture") }
    }

    pub fn names_state(&self) -> bool {
        self.state.is_some() || self.surface.is_some()
    }

    pub fn load(&self) -> Result<AppState, String> {
        let mut fixture = self.state.unwrap_or(StateFixture::Empty);
        let patch = match &self.surface {
            Some(name) => {
                let (path, text) = surface(name)?;
                let mut file: Value = serde_json::from_str(&text).map_err(|error| format!("{path}: {error}"))?;
                if self.state.is_none()
                    && let Some(raw) = file.get("state").and_then(Value::as_str)
                {
                    fixture = StateFixture::from_raw_value(raw).ok_or_else(|| format!("{path}: no fixture {raw}"))?;
                }
                file.get_mut("patch").map(Value::take)
            }
            None => None,
        };
        let state = perry_engine::fixtures::app_state(fixture, Date::now(), &MemoryDefaults::default());
        let Some(patch) = patch else { return Ok(state) };
        let mut value = serde_json::to_value(&state).map_err(|error| error.to_string())?;
        merge(&mut value, patch);
        serde_json::from_value(value).map_err(|error| format!("the patched state does not fit the contract: {error}"))
    }

    pub fn present(&self, store: &Store, shell: &dyn Shell) {
        let (visible, peek, activate, helper) = store.read(|state| {
            let notch = &state.notch;
            (
                notch.open || notch.peeking || notch.status_pill.is_some(),
                notch.peeking,
                notch.open && !notch.peeking,
                state.permission_guide.phase.is_some(),
            )
        });
        if visible {
            shell.show_notch(None, activate, peek);
        } else {
            shell.hide_notch();
        }
        if helper {
            shell.open_window(WindowKind::PermissionHelper);
        } else {
            shell.close_window(WindowKind::PermissionHelper);
        }
    }
}

const SURFACES: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/surfaces.rs"));

fn surface(name: &str) -> Result<(String, String), String> {
    if let Some(directory) = std::env::var_os("PERRY_UI_FIXTURES") {
        let path = PathBuf::from(directory).join(format!("{name}.json"));
        let text = std::fs::read_to_string(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        return Ok((path.display().to_string(), text));
    }
    SURFACES
        .iter()
        .find(|(surface, _)| *surface == name)
        .map(|(surface, text)| (format!("{surface}.json"), (*text).to_owned()))
        .ok_or_else(|| format!("no surface fixture {name}"))
}

fn merge(target: &mut Value, patch: Value) {
    match patch {
        Value::Object(fields) => {
            if !target.is_object() {
                *target = Value::Object(serde_json::Map::new());
            }
            if let Value::Object(object) = target {
                for (key, value) in fields {
                    if value.is_null() {
                        object.remove(&key);
                    } else {
                        merge(object.entry(key).or_insert(Value::Null), value);
                    }
                }
            }
        }
        other => *target = other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_merge_patch_replaces_values_adds_fields_and_removes_nulls() {
        let mut target = serde_json::json!({"a": {"b": 1, "c": 2}, "d": [1, 2]});
        merge(&mut target, serde_json::json!({"a": {"b": 5, "c": null, "e": true}, "d": [3]}));
        assert_eq!(target, serde_json::json!({"a": {"b": 5, "e": true}, "d": [3]}));
    }

    #[test]
    fn every_surface_fixture_is_built_in_and_fits_the_contract() {
        assert!(SURFACES.len() >= 30, "{} surface fixtures built in", SURFACES.len());
        for (name, _) in SURFACES {
            let launch = Launch { state: None, surface: Some((*name).to_owned()) };
            if let Err(error) = launch.load() {
                panic!("{name}: {error}");
            }
        }
    }
}
