//! `GuideFinalizer`: saves a finished guide to History and, when it completed, its steps as a
//! workflow memory.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use futures::FutureExt;
use perry_guide::guide_engine::GuideEngine;
use perry_guide::memory_store::MemoryStore;
use uuid::Uuid;

use crate::guide::worker_session::{GuideFinalizationRequest, GuideWorkerSession, Transcripts};

#[derive(Clone)]
pub struct GuideFinalizer {
    transcripts: Transcripts,
    memory: Arc<MemoryStore>,
    in_flight: Rc<RefCell<HashMap<Uuid, Rc<GuideWorkerSession>>>>,
}

impl GuideFinalizer {
    pub fn new(transcripts: Transcripts, memory: Arc<MemoryStore>) -> Self {
        Self { transcripts, memory, in_flight: Rc::default() }
    }

    pub fn schedule(&self, scope: &Rc<GuideWorkerSession>) {
        let Some(request) = scope.take_pending_finalization() else { return };
        self.in_flight.borrow_mut().insert(scope.id, scope.clone());
        let this = self.clone();
        let task_scope = scope.clone();
        let handle = tokio::task::spawn_local(async move {
            let answer = conversation_answer(&request, task_scope.engine().as_deref());
            *task_scope.conversation_outcome.borrow_mut() = Some((answer, request.agent_finish()));
            if !task_scope.finalization_suppressed() {
                this.transcripts
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .append(request.transcript_entry());
                if let Some(workflow) = request.workflow_memory() {
                    this.memory.remember(workflow);
                }
            }
            this.in_flight.borrow_mut().remove(&task_scope.id);
        });
        *scope.finalization_task.borrow_mut() = Some(
            async move {
                let _ = handle.await;
            }
            .boxed_local()
            .shared(),
        );
    }

    pub fn suppress_in_flight(&self) {
        for scope in self.in_flight.borrow().values() {
            scope.suppress_finalization();
        }
    }

    pub async fn settle(&self, scopes: &[Rc<GuideWorkerSession>]) {
        let mut all: Vec<Rc<GuideWorkerSession>> = scopes.to_vec();
        all.extend(self.in_flight.borrow().values().cloned());
        for scope in all {
            let task = scope.finalization_task.borrow().clone();
            if let Some(task) = task {
                task.await;
            }
        }
    }
}

fn conversation_answer(request: &GuideFinalizationRequest, engine: Option<&GuideEngine>) -> String {
    let mut details = vec![request.summary.clone()];
    if let Some(engine) = engine {
        let progress = engine.progress();
        if !progress.completed_instructions().is_empty() {
            details.push(format!("Observed completed steps:\n{}", progress.completed_instructions().join("\n")));
        }
        if !progress.user_confirmed_instructions().is_empty() {
            details.push(format!(
                "User-confirmed steps, not independently verified:\n{}",
                progress.user_confirmed_instructions().join("\n")
            ));
        }
        if let Some(current) = engine.current_presentation() {
            details.push(format!("Last instruction, not verified complete: {}", current.step.instruction));
        }
    }
    details.join("\n\n")
}
