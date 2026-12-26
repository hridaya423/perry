//! `RoutineLibraryController`: records a demonstration, reviews it, saves it and runs saved
//! routines.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::rc::{Rc, Weak};
use std::sync::Arc;

use futures::FutureExt;
use futures::future::{BoxFuture, LocalBoxFuture};
use perry_contract::card::{NotchCard, NotchPriority};
use perry_contract::state::routine_review::RoutineReviewSlice;
use perry_drivers::models::screen::{BackgroundTaskResource, ScreenTargetHint, ScreenWorkerScope};
use perry_guide::ax_models::AXElementFrame;
use perry_guide::guide_plan::GuideObserving;
use perry_guide::learned_routine::{
    LearnedRoutine, RoutineAction, RoutineError, RoutineInference, RoutineProvenance, RoutineStore, RoutineSynthesis,
    RoutineText,
};
use perry_platform::input::InputMonitor;
use uuid::Uuid;

use crate::agent::worker_lease::{ScreenWorkers, with_worker, worker_error};
use crate::guide::tree_reader::{ScreenGuideTargetStore, ScreenGuideTreeReader};
use crate::notch::presentation::{NotchPresentation, Present};
use crate::permissions::grant_monitor::GrantStatus;
use crate::routines::recorder::{DemonstrationRecorder, Observe, RecorderHooks};
use crate::routines::review::{RoutineReviewState, types_literal_text};

pub type ProviderComplete = Arc<dyn Fn(String) -> BoxFuture<'static, Result<String, RoutineError>> + Send + Sync>;

pub struct RoutineLibraryServices {
    pub store: Arc<RoutineStore>,
    pub workers: Arc<dyn ScreenWorkers>,
    pub input: Option<Arc<dyn InputMonitor>>,
    pub notch: NotchPresentation,
    pub target_hint: Rc<dyn Fn() -> ScreenTargetHint>,
    pub app_bundle_id: crate::talk::capture::BundleIdLookup,
}

pub struct RoutineLibraryHooks {
    pub set_status: Rc<dyn Fn(&str)>,
    pub speak: Rc<dyn Fn(&str)>,
    pub run_routine: Rc<dyn Fn(LearnedRoutine, HashMap<String, String>)>,
    pub on_recording_changed: Rc<dyn Fn(bool)>,
    pub show_ring: Rc<dyn Fn(AXElementFrame)>,
    pub input_monitoring_granted: Rc<dyn Fn() -> bool>,
    pub guide_input_monitoring: Rc<dyn Fn() -> LocalBoxFuture<'static, GrantStatus>>,
    pub provider_completer: Rc<dyn Fn() -> Option<ProviderComplete>>,
    /// Called after every change to the `routine_review` slice.
    pub review_changed: Rc<dyn Fn(&RoutineReviewSlice)>,
}

struct Inner {
    services: RoutineLibraryServices,
    hooks: RoutineLibraryHooks,
    recording_request: Cell<Option<Uuid>>,
    recorder: RefCell<Option<Rc<DemonstrationRecorder>>>,
    pending_routine: RefCell<Option<LearnedRoutine>>,
    pending_run: RefCell<Option<LearnedRoutine>>,
    review_id: Uuid,
    review: RefCell<RoutineReviewState>,
}

/// Main actor only. Clones share one controller.
#[derive(Clone)]
pub struct RoutineLibraryController {
    inner: Rc<Inner>,
}

impl RoutineLibraryController {
    pub fn new(services: RoutineLibraryServices, hooks: RoutineLibraryHooks) -> Self {
        Self {
            inner: Rc::new(Inner {
                services,
                hooks,
                recording_request: Cell::new(None),
                recorder: RefCell::new(None),
                pending_routine: RefCell::new(None),
                pending_run: RefCell::new(None),
                review_id: Uuid::new_v4(),
                review: RefCell::new(RoutineReviewState::default()),
            }),
        }
    }

    fn weak(&self) -> Weak<Inner> {
        Rc::downgrade(&self.inner)
    }

    fn upgrade(weak: &Weak<Inner>) -> Option<Self> {
        weak.upgrade().map(|inner| Self { inner })
    }

    fn set_status(&self, status: &str) {
        (self.inner.hooks.set_status)(status);
    }

    fn speak(&self, text: &str) {
        (self.inner.hooks.speak)(text);
    }

    fn edit_review(&self, edit: impl FnOnce(&mut RoutineReviewState)) {
        edit(&mut self.inner.review.borrow_mut());
        let slice = self.inner.review.borrow().slice();
        (self.inner.hooks.review_changed)(&slice);
    }

    pub fn review(&self) -> RoutineReviewSlice {
        self.inner.review.borrow().slice()
    }

    pub fn review_id(&self) -> Uuid {
        self.inner.review_id
    }

    pub fn is_recording(&self) -> bool {
        self.inner.recorder.borrow().as_ref().is_some_and(|recorder| recorder.is_recording())
    }

    pub fn routines(&self) -> Vec<LearnedRoutine> {
        self.inner.services.store.all()
    }

