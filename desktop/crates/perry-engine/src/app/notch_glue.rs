use perry_contract::event::ShellEvent;
use perry_contract::state::SliceId;
use perry_contract::state::home::Selection;
use perry_contract::state::notch::PeekRowKind;
use perry_platform::displays::Display;
use perry_platform::geometry::Point;

use super::Engine;
use crate::maintenance::perf_log;
use crate::notch::panel;
use crate::notch::presence::PresenceEffect;
use crate::settings::SettingsPage;

impl Engine {
    fn now(&self) -> f64 {
        self.inner.epoch.elapsed().as_secs_f64()
    }

    fn display_for_panel(&self) -> Option<Display> {
        let displays = self.inner.platform.displays.list();
        let chosen = self.inner.panel.borrow().screen.clone();
        chosen
            .and_then(|id| displays.iter().find(|display| display.id == id).cloned())
            .or_else(|| self.display_under_pointer())
    }

    fn display_under_pointer(&self) -> Option<Display> {
        let displays = &self.inner.platform.displays;
        self.inner
            .platform
            .input
            .pointer_location()
            .and_then(|point| displays.screen_at(point))
            .or_else(|| displays.list().into_iter().next())
    }

    pub(super) fn notch_layout(&self) -> Option<panel::Layout> {
        let display = self.display_for_panel()?;
        let current = self.inner.notch.current();
        let onboarding = self.features().is_some_and(|features| features.onboarding.director().is_some());
        let panel = self.inner.panel.borrow();
        let layout = panel::layout(
            &display,
            current.as_ref(),
            self.inner.notch.shows_interaction(),
            &panel.expansion,
            onboarding,
        );
        self.inner.notch.set_frame(layout.visible);
        Some(layout)
    }

    pub(super) fn write_panel(&self) {
        let panel = self.inner.panel.borrow().clone();
        self.inner.store.write(SliceId::Notch, |app| {
            panel.expansion.write_slice(&mut app.notch);
            if let Some(layout) = panel.layout {
                app.notch.layout_mode = layout.mode;
                app.notch.panel_frame = layout.visible;
            }
        });
        let frame = panel.frame();
        self.core_ref().overlay.borrow_mut().panel_screen_frame = frame;
    }

    /// `showPanel()`.
    pub fn show_panel(&self) {
        self.show_panel_with(true, false);
    }

    /// `showPeek()`.
    pub fn show_peek(&self) {
        self.show_panel_with(false, true);
    }

    /// `showPanel(activate:peek:)`.
    pub fn show_panel_with(&self, activate: bool, peek: bool) {
        self.inner.home.prepare_conversation(self.core_ref().probe.presentation_target());
        self.present_prepared_panel(activate, peek);
    }

    pub(super) fn present_prepared_panel(&self, activate: bool, peek: bool) {
        self.inner.panel.borrow_mut().expansion.peeking = peek;
        let core = self.core_ref();
        if *self.inner.session.borrow().state() == crate::session::controller::SessionState::Idle
            && !core.foreground.supervisor_active()
            && !core.foreground.start_is_in_flight()
        {
            let target = self.inner.home.model().state().new_conversation_target.clone();
            if let Some(target) = target {
                core.probe.pin_invocation_target(Some(target));
            } else {
                core.probe.clear_invocation_target();
            }
        }
        self.inner.presence.borrow_mut().set_conversation_visible(true);
        self.write_presence();
        self.update_pill(|pill| pill.conversation_visible = true);
        if !self.inner.panel.borrow().is_visible() {
            self.inner.panel.borrow_mut().screen = self.display_under_pointer().map(|display| display.id);
        }
        let Some(layout) = self.notch_layout() else { return };
        if activate {
            let workspace = &self.inner.platform.workspace;
            let own = workspace.current_process_id();
            if let Some(frontmost) = workspace.frontmost().filter(|app| app.process_id != own) {
                self.inner.panel.borrow_mut().previous_frontmost = Some(frontmost);
            }
        }
        let screen = self.inner.panel.borrow().screen.clone();
        self.inner.panel.borrow_mut().show(layout);
        self.inner.shell.place_notch(layout.window);
        self.inner.shell.show_notch(screen.as_deref(), activate, peek);
        self.write_panel();
        perf_log::mark(if peek { "notch.peek_visible" } else { "panel.visible" });
    }

