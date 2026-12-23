//! `RunControl`: Pause, Resume, Steer and Stop for the run a foreground task is driving.
//!
//! The control exists from the moment the run is shown, before its agent loop or supervisor
//! does. Each press is recorded as an intent and applied to the target at once if it exists;
//! a target attached later, and a supervisor whose `run` has just begun, take the intents
//! pressed so far. Nothing is spawned, so a press can be neither lost nor reordered.

use std::cell::{Cell, RefCell};
use std::sync::Arc;

use perry_runtimes::do_supervisor::{Control, DoSupervisor};
use perry_runtimes::runtime_types::DoEvent;
use uuid::Uuid;

use crate::agent::coordinator::AgentCoordinator;

#[derive(Clone)]
pub enum RunTarget {
    Agent { coordinator: AgentCoordinator, thread_id: Uuid },
    Supervisor(Arc<DoSupervisor>),
}

#[derive(Default)]
pub struct RunControl {
    pause_intent: Cell<bool>,
    stop_intent: Cell<bool>,
    target: RefCell<Option<RunTarget>>,
}

impl RunControl {
    pub fn continues_in_place(&self) -> bool {
        matches!(*self.target.borrow(), Some(RunTarget::Agent { .. }))
    }

    pub fn pause_intent(&self) -> bool {
        self.pause_intent.get()
    }

    pub fn stop_intent(&self) -> bool {
        self.stop_intent.get()
    }

    pub fn attach(&self, target: RunTarget) {
        *self.target.borrow_mut() = Some(target);
        self.apply_intents();
    }

    /// Applies every intent pressed so far to the target. A supervisor's `run` clears the
    /// controls it was given before it started, so the routine path calls this again once
    /// `run` has announced its plan and before it admits the first action.
    pub fn apply_intents(&self) {
        if self.pause_intent.get() {
            self.apply(Control::Pause);
        }
        if self.stop_intent.get() {
            self.apply(Control::Cancel);
        }
    }

    pub fn pause(&self) -> Option<DoEvent> {
        self.pause_intent.set(true);
        self.apply(Control::Pause)
    }

    pub fn resume(&self) -> Option<DoEvent> {
        self.pause_intent.set(false);
        self.apply(Control::Resume)
    }

    pub fn stop(&self) -> Option<DoEvent> {
        self.stop_intent.set(true);
        self.apply(Control::Cancel)
    }

    pub fn steer(&self, instruction: &str) {
        let target = self.target.borrow().clone();
        match target {
            Some(RunTarget::Agent { coordinator, thread_id }) => coordinator.steer(instruction, thread_id),
            Some(RunTarget::Supervisor(supervisor)) => {
                let instruction = instruction.to_owned();
                tokio::task::spawn_local(async move { supervisor.steer(&instruction).await });
            }
            None => {}
        }
    }

    fn apply(&self, control: Control) -> Option<DoEvent> {
        let target = self.target.borrow().clone();
        match target? {
            RunTarget::Agent { coordinator, thread_id } => {
                match control {
                    Control::Pause => coordinator.pause(thread_id),
                    Control::Resume => coordinator.resume(thread_id),
                    Control::Cancel => coordinator.stop(thread_id),
                }
                None
            }
            RunTarget::Supervisor(supervisor) => supervisor.control(control),
        }
    }
}
