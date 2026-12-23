use std::any::TypeId;
use std::collections::{BTreeMap, HashSet};

use ts_rs::{Config, TS, TypeVisitor};

use crate::bridge::{DispatchError, Snapshot, StateUpdate};
use crate::event::ShellEvent;
use crate::fixtures::{LaunchSurface, StateFixture};
use crate::state::{AppState, SliceId};
use crate::ui::{Cue, MenuModel, UiCommand, WindowKind};

struct Collector {
    config: Config,
    seen: HashSet<TypeId>,
    declarations: BTreeMap<String, String>,
}

impl TypeVisitor for Collector {
    fn visit<T: TS + 'static + ?Sized>(&mut self) {
        if T::output_path().is_none() || !self.seen.insert(TypeId::of::<T>()) {
            return;
        }
        self.declarations.insert(T::ident(&self.config), T::decl(&self.config));
        T::visit_dependencies(self);
    }
}

/// `desktop/ui/src/contract.ts`: every contract type, sorted by name.
pub fn typescript() -> String {
    let mut collector = Collector {
        config: Config::new().with_large_int("number"),
        seen: HashSet::new(),
        declarations: BTreeMap::new(),
    };
    collector.visit::<AppState>();
    collector.visit::<SliceId>();
    collector.visit::<ShellEvent>();
    collector.visit::<Snapshot>();
    collector.visit::<StateUpdate>();
    collector.visit::<DispatchError>();
    collector.visit::<UiCommand>();
    collector.visit::<WindowKind>();
    collector.visit::<Cue>();
    collector.visit::<MenuModel>();
    collector.visit::<StateFixture>();
    collector.visit::<LaunchSurface>();
    let mut out = String::from(
        "// Generated from perry-contract by `PERRY_UPDATE_CONTRACT=1 cargo test -p perry-contract`. Do not edit.\n",
    );
    for declaration in collector.declarations.values() {
        out.push('\n');
        out.push_str("export ");
        out.push_str(declaration.trim_end());
        if !declaration.trim_end().ends_with(';') {
            out.push(';');
        }
        out.push('\n');
    }
    out
}