    /// `hidePanel()`.
    pub fn hide_panel(&self) {
        self.interaction_ref().talk.cancel_click();
        self.hide_surfaces();
    }

    /// `endPeek()`.
    pub fn end_peek(&self) {
        self.hide_surfaces();
    }

    fn hide_surfaces(&self) {
        self.core_ref().overlay.borrow_mut().panel_screen_frame = None;
        if self.inner.panel.borrow().is_visible() {
            let previous = self.inner.panel.borrow_mut().hide();
            self.inner.shell.hide_notch();
            let workspace = &self.inner.platform.workspace;
            let own = workspace.current_process_id();
            if let Some(previous) = previous
                && workspace.frontmost().is_some_and(|app| app.process_id == own)
                && previous.process_id != own
            {
                self.inner.shell.reactivate(&previous);
            }
        }
        self.inner.presence.borrow_mut().set_conversation_visible(false);
        self.write_presence();
        self.update_pill(|pill| pill.conversation_visible = false);
        self.write_panel();
    }

    pub(super) fn refresh_notch_layout(&self) {
        if !self.inner.panel.borrow().is_visible() {
            return;
        }
        let Some(layout) = self.notch_layout() else { return };
        self.inner.panel.borrow_mut().layout = Some(layout);
        self.inner.shell.place_notch(layout.window);
        self.write_panel();
    }

    fn cancel_notch_confirmations(&self) {
        self.inner.confirmation_cancel.borrow().cancel();
        if let Some(offer) = self.inner.task_offer.borrow_mut().take() {
            offer.cancel();
        }
    }

    /// `collapseNotch()`.
    pub fn collapse_notch(&self) {
        self.inner.notch.dismiss_current();
        self.cancel_notch_confirmations();
        self.hide_panel();
    }

    /// `showWorkspace()`.
    pub fn show_workspace(&self) {
        self.inner.notch.dismiss_current();
        self.cancel_notch_confirmations();
        self.inner.notch.set_shows_interaction(false);
        self.show_panel();
    }

    pub(super) fn screen_layout_changed(&self) {
        if !self.maintenance().is_idle() {
            return;
        }
        self.refresh_notch_layout();
        self.inner.presence.borrow_mut().screen_layout_changed();
        self.write_presence();
    }

    pub(super) fn focus_without_activating(&self) {
        if self.inner.panel.borrow().is_visible() {
            self.inner.shell.focus_notch_without_activating();
        }
    }

    /// `toggleSession()`.
    pub fn toggle_session(&self) {
        perf_log::mark("invoke.keydown");
        if *self.inner.session.borrow().state() == crate::session::controller::SessionState::Idle {
            self.wake(true);
        } else {
            self.dismiss();
        }
    }

    fn hover_peek(&self) -> bool {
        crate::preferences::NOTCH_HOVER_PEEK.get(self.inner.platform.defaults.as_ref())
    }

    pub(super) fn write_presence(&self) {
        let enabled = crate::preferences::NOTCH_STATUS_ENABLED.get(self.inner.platform.defaults.as_ref());
        let eyes = self.inner.presence.borrow().shows_resting_eyes(enabled);
        self.inner.store.write(SliceId::Notch, |app| app.notch.resting_eyes = eyes);
    }

