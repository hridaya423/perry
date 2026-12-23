//! `PerryErasureErasers`: one eraser per category of Perry data, over files, defaults keys and the
//! live stores.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use futures::FutureExt;
use futures::future::LocalBoxFuture;
use perry_platform::defaults::Defaults;

use crate::maintenance::erasure::{
    DataEraser, EraserResult, ErasureCategory, ErasureItem, Failures, OwnedRootSweeper, remove_item,
};
use crate::preferences::{ALL_KEYS_PREFIX, OAUTH_STATE_KEY_PREFIX, REMOTE_WRITES_KEY_PREFIX};

pub const PROVIDER_KEYCHAIN_SERVICES: [&str; 3] = ["dev.perry.integrations", "dev.perry.keys", "dev.perry.connectors"];

/// `PerryErasurePaths`.
#[derive(Debug, Clone)]
pub struct ErasurePaths {
    pub support_directory: Option<PathBuf>,
    pub task_workspace_directory: PathBuf,
    pub temporary_media_directories: Vec<PathBuf>,
    pub cache_directories: Vec<PathBuf>,
    pub cua_artifact_directories: Vec<PathBuf>,
    pub complete_erasure_roots: Vec<PathBuf>,
}

impl ErasurePaths {
    pub fn new(
        support_directory: Option<&Path>,
        home_directory: &Path,
        temporary_directory: &Path,
        caches_directory: Option<&Path>,
    ) -> Self {
        let support = |name: &str| support_directory.map(|directory| directory.join(name));
        let temporary_root = temporary_directory.join("Perry");
        let cache = caches_directory.map(|directory| directory.join("dev.perry.Perry"));
        let task_workspace_directory = home_directory.join("PerryDemo");
        Self {
            support_directory: support_directory.map(Path::to_path_buf),
            temporary_media_directories: [
                support("TempMedia"),
                support("TemporaryMedia"),
                Some(temporary_root.join("TempMedia")),
            ]
            .into_iter()
            .flatten()
            .collect(),
            cache_directories: [
                support("Caches"),
                support("CodexRuntime"),
                support("AcpAgents"),
                support("Telemetry"),
                cache.clone(),
            ]
            .into_iter()
            .flatten()
            .collect(),
            cua_artifact_directories: [
                support("AgentDesktop"),
                support("Cua"),
                support("CuaArtifacts"),
                support("CuaDriver"),
                Some(temporary_root.join("Cua")),
            ]
            .into_iter()
            .flatten()
            .collect(),
            complete_erasure_roots: [
                support_directory.map(Path::to_path_buf),
                Some(task_workspace_directory.clone()),
                Some(temporary_root),
                cache,
            ]
            .into_iter()
            .flatten()
            .collect(),
            task_workspace_directory,
        }
    }

    pub fn sweeper(&self, home: Option<PathBuf>) -> OwnedRootSweeper {
        OwnedRootSweeper::new(self.complete_erasure_roots.clone(), home)
    }

    fn in_support(&self, names: &[&str]) -> Vec<(String, PathBuf)> {
        self.support_directory
            .as_ref()
            .map(|directory| names.iter().map(|name| ((*name).to_owned(), directory.join(name))).collect())
            .unwrap_or_default()
    }
}

fn ready<T: 'static>(value: T) -> LocalBoxFuture<'static, T> {
    futures::future::ready(value).boxed_local()
}

/// `PerryFileEraser`.
pub fn file_eraser(category: ErasureCategory, targets: Vec<(String, PathBuf)>) -> DataEraser {
    let targets = Rc::new(targets);
    let listed = targets.clone();
    DataEraser {
        category,
        inventory: Rc::new(move || {
            ready(Ok(listed
                .iter()
                .filter(|(_, path)| path.exists())
                .map(|(identifier, _)| ErasureItem::new(category, identifier.clone()))
                .collect()))
        }),
        erase: Rc::new(move || {
            let mut failures = Failures::default();
            for (identifier, path) in targets.iter().filter(|(_, path)| path.exists()) {
                failures.attempt(Some(identifier), remove_item(path));
            }
            ready(failures.into_result())
        }),
    }
}

fn path_eraser(category: ErasureCategory, paths: &[PathBuf]) -> DataEraser {
    file_eraser(
        category,
        paths
            .iter()
            .enumerate()
            .map(|(index, path)| {
                let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
                (format!("path-{index}:{name}"), path.clone())
            })
            .collect(),
    )
}

