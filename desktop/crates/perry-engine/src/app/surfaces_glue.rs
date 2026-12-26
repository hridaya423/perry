use std::rc::Rc;

use perry_contract::state::SliceId;
use perry_drivers::models::screen::ScreenTargetHint;
use perry_overlay::character::Mood;
use perry_overlay::state::{BuddyState, EyeMood, VoicePhase};

use super::Engine;
use crate::guide::ports::{GuideHandoff, GuideOutput};
use crate::maintenance::perf_log;
use crate::shortcuts::spatial_selection::{SelectionServices, SpatialSelectionController};

impl Engine {
    /// `OverlayHost.showOverlay(onScreens:state:)`.
    pub fn show_overlay(&self) {
        self.inner.manual_overlay.set(true);
        self.reveal_overlay();
    }

    pub(super) fn reveal_overlay(&self) {
        self.inner.overlay_retired.set(false);
        self.display_overlay();
    }

    pub(super) fn display_overlay(&self) {
        if let Some(point) = self.inner.platform.input.pointer_location() {
            self.place_overlay_pointer(point);
        }
        let overlay = &self.core_ref().overlay;
        if !overlay.borrow().overlay_visible {
            overlay.borrow_mut().overlay_visible = true;
        }
    }

    /// `AppController.clearSessionSurfaces()`.
    pub fn clear_session_surfaces(&self) {
        self.inner.overlay_retired.set(false);
        self.inner.manual_overlay.set(false);
        let core = self.core_ref();
        {
            let mut overlay = core.overlay.borrow_mut();
            crate::guide::cursor::clear_guide_overlays(&mut overlay);
            overlay.overlay_visible = false;
        }
        self.hide_panel();
        self.interaction_ref().voice.refresh_wake_word_listener();
    }

    pub(super) fn retire_overlay(&self) -> bool {
        let core = self.core_ref();
        if self.inner.manual_overlay.get() || !core.overlay.borrow().overlay_visible {
            return true;
        }
        let features = self.features_ref();
        let interaction = self.interaction_ref();
        let overlay = core.overlay.borrow();
        if overlay.voice_state != VoicePhase::Idle
            || interaction.voice.is_speaking()
            || interaction.talk.phase() != crate::talk::session::Phase::Idle
            || !overlay.guidance_overlays.is_empty()
            || overlay.detected_element_location.is_some()
            || features.guide.active_guide_id().is_some()
            || features.background.running_count() > 0
            || features.background.awaiting_approval_count() > 0
            || self.inner.notch.entries().iter().any(|entry| entry.priority != perry_contract::card::NotchPriority::Activity)
        {
            return false;
        }
        drop(overlay);
        let mut overlay = core.overlay.borrow_mut();
        self.inner.overlay_retired.set(true);
        overlay.overlay_visible = false;
        overlay.buddy_state = BuddyState::Idle;
        overlay.agent_task_bubble_text = None;
        overlay.set_task_bubble_text(None);
        true
    }

    pub(super) fn spatial(&self) -> Option<SpatialSelectionController> {
        self.core_ref().spatial.borrow().clone()
    }

    pub(super) fn wire_spatial(&self) {
        let core = self.core_ref();
        let (probe, speak, status) = (core.probe.clone(), self.weak(), self.weak());
        let controller = SpatialSelectionController::new(SelectionServices {
            overlay: core.overlay.clone(),
            workers: self.inner.platform.workers.clone(),
            workspace: self.inner.platform.workspace.clone(),
            target_hint: Rc::new(move || {
                let hint = probe.current_target_hint();
                Box::pin(async move { hint })
            }),
            speak: Rc::new(move |text| {
                if let Some(this) = Self::upgrade(&speak) {
                    this.interaction_ref().voice.deliver_voice_reply(&text);
                }
            }),
            set_status: Rc::new(move |text| {
                if let Some(this) = Self::upgrade(&status) {
                    this.set_status(&text);
                }
            }),
        });
        *core.spatial.borrow_mut() = Some(controller);
    }

    pub(super) fn wake_surfaces(&self) {
        let core = self.core_ref();
        if let Some(spatial) = self.spatial() {
            spatial.clear_selection();
        }
        core.probe.pin_invocation_target(None);
        perf_log::mark("wake.pinned");
        {
            let mut overlay = core.overlay.borrow_mut();
            overlay.voice_state = VoicePhase::Idle;
            overlay.set_task_bubble_text(None);
            overlay.circle_snapped_rect = None;
            overlay.circle_snap_label = None;
            overlay.overlay_visible = true;
        }
        perf_log::mark("wake.overlay");
        if let Some(spatial) = self.spatial() {
            spatial.start_monitoring(self.inner.platform.input.clone());
        }
    }

    pub(super) fn dismiss_surfaces(&self) {
        self.core_ref().probe.clear_invocation_target();
        if let Some(spatial) = self.spatial() {
            spatial.stop_monitoring();
        }
    }