    fn run_presence(&self, effects: Vec<PresenceEffect>) {
        for effect in effects {
            match effect {
                PresenceEffect::ShowPeek => self.show_peek(),
                PresenceEffect::EndPeek => {
                    if self.end_preview() {
                        self.inner.presence.borrow_mut().preview_ended();
                    }
                }
                PresenceEffect::FocusPeek => self.focus_without_activating(),
                PresenceEffect::OpenConversation => self.show_panel(),
                PresenceEffect::CloseHome => self.inner.home.close_home(),
                PresenceEffect::OpenHome => self.inner.home.open_home(None),
                PresenceEffect::DismissConversation => self.collapse_notch(),
            }
        }
        self.reschedule_hover_deadline();
        self.write_presence();
    }

    fn end_preview(&self) -> bool {
        let panel = self.inner.panel.borrow().clone();
        let interacting = self.inner.notch.shows_interaction()
            && self
                .inner
                .notch
                .current()
                .is_some_and(|entry| entry.priority != perry_contract::card::NotchPriority::Activity);
        if !panel.is_visible() || !panel.expansion.peeking || panel.expansion.peek_thread.is_some() || interacting {
            return false;
        }
        self.end_peek();
        true
    }

    pub(super) fn reschedule_hover_deadline(&self) {
        if let Some(timer) = self.inner.hover_timer.borrow_mut().take() {
            timer.abort();
        }
        let Some(deadline) = self.inner.presence.borrow().pending_deadline() else { return };
        let delay = (deadline - self.now()).max(0.0);
        let weak = self.weak();
        let timer = tokio::task::spawn_local(async move {
            tokio::time::sleep(std::time::Duration::from_secs_f64(delay)).await;
            let Some(this) = Self::upgrade(&weak) else { return };
            this.inner.hover_timer.borrow_mut().take();
            let now = this.now();
            let hover_peek = this.hover_peek();
            let effects = this.inner.presence.borrow_mut().deadline_reached(hover_peek, now);
            this.run_presence(effects);
        });
        *self.inner.hover_timer.borrow_mut() = Some(timer);
    }

    fn pointer_moved(&self, point: Point) {
        self.place_overlay_pointer(point);
        let displays = self.inner.platform.displays.list();
        let peek_frame = self.inner.panel.borrow().frame();
        let (hover_peek, now) = (self.hover_peek(), self.now());
        let effects = self.inner.presence.borrow_mut().pointer_moved(point, &displays, peek_frame, hover_peek, now);
        if !effects.is_empty() || self.inner.presence.borrow().pending_deadline().is_some() {
            self.run_presence(effects);
        }
    }

    pub(super) fn place_overlay_pointer(&self, point: Point) {
        let overlay = &self.core_ref().overlay;
        let placed = {
            let state = overlay.borrow();
            state.pointer_on_screen && state.pointer_position == point
        };
        if !placed {
            let mut state = overlay.borrow_mut();
            state.pointer_position = point;
            state.pointer_on_screen = true;
        }
    }

    fn open_peek_row(&self, id: &str) {
        let Some(row) = self.inner.store.read(|state| state.notch.peek_rows.iter().find(|row| row.id == id).cloned())
        else {
            return;
        };
        let model = self.inner.home.model();
        match row.kind {
            PeekRowKind::NeedsYou => self.inner.notch.set_shows_interaction(true),
            PeekRowKind::Setup => {
                self.inner.panel.borrow_mut().expansion.peeking = false;
                self.features_ref().onboarding.run(false);
            }
            PeekRowKind::Task { .. } => {
                let thread = uuid::Uuid::parse_str(&row.id).ok().filter(|id| model.state().thread(*id).is_some());
                if let Some(thread) = thread {
                    self.inner.panel.borrow_mut().expansion.peek_thread = Some(thread);
                    self.write_panel();
                    self.focus_without_activating();
                    return;
                }
                model.update(|state| state.sidebar_selection = Some(Selection::Tasks));
            }
            PeekRowKind::Perry | PeekRowKind::Suggestion => return,
        }
        self.show_panel();
    }

