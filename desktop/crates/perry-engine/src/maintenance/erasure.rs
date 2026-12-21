//! `CompleteErasureCoordinator`: erases every category of Perry data, then checks what is left.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use futures::future::LocalBoxFuture;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ErasureCategory {
    Tasks,
    History,
    Memory,
    Approvals,
    Preferences,
    ProviderKeychain,
    OauthState,
    Routines,
    TemporaryMedia,
    Caches,
    CuaArtifacts,
}

impl ErasureCategory {
    pub const ALL: [Self; 11] = [
        Self::Tasks,
        Self::History,
        Self::Memory,
        Self::Approvals,
        Self::Preferences,
        Self::ProviderKeychain,
        Self::OauthState,
        Self::Routines,
        Self::TemporaryMedia,
        Self::Caches,
        Self::CuaArtifacts,
    ];

    pub fn raw_value(self) -> &'static str {
        match self {
            Self::Tasks => "tasks",
            Self::History => "history",
            Self::Memory => "memory",
            Self::Approvals => "approvals",
            Self::Preferences => "preferences",
            Self::ProviderKeychain => "providerKeychain",
            Self::OauthState => "oauthState",
            Self::Routines => "routines",
            Self::TemporaryMedia => "temporaryMedia",
            Self::Caches => "caches",
            Self::CuaArtifacts => "cuaArtifacts",
        }
    }

    pub fn all() -> BTreeSet<Self> {
        Self::ALL.into_iter().collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ErasureItem {
    pub category: ErasureCategory,
    pub identifier: String,
}

impl ErasureItem {
    pub fn new(category: ErasureCategory, identifier: impl Into<String>) -> Self {
        Self { category, identifier: identifier.into() }
    }

    pub fn id(&self) -> String {
        format!("{}:{}", self.category.raw_value(), self.identifier)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ErasureOperation {
    Inventory,
    Erase,
}

impl ErasureOperation {
    pub fn raw_value(self) -> &'static str {
        match self {
            Self::Inventory => "inventory",
            Self::Erase => "erase",
        }
    }

    fn capitalized(self) -> &'static str {
        match self {
            Self::Inventory => "Inventory",
            Self::Erase => "Erase",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ErasureFailure {
    pub category: ErasureCategory,
    pub operation: ErasureOperation,
    pub reason: String,
}

impl ErasureFailure {
    pub fn description(&self) -> String {
        format!("{} failed for {}: {}", self.operation.capitalized(), self.category.raw_value(), self.reason)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct OwnedDataSweepFailure {
    pub operation: ErasureOperation,
    pub reason: String,
}

pub type EraserResult<T> = Result<T, String>;
pub type Inventory = Rc<dyn Fn() -> LocalBoxFuture<'static, EraserResult<Vec<ErasureItem>>>>;
pub type Erase = Rc<dyn Fn() -> LocalBoxFuture<'static, EraserResult<()>>>;

/// `PerryDataEraser`, as a pair of closures (`PerryClosureEraser`).
#[derive(Clone)]
pub struct DataEraser {
    pub category: ErasureCategory,
    pub inventory: Inventory,
    pub erase: Erase,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ErasureInventory {
    pub items: Vec<ErasureItem>,
    pub failures: Vec<ErasureFailure>,
}

impl ErasureInventory {
    pub fn new(items: Vec<ErasureItem>, failures: Vec<ErasureFailure>) -> Self {
        let mut items: Vec<_> = items.into_iter().collect::<std::collections::HashSet<_>>().into_iter().collect();
        items.sort_by_key(ErasureItem::id);
        let mut failures: Vec<_> = failures.into_iter().collect::<std::collections::HashSet<_>>().into_iter().collect();
        failures.sort_by(|a, b| {
            (a.category.raw_value(), a.operation.raw_value(), &a.reason).cmp(&(
                b.category.raw_value(),
                b.operation.raw_value(),
                &b.reason,
            ))
        });
        Self { items, failures }
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn items_in(&self, category: ErasureCategory) -> Vec<ErasureItem> {
        self.items.iter().filter(|item| item.category == category).cloned().collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErasureStatus {
    Complete,
    Partial,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErasureReport {
    pub requested_categories: BTreeSet<ErasureCategory>,
    pub pre_erase_inventory: ErasureInventory,
    pub post_erase_inventory: ErasureInventory,
    pub failures: Vec<ErasureFailure>,
    pub residual_owned_paths: Vec<String>,
    pub owned_data_failures: Vec<OwnedDataSweepFailure>,
}

fn plural(count: usize, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
}

impl ErasureReport {
    pub fn residual_items(&self) -> Vec<ErasureItem> {
        self.post_erase_inventory
            .items
            .iter()
            .filter(|item| self.requested_categories.contains(&item.category))
            .cloned()
            .collect()
    }

    pub fn has_residual_items(&self) -> bool {
        !self.post_erase_inventory.items.is_empty()
    }

    pub fn is_successful(&self) -> bool {
        self.failures.is_empty()
            && self.owned_data_failures.is_empty()
            && self.residual_items().is_empty()
            && self.residual_owned_paths.is_empty()
    }

    pub fn is_complete(&self) -> bool {
        self.failures.is_empty()
            && self.owned_data_failures.is_empty()
            && self.post_erase_inventory.items.is_empty()
            && self.residual_owned_paths.is_empty()
    }

    pub fn status(&self) -> ErasureStatus {
        if self.is_complete() { ErasureStatus::Complete } else { ErasureStatus::Partial }
    }

    pub fn summary(&self) -> String {
        if self.is_complete() {
            return "Perry data was erased.".into();
        }
        let residual = self.residual_items();
        if !residual.is_empty() {
            return format!("Perry data erasure is incomplete: {} remain.", plural(residual.len(), "requested item"));
        }
        if !self.failures.is_empty() {
            return format!("Perry data erasure is incomplete: {} failed.", plural(self.failures.len(), "operation"));
        }
        if !self.owned_data_failures.is_empty() {
            return "I couldn’t confirm that I erased everything. Try again.".into();
        }
        if !self.residual_owned_paths.is_empty() {
            return format!(
                "Perry data erasure is incomplete: {} remain.",
                plural(self.residual_owned_paths.len(), "owned storage path")
            );
        }
        if self.has_residual_items() {
            return "The requested Perry data was erased; other categories still contain data.".into();
        }
        "The requested Perry data was erased.".into()
    }
}

/// `PerryOwnedRootSweeper`: deletes Perry's own folders, refusing `/` and the home folder.
#[derive(Debug, Clone)]
pub struct OwnedRootSweeper {
    roots: Vec<PathBuf>,
    home: Option<PathBuf>,
}

fn standardized(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

impl OwnedRootSweeper {
    pub fn new(roots: Vec<PathBuf>, home: Option<PathBuf>) -> Self {
        let mut roots: Vec<_> =
            roots.iter().map(|root| standardized(root)).collect::<BTreeSet<_>>().into_iter().collect();
        roots.sort();
        Self { roots, home: home.map(|home| standardized(&home)) }
    }

    fn validate_roots(&self) -> EraserResult<()> {
        let unsafe_root = self.roots.iter().find(|root| root.parent().is_none() || Some(*root) == self.home.as_ref());
        match unsafe_root {
            Some(root) => Err(format!("refusing broad erasure root: {}", root.display())),
            None => Ok(()),
        }
    }

    pub fn inventory(&self) -> EraserResult<Vec<String>> {
        self.validate_roots()?;
        Ok(self.roots.iter().filter(|root| root.exists()).map(|root| root.display().to_string()).collect())
    }

    pub fn erase(&self) -> EraserResult<()> {
        self.validate_roots()?;
        let mut failures = Failures::default();
        for root in self.roots.iter().filter(|root| root.exists()) {
            failures.attempt(Some(&root.display().to_string()), remove_item(root));
        }
        failures.into_result()
    }
}

pub fn remove_item(path: &Path) -> EraserResult<()> {
    let result =
        if path.is_dir() && !path.is_symlink() { std::fs::remove_dir_all(path) } else { std::fs::remove_file(path) };
    result.map_err(|error| error.to_string())
}

/// `PerryErasureFailures`: collects every failure and reports them together.
#[derive(Debug, Default)]
pub struct Failures {
    messages: Vec<String>,
}

impl Failures {
    pub fn attempt(&mut self, label: Option<&str>, result: EraserResult<()>) {
        if let Err(error) = result {
            self.messages.push(match label {
                Some(label) => format!("{label}: {error}"),
                None => error,
            });
        }
    }

    pub fn into_result(self) -> EraserResult<()> {
        if self.messages.is_empty() { Ok(()) } else { Err(self.messages.join("; ")) }
    }
}

pub struct CompleteErasureCoordinator {
    erasers: BTreeMap<ErasureCategory, DataEraser>,
    owned_data_sweeper: Option<OwnedRootSweeper>,
}

impl CompleteErasureCoordinator {
    /// Panics if two erasers share a category, as the Swift precondition does.
    pub fn new(erasers: Vec<DataEraser>, owned_data_sweeper: Option<OwnedRootSweeper>) -> Self {
        let mut indexed = BTreeMap::new();
        for eraser in erasers {
            assert!(
                indexed.insert(eraser.category, eraser).is_none(),
                "one eraser is required per Perry erasure category"
            );
        }
        Self { erasers: indexed, owned_data_sweeper }
    }

    pub async fn inventory(&self) -> ErasureInventory {
        self.collect_inventory(&self.erasers.keys().copied().collect()).await
    }

    pub async fn erase(&self) -> ErasureReport {
        self.erase_categories(ErasureCategory::all()).await
    }

    pub async fn erase_categories(&self, categories: BTreeSet<ErasureCategory>) -> ErasureReport {
        let registered: BTreeSet<_> = self.erasers.keys().copied().collect();
        let pre_erase_inventory = self.collect_inventory(&registered).await;
        let mut failures = pre_erase_inventory.failures.clone();
        let mut owned_data_failures = Vec::new();
        for category in ErasureCategory::ALL.into_iter().filter(|category| categories.contains(category)) {
            let Some(eraser) = self.erasers.get(&category) else {
                failures.push(ErasureFailure {
                    category,
                    operation: ErasureOperation::Erase,
                    reason: "no eraser is registered".into(),
                });
                continue;
            };
            if let Err(reason) = (eraser.erase)().await {
                failures.push(ErasureFailure { category, operation: ErasureOperation::Erase, reason });
            }
        }
        let is_complete_erasure = categories == ErasureCategory::all();
        if is_complete_erasure
            && let Some(sweeper) = &self.owned_data_sweeper
            && let Err(reason) = sweeper.erase()
        {
            owned_data_failures.push(OwnedDataSweepFailure { operation: ErasureOperation::Erase, reason });
        }
        let post_erase_inventory = self.collect_inventory(&registered).await;
        failures.extend(post_erase_inventory.failures.iter().cloned());
        let mut residual_owned_paths = Vec::new();
        if is_complete_erasure && let Some(sweeper) = &self.owned_data_sweeper {
            match sweeper.inventory() {
                Ok(paths) => residual_owned_paths = paths,
                Err(reason) => {
                    owned_data_failures.push(OwnedDataSweepFailure { operation: ErasureOperation::Inventory, reason });
                }
            }
        }
        ErasureReport {
            requested_categories: categories,
            pre_erase_inventory,
            post_erase_inventory,
            failures,
            residual_owned_paths,
            owned_data_failures,
        }
    }

    async fn collect_inventory(&self, categories: &BTreeSet<ErasureCategory>) -> ErasureInventory {
        let mut items = Vec::new();
        let mut failures = Vec::new();
        for category in ErasureCategory::ALL.into_iter().filter(|category| categories.contains(category)) {
            let Some(eraser) = self.erasers.get(&category) else { continue };
            match (eraser.inventory)().await {
                Ok(found) => items.extend(found),
                Err(reason) => {
                    failures.push(ErasureFailure { category, operation: ErasureOperation::Inventory, reason })
                }
            }
        }
        ErasureInventory::new(items, failures)
    }
}
