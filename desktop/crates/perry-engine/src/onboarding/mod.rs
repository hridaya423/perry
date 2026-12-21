pub mod coordinator;
pub mod director;
pub mod interview;
pub mod listener;
pub mod memory;

use std::rc::Rc;

use futures::future::LocalBoxFuture;

pub type Say = Rc<dyn Fn(&str) -> LocalBoxFuture<'static, ()>>;
pub type SaveField = Rc<dyn Fn(&str, &str)>;
pub type ReadField = Rc<dyn Fn(&str) -> Option<String>>;
pub type StartConversation = Rc<dyn Fn(&str, perry_contract::state::home::ComposerMode)>;
/// One installed app: its name and the Start menu shortcut or desktop entry that starts it.
pub struct InstalledApp {
    pub name: String,
    pub entry: std::path::PathBuf,
}

/// The installed apps, from the Start menu's shortcuts on Windows and the desktop entries on Linux.
pub fn installed_apps() -> Vec<InstalledApp> {
    let mut folders: Vec<std::path::PathBuf> = Vec::new();
    if cfg!(windows) {
        for root in ["ProgramData", "APPDATA"] {
            if let Some(base) = std::env::var_os(root) {
                folders.push(
                    std::path::Path::new(&base).join("Microsoft").join("Windows").join("Start Menu").join("Programs"),
                );
            }
        }
    } else {
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_default();
        folders.extend(
            ["/usr/share/applications", "/usr/local/share/applications", "/var/lib/flatpak/exports/share/applications"]
                .map(std::path::PathBuf::from),
        );
        folders.push(home.join(".local/share/applications"));
    }
    let mut apps = Vec::new();
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else { continue };
        for path in entries.flatten().map(|entry| entry.path()) {
            let name = match path.extension().and_then(|extension| extension.to_str()) {
                _ if path.is_dir() && cfg!(windows) => {
                    folders.push(path);
                    continue;
                }
                Some("lnk") => path.file_stem().map(|stem| stem.to_string_lossy().into_owned()),
                Some("desktop") => std::fs::read_to_string(&path)
                    .ok()
                    .and_then(|text| text.lines().find_map(|line| line.strip_prefix("Name=").map(str::to_owned))),
                _ => None,
            };
            if let Some(name) = name {
                apps.push(InstalledApp { name, entry: path });
            }
        }
    }
    apps
}

/// `FirstGoal.installedApps()`: the names of installed apps, sorted, without repeats.
pub fn installed_app_names() -> Vec<String> {
    let mut names: Vec<String> = installed_apps().into_iter().map(|app| app.name).collect();
    names.sort();
    names.dedup();
    names
}

pub type SaveNotes = Rc<dyn Fn(&[perry_brain::prompt::memory_extraction::LearnedFact])>;

/// Where this module deliberately differs from the Mac app, by Swift line.
pub const DIVERGENCES: &[(&str, &str)] = &[
    (
        "App/Onboarding/InterviewModel.swift:323",
        "Unchanged behavior, changed test: an interview that learned nothing ends at Done, never an empty summary. `OnboardingDirectorTests.testSkippingTheInterviewBeatStopsAnImportInProgress` expected `.summary`; the port asserts Done and that the import was cancelled (owner decision 9).",
    ),
    (
        "App/Onboarding/InterviewListener.swift:44",
        "The end-of-turn detector runs on the audio capture clock, which starts at zero, instead of system uptime; partial transcripts are stamped with the latest level time.",
    ),
    (
        "App/Onboarding/InterviewMemory.swift:21",
        "The import run gets no target app: the shell passes the default browser's name only, since Windows and Linux have no bundle identifier to aim the worker at.",
    ),
    (
        "App/Onboarding/FirstGoalBeat.swift:153",
        "A short no to the saved goal returns `FirstGoalHeard::ClearSaved` for the shell to empty its field, instead of the view clearing its own state.",
    ),
];
