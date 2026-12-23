use std::cell::{Cell, RefCell};
use std::rc::Rc;

use perry_contract::card::ButtonRole;
use perry_engine::notch::dialog::{Action, DialogBinding, DialogSpec, NotchDialog};
use perry_engine::notch::presentation::NotchPresentation;

fn counter() -> Rc<Cell<u32>> {
    Rc::new(Cell::new(0))
}

fn bump(count: &Rc<Cell<u32>>) -> impl Fn() + 'static {
    let count = count.clone();
    move || count.set(count.get() + 1)
}

fn dialog(
    title: &str,
    action: &str,
    runs: &Rc<Cell<u32>>,
    clears: &Rc<Cell<u32>>,
    presentation: &NotchPresentation,
) -> Rc<NotchDialog> {
    let mut spec = DialogSpec::new(title, vec![Action::new(action, Some(ButtonRole::Destructive), bump(runs))]);
    spec.on_clear_source = Rc::new(bump(clears));
    NotchDialog::new(spec, presentation)
}

#[test]
fn test_action_runs_once_and_clears_source() {
    let presentation = NotchPresentation::new();
    let (runs, clears) = (counter(), counter());
    let dialog =
        dialog("Delete this task and its workspace?", "Delete task and workspace", &runs, &clears, &presentation);
    dialog.present();
    assert_eq!(presentation.current().map(|entry| entry.id), Some(dialog.id));
    dialog.select(0);
    dialog.select(0);
    assert_eq!(runs.get(), 1);
    assert_eq!(clears.get(), 1);
    assert!(!presentation.contains(dialog.id));
}

#[test]
fn test_cancel_runs_no_action() {
    let presentation = NotchPresentation::new();
    let (runs, clears) = (counter(), counter());
    let dialog = dialog("Discard this saved request?", "Discard request", &runs, &clears, &presentation);
    dialog.present();
    dialog.cancel();
    dialog.select(0);
    assert_eq!(runs.get(), 0);
    assert_eq!(clears.get(), 1);
    assert!(presentation.current().is_none());
}

#[test]
fn test_navigation_dismissal_cancels_without_action() {
    let presentation = NotchPresentation::new();
    let (runs, clears) = (counter(), counter());
    let dialog = dialog("Disconnect?", "Disconnect", &runs, &clears, &presentation);
    dialog.present();
    presentation.dismiss_current();
    assert_eq!(runs.get(), 0);
    assert_eq!(clears.get(), 1);
    assert!(!presentation.contains(dialog.id));
}

#[test]
fn test_ok_only_dialog_resolves_through_cancel() {
    let presentation = NotchPresentation::new();
    let clears = counter();
    let mut spec = DialogSpec::new("Perry could not save that setting", vec![]);
    spec.message = Some("disk full".into());
    spec.cancel_title = "OK".into();
    spec.on_clear_source = Rc::new(bump(&clears));
    let dialog = NotchDialog::new(spec, &presentation);
    dialog.present();
    assert_eq!(presentation.current().map(|entry| entry.id), Some(dialog.id));
    dialog.cancel();
    assert_eq!(clears.get(), 1);
    assert!(presentation.current().is_none());
}

struct DialogSource {
    presentation: NotchPresentation,
    confirming: Rc<Cell<bool>>,
    error: Rc<RefCell<Option<String>>>,
    confirm: DialogBinding,
    failure: DialogBinding,
}

impl DialogSource {
    fn new(presentation: &NotchPresentation) -> Self {
        Self {
            presentation: presentation.clone(),
            confirming: Rc::new(Cell::new(false)),
            error: Rc::new(RefCell::new(None)),
            confirm: DialogBinding::new(),
            failure: DialogBinding::new(),
        }
    }

    fn open(&self) {
        self.confirming.set(true);
        let confirming = self.confirming.clone();
        self.confirm.changed(true, || {
            let mut spec = DialogSpec::new("Confirm", vec![]);
            spec.on_clear_source = Rc::new(move || confirming.set(false));
            Some(NotchDialog::new(spec, &self.presentation))
        });
    }

    fn fail(&self) {
        *self.error.borrow_mut() = Some("The operation failed".into());
        let error = self.error.clone();
        self.failure.changed(true, || {
            let mut spec = DialogSpec::new("Could not save", vec![]);
            spec.cancel_title = "OK".into();
            spec.on_clear_source = Rc::new(move || *error.borrow_mut() = None);
            Some(NotchDialog::new(spec, &self.presentation))
        });
    }
}

#[test]
fn test_source_state_survives_dialog_and_presents_later_failure() {
    let presentation = NotchPresentation::new();
    let source = DialogSource::new(&presentation);
    source.open();
    let confirmation = presentation.current().expect("the confirmation").id;
    assert!(presentation.current().is_some_and(|entry| entry.preserves_workspace));
    presentation.dismiss_current();
    assert!(presentation.current().is_none());
    assert!(!source.confirming.get());
    source.fail();
    assert!(presentation.current().is_some());
    assert_ne!(presentation.current().map(|entry| entry.id), Some(confirmation));
    assert_eq!(source.error.borrow().as_deref(), Some("The operation failed"));
}