fn matching_entries(directory: &Path, exact: &[&str], prefixes: &[&str]) -> EraserResult<Vec<PathBuf>> {
    if !directory.exists() {
        return Ok(Vec::new());
    }
    let mut entries: Vec<PathBuf> = std::fs::read_dir(directory)
        .map_err(|error| error.to_string())?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
            exact.contains(&name.as_str()) || prefixes.iter().any(|prefix| name.starts_with(prefix))
        })
        .collect();
    entries.sort_by_key(|path| path.file_name().map(|name| name.to_owned()));
    Ok(entries)
}

/// `PerryDirectoryEntriesEraser`.
pub fn directory_entries_eraser(
    category: ErasureCategory,
    directory: PathBuf,
    exact: &'static [&'static str],
    prefixes: &'static [&'static str],
) -> DataEraser {
    let listed = directory.clone();
    DataEraser {
        category,
        inventory: Rc::new(move || {
            ready(matching_entries(&listed, exact, prefixes).map(|paths| {
                paths
                    .iter()
                    .map(|path| ErasureItem::new(category, path.file_name().unwrap_or_default().to_string_lossy()))
                    .collect()
            }))
        }),
        erase: Rc::new(move || {
            let result = matching_entries(&directory, exact, prefixes).and_then(|paths| {
                let mut failures = Failures::default();
                for path in paths {
                    failures.attempt(Some(&path.file_name().unwrap_or_default().to_string_lossy()), remove_item(&path));
                }
                failures.into_result()
            });
            ready(result)
        }),
    }
}

pub type DefaultsKeys = Rc<dyn Fn() -> Vec<String>>;

/// The keys in a JSON defaults file, for erasing by prefix; the `Defaults` trait cannot list them.
pub fn json_defaults_keys(path: PathBuf) -> DefaultsKeys {
    Rc::new(move || {
        let Ok(data) = std::fs::read(&path) else { return Vec::new() };
        match serde_json::from_slice::<serde_json::Value>(&data) {
            Ok(serde_json::Value::Object(object)) => object.keys().cloned().collect(),
            _ => Vec::new(),
        }
    })
}

/// `PerryDefaultsEraser`.
pub fn defaults_eraser(
    category: ErasureCategory,
    defaults: Arc<dyn Defaults>,
    keys: DefaultsKeys,
    prefixes: &'static [&'static str],
    excluding: &'static [&'static str],
) -> DataEraser {
    let matching = Rc::new(move || {
        let mut matched: Vec<String> = keys()
            .into_iter()
            .filter(|key| {
                prefixes.iter().any(|prefix| key.starts_with(prefix))
                    && !excluding.iter().any(|prefix| key.starts_with(prefix))
            })
            .collect();
        matched.sort();
        matched
    });
    let listed = matching.clone();
    DataEraser {
        category,
        inventory: Rc::new(move || {
            ready(Ok(listed().into_iter().map(|key| ErasureItem::new(category, key)).collect()))
        }),
        erase: Rc::new(move || {
            for key in matching() {
                defaults.remove(&key);
            }
            ready(Ok(()))
        }),
    }
}

/// Several erasers reported as one category: every eraser runs even when one fails.
pub fn combined(category: ErasureCategory, erasers: Vec<DataEraser>) -> DataEraser {
    let erasers = Rc::new(erasers);
    let listed = erasers.clone();
    DataEraser {
        category,
        inventory: Rc::new(move || {
            let erasers = listed.clone();
            async move {
                let mut items = Vec::new();
                for eraser in erasers.iter() {
                    items.extend((eraser.inventory)().await?);
                }
                Ok(items)
            }
            .boxed_local()
        }),
        erase: Rc::new(move || {
            let erasers = erasers.clone();
            async move {
                let mut failures = Failures::default();
                for eraser in erasers.iter() {
                    failures.attempt(None, (eraser.erase)().await);
                }
                failures.into_result()
            }
            .boxed_local()
        }),
    }
}

/// The live stores an eraser empties before deleting their files.
pub struct LiveStores {
    pub tasks: DataEraser,
    pub history: DataEraser,
    pub memory: DataEraser,
    pub provider_keychain: DataEraser,
}

