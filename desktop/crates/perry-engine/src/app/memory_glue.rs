use perry_brain::perrys::memory_files::MemoryFiles;
use perry_brain::prompt::memory_extraction::MemoryExtraction;
use perry_contract::event::ShellEvent;
use perry_contract::state::SliceId;
use perry_contract::state::home::MemoryRow;
use perry_contract::state::settings::{MemoryCategoryRow, MemoryPage, ProfileFieldRow};
use perry_core::date::Date;
use perry_guide::memory_store::{Category, MemoryRecord};

use super::Engine;
use crate::settings::SettingsActions;

pub const PROFILE_FIELDS: [&str; 5] = ["Name", "Work", "Apps", "Learning goal", "Answer style"];
const ERASE_FAILED: &str = "I couldn’t erase my memory. Try again, or use Erase all Perry data in Privacy.";
const IMPORT_FAILED: &str = "I couldn’t read those notes. Check the brain in Brain settings, then try again.";

pub fn category_title(category: Category) -> &'static str {
    match category {
        Category::AboutYou => "About you",
        Category::AppWorkflow => "App workflows",
        Category::Preference => "Preferences",
        Category::PastSession => "Past conversations",
    }
}

fn standing(record: &MemoryRecord) -> bool {
    record.category == Category::AboutYou && record.expires_at.is_none()
}

fn relative(seconds: f64) -> String {
    let plural = |count: i64, unit: &str| format!("{count} {unit}{} ago", if count == 1 { "" } else { "s" });
    let minutes = (seconds / 60.0).floor() as i64;
    let hours = minutes / 60;
    let days = hours / 24;
    match () {
        _ if minutes < 1 => "now".into(),
        _ if hours < 1 => plural(minutes, "minute"),
        _ if days < 1 => plural(hours, "hour"),
        _ if days == 1 => "yesterday".into(),
        _ if days < 7 => plural(days, "day"),
        _ if days < 30 => plural(days / 7, "week"),
        _ if days < 365 => plural(days / 30, "month"),
        _ => plural(days / 365, "year"),
    }
}

pub fn record_note(record: &MemoryRecord, now: Date) -> String {
    let when = match record.expires_at {
        Some(until) => {
            let local = chrono::DateTime::from_timestamp(until.unix() as i64, 0)
                .map(|date| date.with_timezone(&chrono::Local).format("%b %-d").to_string())
                .unwrap_or_default();
            format!("Until {local}")
        }
        None => relative((now.unix() - record.created_at.unix()).max(0.0)),
    };
    format!("{} · {when}", category_title(record.category))
}

fn row(record: &MemoryRecord) -> MemoryRow {
    MemoryRow {
        id: record.id,
        category: record.category.raw_value().to_owned(),
        app_bundle_id: record.app_bundle_id.clone(),
        summary: record.summary.clone(),
        created_at: record.created_at.unix(),
        subject: record.subject.clone(),
        expires_at: record.expires_at.map(Date::unix),
    }
}

impl Engine {
    fn settings_actions(&self) -> SettingsActions {
        let maintenance = self.weak();
        SettingsActions {
            defaults: self.inner.platform.defaults.clone(),
            memory: self.core_ref().memory.clone(),
            storage_directory: self.inner.config.support_directory.clone(),
            erasure_in_progress: Box::new(move || {
                Self::upgrade(&maintenance).is_some_and(|this| this.maintenance().is_erasure_in_progress())
            }),
            notch_eyes_changed: Box::new(|_| {}),
        }
    }

    fn memory_files(&self) -> Option<MemoryFiles> {
        self.inner.config.support_directory.as_ref().map(|directory| MemoryFiles::new(directory.join("memory")))
    }