    pub(super) fn start_overlay_sync(&self) {
        let weak = self.weak();
        let overlay = self.core_ref().overlay.clone();
        tokio::task::spawn_local(async move {
            let mut marks = 0;
            loop {
                overlay.changed().await;
                let Some(this) = Self::upgrade(&weak) else { return };
                let count = overlay.borrow().guidance_overlays.len();
                if count > marks {
                    this.reveal_overlay();
                }
                marks = count;
                let mut state = overlay.borrow().clone();
                state.eyes.mood = EyeMood::from_mood(Mood::new(state.voice_state, state.buddy_state));
                this.inner.store.write(SliceId::Overlay, |app| app.overlay = state);
            }
        });
    }

    pub(super) fn guide_output(&self) -> GuideOutput {
        let weak = self.weak();
        let with = move |act: Box<dyn Fn(&Engine)>| {
            let weak = weak.clone();
            move || {
                if let Some(this) = Self::upgrade(&weak) {
                    act(&this);
                }
            }
        };
        let (status, speak, play, present, buddy, frames, full, clear_full, take_over, speaking, hint, bundle, region) = (
            self.weak(),
            self.weak(),
            self.weak(),
            self.weak(),
            self.weak(),
            self.weak(),
            self.weak(),
            self.weak(),
            self.weak(),
            self.weak(),
            self.weak(),
            self.weak(),
            self.weak(),
        );
        GuideOutput {
            show_overlay: Rc::new(with(Box::new(Engine::reveal_overlay))),
            stop_spatial_input: Rc::new(with(Box::new(|this| {
                if let Some(spatial) = this.spatial() {
                    spatial.stop_monitoring();
                }
            }))),
            set_status: Rc::new(move |text| {
                if let Some(this) = Self::upgrade(&status) {
                    this.set_status(text);
                }
            }),
            speak: Rc::new(move |text, _identity| {
                if let Some(this) = Self::upgrade(&speak) {
                    this.interaction_ref().voice.deliver_voice_reply(text);
                }
            }),
            play: Rc::new(move |cue| {
                if let Some(this) = Self::upgrade(&play) {
                    this.inner.sound.play(this.inner.shell.as_ref(), cue);
                }
            }),
            present: Rc::new(move |presentation| {
                if let Some(this) = Self::upgrade(&present) {
                    crate::guide::cursor::present_guide(&mut this.core_ref().overlay.borrow_mut(), presentation);
                    perf_log::mark("guide.step.shown");
                }
            }),
            set_buddy_state: Rc::new(move |state| {
                if let Some(this) = Self::upgrade(&buddy) {
                    this.core_ref().overlay.borrow_mut().buddy_state = state;
                }
            }),
            interactive_frames: Rc::new(move || {
                let Some(this) = Self::upgrade(&frames) else { return Vec::new() };
                let panel = this.inner.panel.borrow().frame();
                [panel, this.core_ref().intent_cards.frame()].into_iter().flatten().collect()
            }),
            show_full_path: Rc::new(move |plan| {
                if let Some(this) = Self::upgrade(&full) {
                    crate::guide::cursor::show_guide_full_path(&mut this.core_ref().overlay.borrow_mut(), plan);
                }
            }),
            clear_presentation: Rc::new(with(Box::new(Engine::clear_session_surfaces))),
            clear_full_path: Rc::new(move || {
                if let Some(this) = Self::upgrade(&clear_full) {
                    crate::guide::cursor::clear_guide_full_path(&mut this.core_ref().overlay.borrow_mut());
                }
            }),
            request_take_over: Rc::new(move |handoff: GuideHandoff| {
                if let Some(this) = Self::upgrade(&take_over) {
                    let goal = format!(
                        "Continue the guided task: {}. Check the current window and finish the remaining work without repeating completed changes.",
                        handoff.goal
                    );
                    this.core_ref().foreground.start(&goal, Some(handoff.thread_id), Some(handoff.target));
                }
            }),
            is_speaking: Rc::new(move || {
                Self::upgrade(&speaking).is_some_and(|this| this.interaction_ref().voice.is_speaking())
            }),
            target_hint: Rc::new(move || {
                Self::upgrade(&hint).map(|this| this.core_ref().probe.current_target_hint()).unwrap_or_default()
            }),
            app_bundle_id: Rc::new(move |target: &ScreenTargetHint| {
                let this = Self::upgrade(&bundle)?;
                let workspace = &this.inner.platform.workspace;
                target
                    .process_id
                    .and_then(|pid| {
                        workspace
                            .running_apps()
                            .into_iter()
                            .find(|app| i64::from(pid) == app.process_id as i64)
                            .map(|app| app.id)
                    })
                    .or_else(|| {
                        this.spatial().and_then(|s| s.selection()).and_then(|s| s.window).map(|w| w.app_bundle_id)
                    })
                    .or_else(|| workspace.frontmost().map(|app| app.id))
            }),
            spatial_region_description: Rc::new(move || {
                Self::upgrade(&region)
                    .and_then(|this| this.spatial())
                    .and_then(|s| s.selection())
                    .map(|s| s.description())
            }),
        }
    }

    pub(super) fn set_buddy(&self, state: BuddyState) {
        self.core_ref().overlay.borrow_mut().buddy_state = state;
    }
}