    fn expand_peek(&self) {
        let thread = self.inner.panel.borrow_mut().expansion.peek_thread.take();
        if let Some(id) = thread {
            self.inner.home.model().update(|state| state.sidebar_selection = Some(Selection::Thread { id }));
        }
        self.show_panel();
    }

    fn open_peek_settings(&self, page: SettingsPage) {
        self.inner.panel.borrow_mut().expansion.peek_thread = None;
        self.open_settings(page);
        self.show_panel();
    }

    pub(super) fn route_notch(&self, event: &ShellEvent) -> bool {
        match event {
            ShellEvent::PointerMoved { point, .. } => self.pointer_moved(*point),
            ShellEvent::GlobalClick { point } => {
                self.core_ref().overlay.borrow_mut().dismiss_marks(*point);
                let displays = self.inner.platform.displays.list();
                let effects = self.inner.presence.borrow_mut().mouse_down(*point, &displays);
                self.run_presence(effects);
            }
            ShellEvent::Escape => {
                let visible = self.inner.panel.borrow().is_visible();
                let effect = self.inner.presence.borrow_mut().escape(visible);
                self.run_presence(effect.into_iter().collect());
            }
            ShellEvent::ToggleNotch => {
                let effect = self.inner.presence.borrow().toggle_home();
                self.run_presence(vec![effect]);
            }
            ShellEvent::OpenHotkey | ShellEvent::TypeGesture => self.inner.home.open_home(None),
            ShellEvent::Select { selection: Some(Selection::Tasks) } => {
                self.inner.home.open_home(Some(Selection::Tasks))
            }
            ShellEvent::ToggleSession => self.toggle_session(),
            ShellEvent::PeekOpen { row } => {
                self.inner.presence.borrow_mut().engaged();
                self.open_peek_row(row);
            }
            ShellEvent::PeekExpand => self.expand_peek(),
            ShellEvent::PeekSettings | ShellEvent::PeekApps => self.open_peek_settings(SettingsPage::General),
            ShellEvent::PeekBack => {
                self.inner.panel.borrow_mut().expansion.peek_thread = None;
                self.write_panel();
            }
            ShellEvent::MeasureWorkspace { height } => {
                use perry_overlay::notch_layout::Workspace;
                let workspace = match (&self.inner.home.model().state().sidebar_selection, height) {
                    (None, Some(h)) => Workspace::Home(*h),
                    (Some(Selection::Settings), Some(h)) => Workspace::Settings(*h),
                    _ => Workspace::Other,
                };
                self.inner.panel.borrow_mut().expansion.workspace = workspace;
                self.refresh_notch_layout();
            }
            ShellEvent::MeasurePeek { height } => {
                self.inner.panel.borrow_mut().expansion.peek_height = Some(*height);
                self.refresh_notch_layout();
            }
            ShellEvent::MeasureOnboarding { height } => {
                self.inner.panel.borrow_mut().expansion.onboarding_height = *height;
                self.refresh_notch_layout();
            }
            ShellEvent::MeasureEntry { id, height } => {
                self.inner.notch.measure(*id, *height);
                self.refresh_notch_layout();
            }
            ShellEvent::ShowInteraction => {
                self.inner.notch.set_shows_interaction(true);
                self.refresh_notch_layout();
            }
            ShellEvent::CollapseNotch => self.collapse_notch(),
            ShellEvent::ShowWorkspace => self.show_workspace(),
            ShellEvent::OpenConversation => self.show_panel(),
            ShellEvent::OpenStatusLine { id } => {
                let route = self
                    .inner
                    .pill
                    .borrow()
                    .line
                    .as_ref()
                    .filter(|(line, _)| line.id == *id)
                    .map(|(_, route)| route.clone());
                if let Some(route) = route {
                    self.inner.home.open_home(Some(route));
                }
            }
            ShellEvent::DismissCurrent => {
                self.inner.notch.dismiss_current();
                self.refresh_notch_layout();
            }
            ShellEvent::DisplaysChanged => self.screen_layout_changed(),
            _ => return false,
        }
        true
    }
}