    pub fn run(&self, routine: LearnedRoutine) {
        let required = routine.required_parameters();
        if required.is_empty() {
            (self.inner.hooks.run_routine)(routine, HashMap::new());
            return;
        }
        let name = routine.name.clone();
        *self.inner.pending_run.borrow_mut() = Some(routine);
        self.edit_review(|review| review.begin_fill_parameters(&name, required));
        self.show_review_window();
    }

    pub fn run_by_id(&self, id: Uuid) {
        if let Some(routine) = self.inner.services.store.routine(id) {
            self.run(routine);
        }
    }

    /// `RoutineEdit`: the review card's name, parameter toggles and parameter values.
    pub fn edit(&self, name: &str, parameterized: &[u32], values: &[(String, String)]) {
        self.edit_review(|review| {
            review.name = name.to_owned();
            review.parameterized_steps = parameterized.iter().map(|index| *index as usize).collect();
            review.parameter_values = values.iter().cloned().collect();
        });
    }

    pub fn run_pending_routine(&self) {
        let Some(routine) = self.inner.pending_run.borrow().clone() else { return };
        let values = self.inner.review.borrow().parameter_values.clone();
        let limit = LearnedRoutine::PARAMETER_VALUE_MAX_LENGTH;
        if values.values().any(|value| value.encode_utf16().count() as i64 > limit) {
            self.set_status(&format!("A parameter is longer than {limit} characters. Shorten it to run this routine."));
            return;
        }
        *self.inner.pending_run.borrow_mut() = None;
        self.close_review();
        (self.inner.hooks.run_routine)(routine, values.into_iter().collect());
    }

    pub fn record_verified_run(&self, id: Uuid) {
        let _ = self.inner.services.store.record_verified_run(id);
    }

    pub fn remove(&self, id: Uuid) {
        if let Err(error) = self.inner.services.store.remove(id) {
            self.set_status(&format!("I couldn’t delete the routine: {error}"));
        }
    }

    pub(crate) fn cancel_recording_request(&self) {
        if let Some(id) = self.inner.recording_request.take() {
            self.inner.services.notch.remove(id);
        }
    }

    pub(crate) fn request_recording(&self, available: impl Fn() -> bool + 'static) {
        if (self.inner.hooks.input_monitoring_granted)() {
            self.start_recording();
            return;
        }
        use crate::notch::dialog::{DialogSpec, NotchDialog};
        let mut dialog = DialogSpec::new("Waiting for Input Monitoring permission to start recording.", vec![]);
        let request = dialog.id;
        self.inner.recording_request.set(Some(request));
        let weak = self.weak();
        dialog.on_clear_source = Rc::new(move || {
            if let Some(inner) = weak.upgrade()
                && inner.recording_request.get() == Some(request)
            {
                inner.recording_request.set(None);
            }
        });
        NotchDialog::new(dialog, &self.inner.services.notch).present();
        let this = self.clone();
        tokio::task::spawn_local(async move {
            let current = || this.inner.recording_request.get() == Some(request);
            if !current() {
                return;
            }
            let grant = (this.inner.hooks.guide_input_monitoring)().await;
            if !current() {
                return;
            }
            this.cancel_recording_request();
            match grant {
                GrantStatus::Granted if available() => this.start_recording(),
                GrantStatus::Granted => {}
                GrantStatus::NeedsRelaunch => {
                    let message = "Input Monitoring is on. Restart Perry, then start the recording again.";
                    this.set_status(message);
                    this.speak(message);
                }
                GrantStatus::NotGranted => {
                    this.set_status("I need Input Monitoring to see your typing, so I have not started recording.");
                }
            }
        });
    }

    pub fn stop(&self) {
        self.discard_pending_review();
    }

    fn start_recording(&self) {
        let weak = self.weak();
        let hook = |body: fn(&Self)| -> Rc<dyn Fn()> {
            let weak = weak.clone();
            Rc::new(move || {
                if let Some(this) = Self::upgrade(&weak) {
                    body(&this);
                }
            })
        };
        let count_weak = weak.clone();
        let ring_weak = weak.clone();
        let hooks = RecorderHooks {
            on_event_count: Rc::new(move |count| {
                if let Some(this) = Self::upgrade(&count_weak) {
                    this.edit_review(|review| review.event_count = count);
                }
            }),
            on_recognized_control: Rc::new(move |frame| {
                if let Some(this) = Self::upgrade(&ring_weak) {
                    (this.inner.hooks.show_ring)(frame);
                }
            }),
            on_cancel_requested: hook(|this| {
                this.discard_pending_review();
                this.set_status("Recording cancelled. Nothing was saved.");
            }),
            on_limit_warning: hook(|this| {
                this.set_status("Recording stops in 30 seconds. Finish the step you’re on.");
                this.speak("Recording stops in 30 seconds.");
            }),
            on_time_limit: hook(|this| {
                this.set_status("Recording reached its time limit. Reviewing what was captured.");
                let this = this.clone();
                tokio::task::spawn_local(async move { this.stop_recording_for_review().await });
            }),
        };
        let target_hint = self.inner.services.target_hint.clone();
        let app_bundle_id = self.inner.services.app_bundle_id.clone();
        let recorder = DemonstrationRecorder::new(
            self.make_observer(),
            Rc::new(move || app_bundle_id(&target_hint())),
            hooks,
            self.inner.services.input.clone(),
        );
        *self.inner.recorder.borrow_mut() = Some(recorder.clone());
        self.edit_review(RoutineReviewState::begin_recording);
        self.show_review_window();
        recorder.start();
        (self.inner.hooks.on_recording_changed)(true);
        self.set_status("Recording a demonstration. Show me the workflow, then choose Done.");
        self.speak("Recording. Show me the workflow, then choose Done.");
    }

