//! `RoutineOffer`: after the first task that used the screen, offer once to learn a routine.

use std::rc::Rc;

pub const TITLE: &str = "Show me one thing you do often.";
pub const BODY: &str = "Do it once while I watch. I’ll write down the steps. You check them before I save anything.";
pub const FOOTNOTE: &str = "Works best for steps inside one app window. I can’t see passwords.";

pub struct RoutineOffer {
    is_onboarding: Rc<dyn Fn() -> bool>,
    was_offered: Rc<dyn Fn() -> bool>,
    mark_offered: Rc<dyn Fn()>,
    present: Rc<dyn Fn()>,
}

impl RoutineOffer {
    pub fn new(
        is_onboarding: Rc<dyn Fn() -> bool>,
        was_offered: Rc<dyn Fn() -> bool>,
        mark_offered: Rc<dyn Fn()>,
        present: Rc<dyn Fn()>,
    ) -> Self {
        Self { is_onboarding, was_offered, mark_offered, present }
    }

    pub fn task_finished(&self, used_gui: bool) {
        if !used_gui || (self.is_onboarding)() || (self.was_offered)() {
            return;
        }
        (self.mark_offered)();
        (self.present)();
    }
}