    pub(super) fn write_memory_page(&self) {
        let actions = self.settings_actions();
        let configuration = actions.memory.current_configuration();
        let mut records = actions.memories();
        records.sort_by_key(|record| !standing(record));
        let now = Date::now();
        let files = self.memory_files();
        let brain = &self.core_ref().brain;
        let can_import = brain.has_saved_choice() || brain.on_device_route_available();
        self.inner.store.write(SliceId::Settings, |app| {
            let page = &mut app.settings.memory;
            page.enabled = configuration.enabled;
            page.categories = Category::ALL
                .into_iter()
                .map(|category| MemoryCategoryRow {
                    category: category.raw_value().to_owned(),
                    title: category_title(category).to_owned(),
                    enabled: configuration.category_toggles.get(&category).copied().unwrap_or(true),
                })
                .collect();
            page.record_notes = records.iter().map(|record| record_note(record, now)).collect();
            page.records = records.iter().map(row).collect();
            page.profile = PROFILE_FIELDS
                .iter()
                .map(|field| ProfileFieldRow {
                    field: (*field).to_owned(),
                    value: files.as_ref().and_then(|files| files.profile_field(field)).unwrap_or_default(),
                })
                .collect();
            page.import_request = MemoryExtraction::IMPORT_REQUEST.to_owned();
            page.can_import = can_import;
        });
    }

    fn update_memory_page(&self, change: impl FnOnce(&mut MemoryPage)) {
        self.inner.store.write(SliceId::Settings, |app| change(&mut app.settings.memory));
    }

    fn save_profile_field(&self, field: &str, value: &str) {
        let Some(files) = self.memory_files() else { return };
        if files.profile_field(field).unwrap_or_default() == value {
            return;
        }
        if let Err(error) = files.set_profile_field(field, value) {
            self.update_memory_page(|page| page.error = Some(format!("I couldn’t save {field}. {error}")));
        }
    }

    fn import_memory_notes(&self, pasted: String) {
        if pasted.trim().is_empty() || self.inner.store.read(|app| app.settings.memory.importing) {
            return;
        }
        self.update_memory_page(|page| {
            page.importing = true;
            page.import_result = None;
        });
        let brain = self.core_ref().brain.clone();
        let weak = self.weak();
        tokio::task::spawn_local(async move {
            let reply = brain.complete_on_device(&MemoryExtraction::import_prompt(&pasted)).await.ok();
            let Some(this) = Self::upgrade(&weak) else { return };
            let Some(reply) = reply else {
                this.update_memory_page(|page| {
                    page.importing = false;
                    page.error = Some(IMPORT_FAILED.into());
                });
                return;
            };
            let actions = this.settings_actions();
            let known: std::collections::HashSet<String> =
                actions.memories().iter().map(|record| record.summary.to_lowercase()).collect();
            let facts: Vec<_> = MemoryExtraction::decode_import(&reply)
                .into_iter()
                .filter(|fact| !known.contains(&fact.text.to_lowercase()))
                .collect();
            if !facts.is_empty() {
                actions.set_memory_enabled(true);
                for fact in &facts {
                    let mut record = MemoryRecord::new(Category::AboutYou, fact.text.clone());
                    record.subject = Some(fact.subject.clone());
                    actions.memory.remember(record);
                }
            }
            let result = match facts.len() {
                0 => "No new facts about you in that answer.".to_owned(),
                1 => "Added 1 note.".to_owned(),
                count => format!("Added {count} notes."),
            };
            this.update_memory_page(|page| {
                page.importing = false;
                page.import_result = Some(result);
            });
            this.write_memory_page();
        });
    }

    pub(super) fn route_memory(&self, event: &ShellEvent) -> bool {
        let actions = self.settings_actions();
        match event {
            ShellEvent::ForgetMemory { id } => {
                actions.forget_memory(*id);
            }
            ShellEvent::SetMemoryEnabled { enabled } => actions.set_memory_enabled(*enabled),
            ShellEvent::SetMemoryCategory { category, enabled } => {
                let Some(category) = Category::from_raw(category) else { return true };
                actions.set_memory_category_enabled(category, *enabled);
            }
            ShellEvent::SetProfileField { field, value } => self.save_profile_field(field, value),
            ShellEvent::ImportMemoryNotes { text } => {
                self.import_memory_notes(text.clone());
                return true;
            }
            ShellEvent::DismissMemoryError => {
                self.update_memory_page(|page| page.error = None);
                return true;
            }
            ShellEvent::EraseMemory => {
                if !actions.erase_memory() {
                    self.update_memory_page(|page| page.error = Some(ERASE_FAILED.into()));
                }
            }
            _ => return false,
        }
        self.write_memory_page();
        true
    }
}