/// `PerryLiveErasureErasers.make`: `stores` cover the in-memory part of tasks, history, memory and
/// the keychain; the files beside them are added here.
pub fn live_erasers(
    paths: &ErasurePaths,
    defaults: Arc<dyn Defaults>,
    defaults_keys: DefaultsKeys,
    stores: LiveStores,
) -> Vec<DataEraser> {
    let support_entries = |category, exact: &'static [&'static str], prefixes: &'static [&'static str]| {
        paths.support_directory.clone().map(|directory| directory_entries_eraser(category, directory, exact, prefixes))
    };
    let with_files = |category, store: DataEraser, files: Vec<Option<DataEraser>>| {
        let mut erasers = vec![store];
        erasers.extend(files.into_iter().flatten());
        combined(category, erasers)
    };
    let mut task_files = paths.in_support(&["tasks.json", "background-task-context.json"]);
    task_files.push(("PerryDemo".into(), paths.task_workspace_directory.clone()));
    let defaults_for = |category, prefixes, excluding| {
        defaults_eraser(category, defaults.clone(), defaults_keys.clone(), prefixes, excluding)
    };
    let routines_directory = paths.support_directory.as_ref().map(|directory| directory.join("Routines"));
    vec![
        with_files(
            ErasureCategory::Tasks,
            stores.tasks,
            vec![
                Some(file_eraser(ErasureCategory::Tasks, task_files)),
                support_entries(
                    ErasureCategory::Tasks,
                    &[],
                    &[
                        "tasks.json.backup",
                        "tasks.json.corrupt-",
                        "background-task-context.json.backup",
                        "background-task-context.quarantined-",
                    ],
                ),
            ],
        ),
        with_files(
            ErasureCategory::History,
            stores.history,
            vec![
                support_entries(
                    ErasureCategory::History,
                    &["activity-log.json"],
                    &["activity-log.json.backup", "activity-log.json.corrupt-"],
                ),
                Some(file_eraser(ErasureCategory::History, paths.in_support(&["Transcripts", "DictationBackup"]))),
            ],
        ),
        with_files(
            ErasureCategory::Memory,
            stores.memory,
            vec![
                Some(file_eraser(
                    ErasureCategory::Memory,
                    paths.in_support(&[
                        "memory.json",
                        "PROFILE.md",
                        "VOLATILE.md",
                        "memory/PROFILE.md",
                        "memory/CONTEXT.md",
                    ]),
                )),
                support_entries(ErasureCategory::Memory, &[], &["memory.json.backup", "memory.json.corrupt-"]),
            ],
        ),
        combined(
            ErasureCategory::Approvals,
            vec![
                defaults_for(ErasureCategory::Approvals, &[REMOTE_WRITES_KEY_PREFIX], &[]),
                file_eraser(ErasureCategory::Approvals, paths.in_support(&["approvals.json"])),
            ],
        ),
        combined(
            ErasureCategory::Preferences,
            [
                Some(defaults_for(
                    ErasureCategory::Preferences,
                    &[ALL_KEYS_PREFIX],
                    &[REMOTE_WRITES_KEY_PREFIX, OAUTH_STATE_KEY_PREFIX],
                )),
                Some(file_eraser(
                    ErasureCategory::Preferences,
                    paths.in_support(&["voice-dictionary.json", "AppSkills"]),
                )),
                support_entries(
                    ErasureCategory::Preferences,
                    &[],
                    &["voice-dictionary.json.backup", "voice-dictionary.json.corrupt-"],
                ),
            ]
            .into_iter()
            .flatten()
            .collect(),
        ),
        stores.provider_keychain,
        combined(
            ErasureCategory::OauthState,
            vec![
                defaults_for(ErasureCategory::OauthState, &[OAUTH_STATE_KEY_PREFIX], &[]),
                file_eraser(ErasureCategory::OauthState, paths.in_support(&["oauth-state.json"])),
            ],
        ),
        routines_eraser(routines_directory),
        path_eraser(ErasureCategory::TemporaryMedia, &paths.temporary_media_directories),
        path_eraser(ErasureCategory::Caches, &paths.cache_directories),
        path_eraser(ErasureCategory::CuaArtifacts, &paths.cua_artifact_directories),
    ]
}

fn routines_eraser(directory: Option<PathBuf>) -> DataEraser {
    let listed = directory.clone();
    DataEraser {
        category: ErasureCategory::Routines,
        inventory: Rc::new(move || {
            let names: BTreeSet<String> = listed
                .as_ref()
                .and_then(|directory| std::fs::read_dir(directory).ok())
                .map(|entries| {
                    entries
                        .filter_map(Result::ok)
                        .map(|entry| entry.file_name().to_string_lossy().into_owned())
                        .collect()
                })
                .unwrap_or_default();
            ready(Ok(names
                .into_iter()
                .map(|name| ErasureItem::new(ErasureCategory::Routines, format!("routine:{name}")))
                .collect()))
        }),
        erase: Rc::new(move || {
            ready(match &directory {
                Some(directory) if directory.exists() => remove_item(directory),
                _ => Ok(()),
            })
        }),
    }
}