    pub async fn stop_recording_for_review(&self) {
        let Some(recorder) = self.inner.recorder.borrow().clone() else { return };
        let demonstration = recorder.stop().await;
        *self.inner.recorder.borrow_mut() = None;
        (self.inner.hooks.on_recording_changed)(false);
        let Some(demonstration) = demonstration else {
            self.close_review();
            self.set_status("Nothing was recorded, so there is no routine to review.");
            return;
        };
        let mut routine = match RoutineInference::infer(&demonstration, "New routine") {
            Ok(routine) => routine,
            Err(_) => {
                self.close_review();
                self.set_status("I couldn’t turn that recording into a routine.");
                return;
            }
        };
        if let Some(complete) = (self.inner.hooks.provider_completer)() {
            let polished = RoutineSynthesis::polish(&routine, move |prompt| complete(prompt)).await;
            if let Ok(polished) = polished {
                routine = polished;
            }
        }
        let steps = routine.steps.clone();
        *self.inner.pending_routine.borrow_mut() = Some(routine);
        self.edit_review(|review| review.present_review(steps));
    }

    pub fn save_pending_routine(&self, then_run: bool) {
        let Some(mut routine) = self.inner.pending_routine.borrow().clone() else { return };
        let (name, parameterized) = {
            let review = self.inner.review.borrow();
            (review.name.clone(), review.parameterized_steps.clone())
        };
        routine.name = name;
        for index in parameterized {
            let Some(step) = routine.steps.get_mut(index).filter(|step| types_literal_text(step)) else { continue };
            let field =
                step.target.as_ref().and_then(|target| target.label.clone()).unwrap_or_else(|| "this field".into());
            step.action = RoutineAction::TypeText(RoutineText::Parameter {
                name: format!("text-{index}"),
                prompt: format!("Text for {field}"),
            });
            step.summary = format!("Type text I’ll give you into {field}");
        }
        routine.provenance = RoutineProvenance::Reviewed;
        let saved = match self.inner.services.store.save(&routine) {
            Ok(()) => {
                self.set_status(&format!("Saved routine “{}”. Type “list my routines” to run it.", routine.name));
                true
            }
            Err(error) => {
                self.set_status(&format!("I couldn’t save the routine: {error}"));
                false
            }
        };
        *self.inner.pending_routine.borrow_mut() = None;
        self.close_review();
        if saved && then_run {
            self.run(routine);
        }
    }

    pub fn discard_pending_review(&self) {
        self.cancel_recording_request();
        *self.inner.pending_routine.borrow_mut() = None;
        *self.inner.pending_run.borrow_mut() = None;
        let recorder = self.inner.recorder.borrow_mut().take();
        if let Some(recorder) = recorder {
            tokio::task::spawn_local(async move {
                let _ = recorder.stop().await;
            });
            (self.inner.hooks.on_recording_changed)(false);
        }
        self.close_review();
    }

    fn close_review(&self) {
        self.inner.services.notch.remove(self.inner.review_id);
    }

    fn show_review_window(&self) {
        let weak = self.weak();
        self.inner.services.notch.present(
            Present::new(self.inner.review_id, NotchPriority::Routine, NotchCard::RoutineReview).on_dismiss(
                move || {
                    if let Some(this) = Self::upgrade(&weak) {
                        this.discard_pending_review();
                    }
                },
            ),
        );
    }

    fn make_observer(&self) -> Observe {
        let target_store = Arc::new(ScreenGuideTargetStore::default());
        let workers = self.inner.services.workers.clone();
        let target_hint = self.inner.services.target_hint.clone();
        let app_bundle_id = self.inner.services.app_bundle_id.clone();
        Rc::new(move || {
            let hint = target_hint();
            target_store.set(Some(hint.clone()));
            let resources: BTreeSet<_> =
                app_bundle_id(&hint).map(BackgroundTaskResource::Application).into_iter().collect();
            let workers = workers.clone();
            let target_store = target_store.clone();
            async move {
                with_worker(workers.as_ref(), ScreenWorkerScope::Dictation, resources, |worker| async move {
                    ScreenGuideTreeReader::new(worker, target_store).observe().await.map_err(worker_error)
                })
                .await
                .map_err(|error| error.to_string())
            }
            .boxed_local()
        })
    }
}
