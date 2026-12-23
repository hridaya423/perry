use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock, mpsc};
use std::time::Duration;

use ::windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use ::windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
use ::windows::Win32::System::Threading::GetCurrentThreadId;
use ::windows::Win32::UI::Accessibility::{
    CUIAutomation, ExpandCollapseState_Expanded, HWINEVENTHOOK, IUIAutomation, IUIAutomation2, IUIAutomationElement,
    IUIAutomationExpandCollapsePattern, IUIAutomationTextPattern, IUIAutomationValuePattern, SetWinEventHook,
    TextPatternRangeEndpoint_End, TextPatternRangeEndpoint_Start, TreeScope_Children, TreeScope_Descendants,
    UIA_ExpandCollapsePatternId, UIA_TextPatternId, UIA_ValuePatternId, UnhookWinEvent,
};
use ::windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, EVENT_SYSTEM_FOREGROUND, GA_ROOT, GetAncestor, GetMessageW, MSG, PostThreadMessageW, SetTimer,
    WINEVENT_OUTOFCONTEXT, WM_QUIT, WM_TIMER, WindowFromPoint,
};
use ::windows::core::{BSTR, Interface};

use super::roles::{UIA_MENU, UIA_MENU_BAR, UIA_MENU_ITEM, uia_is_editable, uia_role};
use super::{
    Accessibility, AppChange, FocusedElement, JobQueue, MenuItem, NearbyElement, app_changes,
    neighbourhood,
};
use crate::geometry::Point;
use crate::displays::windows::{PhysicalPixels, desktop_layout, rect};
use crate::service::{Events, ServiceError, ServiceResult};
use crate::session_monitor::Subscribers;
use crate::text_insertion::SECURE_FIELD;
use crate::workspace::windows::{
    NativeWindow, app_ref, app_windows, foreground_window, native_window, process_identity,
};
use crate::workspace::{AppRef, ProtectedCheck, guard};

const CALL_TIMEOUT: Duration = Duration::from_secs(3);
const TEXT_LIMIT: i32 = 1 << 20;

/// The UI Automation client and the DPI awareness its thread keeps for life,
/// so every COM object is created, used and released on one multithreaded
/// apartment and every rectangle comes back in physical pixels.
struct Uia {
    automation: IUIAutomation,
    _physical: PhysicalPixels,
}

fn start_worker() -> ServiceResult<JobQueue<Uia>> {
    JobQueue::start("perry-ui-automation", CALL_TIMEOUT, || {
        let physical = PhysicalPixels::enter();
        // SAFETY: joins this thread to the multithreaded apartment for its whole life; every COM object is created
        // and released on this thread.
        let automation: IUIAutomation = unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).map_err(failed)?
        };
        if let Ok(timeouts) = automation.cast::<IUIAutomation2>() {
            // SAFETY: plain setters on a live interface.
            unsafe {
                let _ = timeouts.SetConnectionTimeout(1000);
                let _ = timeouts.SetTransactionTimeout(1000);
            }
        }
        Ok(Uia { automation, _physical: physical })
    })
}

fn failed(error: ::windows::core::Error) -> ServiceError {
    ServiceError::Failed(error.message())
}

/// The focused element's facts, copied off the UI Automation thread.
#[derive(Debug, Clone)]
pub(crate) struct Focus {
    pub(crate) process_id: u32,
    pub(crate) control_type: i32,
    pub(crate) name: String,
    pub(crate) bounds: RECT,
    pub(crate) is_password: bool,
    pub(crate) value_writable: Option<bool>,
    pub(crate) has_text: bool,
    pub(crate) focusable: bool,
}

impl Focus {
    pub(crate) fn editable(&self) -> bool {
        uia_is_editable(self.control_type, self.value_writable, self.has_text, self.focusable)
    }
}

/// The top-level window `element` sits in: the root of the nearest window handle at or above it.
fn element_window(automation: &IUIAutomation, element: &IUIAutomationElement) -> Option<HWND> {
    // SAFETY: COM calls on interfaces this thread owns and a window query on handles they return.
    unsafe {
        let walker = automation.ControlViewWalker().ok()?;
        let root = automation.GetRootElement().ok()?;
        let mut current = Some(element.clone());
        for _ in 0..64 {
            let node = current?;
            if automation.CompareElements(&node, &root).is_ok_and(|same| same.as_bool()) {
                return None;
            }
            if let Ok(handle) = node.CurrentNativeWindowHandle()
                && !handle.is_invalid()
            {
                return Some(GetAncestor(handle, GA_ROOT));
            }
            current = walker.GetParentElement(&node).ok();
        }
        None
    }
}

/// Refuses `element` when its own process, or the top-level window it sits in, belongs to a
/// protected app or cannot be identified. Runs on the thread that then reads or writes it.
fn guard_element(
    automation: &IUIAutomation,
    element: &IUIAutomationElement,
    protected: &ProtectedCheck,
) -> ServiceResult<u32> {
    // SAFETY: a property read on an interface this thread owns.
    let process_id = unsafe { element.CurrentProcessId() }
        .map_err(|_| ServiceError::Denied("Perry could not tell which app owns this element".into()))?
        as u32;
    let window = element_window(automation, element).and_then(native_window);
    if let Some(window) = &window {
        guard(&window.identity(), protected)?;
    }
    let title = window.map(|window| window.title).unwrap_or_default();
    guard(&process_identity(process_id, &title), protected)?;
    Ok(process_id)
}

fn is_password(element: &IUIAutomationElement) -> bool {
    // SAFETY: a property read on an interface this thread owns; an unreadable answer counts as a password field.
    unsafe { element.CurrentIsPassword().map(|flag| flag.as_bool()).unwrap_or(true) }
}

fn focused(automation: &IUIAutomation, protected: &ProtectedCheck) -> ServiceResult<IUIAutomationElement> {
    // SAFETY: a COM call on an interface this thread owns.
    let element = unsafe { automation.GetFocusedElement() }.map_err(failed)?;
    guard_element(automation, &element, protected)?;
    Ok(element)
}

fn facts(element: &IUIAutomationElement) -> ServiceResult<Focus> {
    // SAFETY: COM calls on interfaces this thread owns; every result is checked.
    unsafe {
        let value = element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId).ok();
        Ok(Focus {
            process_id: element.CurrentProcessId().map_err(failed)? as u32,
            control_type: element.CurrentControlType().map_err(failed)?.0,
            name: element.CurrentName().map(|name| name.to_string()).unwrap_or_default(),
            bounds: element.CurrentBoundingRectangle().unwrap_or_default(),
            is_password: is_password(element),
            value_writable: value
                .as_ref()
                .map(|value| !value.CurrentIsReadOnly().map(|flag| flag.as_bool()).unwrap_or(true)),
            has_text: element.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId).is_ok(),
            focusable: element.CurrentIsKeyboardFocusable().map(|flag| flag.as_bool()).unwrap_or(false),
        })
    }
}

fn focus(automation: &IUIAutomation, protected: &ProtectedCheck) -> ServiceResult<Focus> {
    facts(&focused(automation, protected)?)
}

fn value_of(element: &IUIAutomationElement) -> ServiceResult<Option<String>> {
    if is_password(element) {
        return Err(ServiceError::Denied("Perry does not read password fields".into()));
    }
    // SAFETY: COM calls on interfaces this thread owns; every result is checked.
    unsafe {
        if let Ok(value) = element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) {
            return Ok(value.CurrentValue().ok().map(|value| value.to_string()));
        }
        if let Ok(text) = element.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) {
            return Ok(text
                .DocumentRange()
                .and_then(|range| range.GetText(TEXT_LIMIT))
                .ok()
                .map(|text| text.to_string()));
        }
        Ok(None)
    }
}

/// Sets `element`'s value through `ValuePattern`, refusing password fields.
fn set_value_of(element: &IUIAutomationElement, text: &str) -> ServiceResult<()> {
    if is_password(element) {
        return Err(ServiceError::Denied("Perry does not type into password fields".into()));
    }
    // SAFETY: COM calls on interfaces this thread owns; every result is checked.
    unsafe {
        let value = element
            .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            .map_err(|_| ServiceError::NotAvailable("this field has no settable value".into()))?;
        if value.CurrentIsReadOnly().map(|flag| flag.as_bool()).unwrap_or(true) {
            return Err(ServiceError::Failed("this field is read-only".into()));
        }
        value.SetValue(&BSTR::from(text)).map_err(failed)
    }
}

/// Dictation's first choice, on one element: when the focused field is writable and empty, sets
/// its value and reads it back. `Ok(false)` when this way does not apply. Classic Win32 and
/// WinForms edit controls take `SetValue` as `WM_SETTEXT`, which a multiline edit control
/// reports to its app with no `EN_CHANGE`, so the app never learns of the text; those are pasted.
fn fill_empty(automation: &IUIAutomation, protected: &ProtectedCheck, text: &str) -> ServiceResult<bool> {
    let element = focused(automation, protected)?;
    if is_password(&element) {
        return Err(ServiceError::Denied(SECURE_FIELD.into()));
    }
    // SAFETY: a property read on an element this thread owns.
    let framework = unsafe { element.CurrentFrameworkId() }.map(|id| id.to_string()).unwrap_or_default();
    if matches!(framework.as_str(), "Win32" | "WinForm") {
        return Ok(false);
    }
    if facts(&element)?.value_writable != Some(true) || !value_of(&element)?.unwrap_or_default().is_empty() {
        return Ok(false);
    }
    if set_value_of(&element, text).is_err() {
        return Ok(false);
    }
    let filled = value_of(&element)?.as_deref() == Some(text);
    if filled {
        caret_to_end(&element);
    }
    Ok(filled)
}

/// `SetValue` leaves the caret at the start of the field; typing or dictating next would land
/// before the text. Selecting the empty range at the document's end puts the caret after it.
fn caret_to_end(element: &IUIAutomationElement) {
    // SAFETY: a pattern query and text range calls on interfaces this thread owns; failures leave the caret.
    unsafe {
        let Ok(pattern) = element.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) else { return };
        let Ok(range) = pattern.DocumentRange() else { return };
        if range.MoveEndpointByRange(TextPatternRangeEndpoint_Start, &range, TextPatternRangeEndpoint_End).is_ok() {
            let _ = range.Select();
        }
    }
}

fn children(automation: &IUIAutomation, element: &IUIAutomationElement, deep: bool) -> Vec<IUIAutomationElement> {
    // SAFETY: COM calls on interfaces this thread owns; failures give an empty list.
    unsafe {
        let Ok(condition) = automation.CreateTrueCondition() else { return Vec::new() };
        let scope = if deep { TreeScope_Descendants } else { TreeScope_Children };
        let Ok(found) = element.FindAll(scope, &condition) else { return Vec::new() };
        (0..found.Length().unwrap_or(0)).filter_map(|index| found.GetElement(index).ok()).collect()
    }
}

fn control_type(element: &IUIAutomationElement) -> i32 {
    // SAFETY: a property read on an interface this thread owns.
    unsafe { element.CurrentControlType().map(|kind| kind.0).unwrap_or(0) }
}

fn name(element: &IUIAutomationElement) -> String {
    // SAFETY: a property read on an interface this thread owns.
    unsafe { element.CurrentName().map(|name| name.to_string()).unwrap_or_default() }
}

fn expanded(element: &IUIAutomationElement) -> bool {
    // SAFETY: a pattern query and a property read on interfaces this thread owns.
    unsafe {
        element
            .GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId)
            .and_then(|pattern| pattern.CurrentExpandCollapseState())
            .is_ok_and(|state| state == ExpandCollapseState_Expanded)
    }
}

fn process_of(element: &IUIAutomationElement) -> u32 {
    // SAFETY: a property read on an interface this thread owns.
    unsafe { element.CurrentProcessId().unwrap_or(0) as u32 }
}

/// What `elements_at` reads of one element on the UI Automation thread. Elements are told apart
/// by these facts, since COM pointers to one element differ between calls.
#[derive(Debug, Clone, PartialEq)]
struct Described {
    control_type: i32,
    name: String,
    bounds: (i32, i32, i32, i32),
    is_password: bool,
}

fn described(element: &IUIAutomationElement) -> Described {
    // SAFETY: property reads on an interface this thread owns.
    let (bounds, is_password) = unsafe {
        (
            element.CurrentBoundingRectangle().unwrap_or_default(),
            element.CurrentIsPassword().map(|flag| flag.as_bool()).unwrap_or(true),
        )
    };
    Described {
        control_type: control_type(element),
        name: name(element),
        bounds: (bounds.left, bounds.top, bounds.right, bounds.bottom),
        is_password,
    }
}

/// `LocalTalkObserver.elementIndex` over UI Automation: the element at `point` (physical pixels),
/// its control-view parent, and their children. The window under the point is the one checked.
fn nearby(
    automation: &IUIAutomation,
    point: POINT,
    process_id: u32,
    protected: &ProtectedCheck,
) -> ServiceResult<Vec<Described>> {
    // SAFETY: plain window queries at a point.
    let top = unsafe { GetAncestor(WindowFromPoint(point), GA_ROOT) };
    let window = native_window(top).ok_or_else(|| ServiceError::NotAvailable("no window is at that point".into()))?;
    if window.process_id != process_id {
        return Err(ServiceError::NotAvailable("another window is in front at that point".into()));
    }
    guard(&window.identity(), protected)?;
    // SAFETY: COM calls on interfaces this thread owns; every result is checked.
    let (hit, parent, root) = unsafe {
        let hit = automation.ElementFromPoint(point).map_err(failed)?;
        let walker = automation.ControlViewWalker().map_err(failed)?;
        (hit.clone(), walker.GetParentElement(&hit).ok(), automation.GetRootElement().map_err(failed)?)
    };
    if guard_element(automation, &hit, protected)? != process_id {
        return Err(ServiceError::NotAvailable("another window is in front at that point".into()));
    }
    let parent_is_desktop = match &parent {
        None => true,
        // SAFETY: an identity comparison of two live elements on this thread.
        Some(parent) => unsafe { automation.CompareElements(parent, &root) }.is_ok_and(|same| same.as_bool()),
    };
    let parent = parent.filter(|parent| process_of(parent) == process_id);
    let pairs = |element: &IUIAutomationElement| (described(element), element.clone());
    let order = neighbourhood(
        Keyed(pairs(&hit)),
        parent.as_ref().map(|parent| Keyed(pairs(parent))),
        parent_is_desktop,
        |node: &Keyed| children(automation, &node.0.1, false).iter().map(|child| Keyed(pairs(child))).collect(),
    );
    Ok(order.into_iter().map(|node| node.0.0).collect())
}

/// An element with its facts, compared by the facts alone.
#[derive(Clone)]
struct Keyed((Described, IUIAutomationElement));

impl PartialEq for Keyed {
    fn eq(&self, other: &Self) -> bool {
        self.0.0 == other.0.0
    }
}

/// `MenuBarReader.elements`: the menu bar's items, and the items of the one that is open.
/// Win32 menus show an open menu as a top-level `Menu` of the same process; one is read only
/// when `window` is in front, since only the window in front can have a menu open.
fn menu(automation: &IUIAutomation, window: HWND, process_id: u32, in_front: bool) -> ServiceResult<Vec<MenuItem>> {
    // SAFETY: COM calls on interfaces this thread owns; every result is checked.
    let (root, desktop) = unsafe {
        (automation.ElementFromHandle(window).map_err(failed)?, automation.GetRootElement().map_err(failed)?)
    };
    let Some(bar) = children(automation, &root, false).into_iter().find(|child| control_type(child) == UIA_MENU_BAR)
    else {
        return Ok(Vec::new());
    };
    let open_menus: Vec<IUIAutomationElement> = children(automation, &desktop, false)
        .into_iter()
        .filter(|candidate| in_front && control_type(candidate) == UIA_MENU && process_of(candidate) == process_id)
        .collect();
    Ok(children(automation, &bar, false)
        .into_iter()
        .filter(|item| control_type(item) == UIA_MENU_ITEM)
        .filter_map(|item| {
            let title = name(&item);
            if title.is_empty() {
                return None;
            }
            let children = if expanded(&item) {
                let inline = children(automation, &item, true);
                let source = if inline.is_empty() {
                    open_menus.iter().flat_map(|open| children(automation, open, false)).collect()
                } else {
                    inline
                };
                source
                    .iter()
                    .filter(|entry| control_type(entry) == UIA_MENU_ITEM)
                    .map(name)
                    .filter(|label| !label.is_empty())
                    .map(|title| MenuItem { title, children: Vec::new() })
                    .collect()
            } else {
                Vec::new()
            };
            Some(MenuItem { title, children })
        })
        .collect())
}

struct Watch {
    subscribers: Arc<Subscribers<AppChange>>,
    front: Option<u32>,
    known: Vec<AppRef>,
}

thread_local! {
    static WATCH: RefCell<Option<Watch>> = const { RefCell::new(None) };
}

unsafe extern "system" fn foreground_changed(_: HWINEVENTHOOK, _: u32, window: HWND, _: i32, _: i32, _: u32, _: u32) {
    let Some(native) = native_window(window) else { return };
    WATCH.with(|slot| {
        if let Some(watch) = slot.borrow_mut().as_mut()
            && watch.front != Some(native.process_id)
        {
            watch.front = Some(native.process_id);
            watch.subscribers.send(AppChange::Activated(app_ref(native.process_id)));
        }
    });
}

fn running() -> Vec<AppRef> {
    let mut apps: Vec<AppRef> = Vec::new();
    for window in app_windows() {
        if !apps.iter().any(|app| app.process_id == window.process_id) {
            apps.push(app_ref(window.process_id));
        }
    }
    apps
}

fn watch(subscribers: Arc<Subscribers<AppChange>>, ready: mpsc::Sender<u32>) {
    let _physical = PhysicalPixels::enter();
    WATCH.with(|slot| *slot.borrow_mut() = Some(Watch { subscribers, front: None, known: running() }));
    // SAFETY: an out-of-context hook delivered to this thread's message loop; it is removed before the thread ends.
    // The timer has no window, so WM_TIMER arrives in the loop below.
    let hook = unsafe {
        let hook = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(foreground_changed),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
        SetTimer(None, 0, 2000, None);
        hook
    };
    // SAFETY: returns this thread's id.
    let _ = ready.send(unsafe { GetCurrentThreadId() });
    let mut message = MSG::default();
    // SAFETY: a standard message loop on this thread; it ends on WM_QUIT or an error.
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
        if message.message == WM_TIMER {
            let now = running();
            WATCH.with(|slot| {
                if let Some(watch) = slot.borrow_mut().as_mut() {
                    for change in app_changes(&watch.known, &now) {
                        watch.subscribers.send(change);
                    }
                    watch.known = now;
                }
            });
        }
        // SAFETY: dispatches a message this thread's loop received.
        unsafe { DispatchMessageW(&message) };
    }
    // SAFETY: removes the hook installed above.
    let _ = unsafe { UnhookWinEvent(hook) };
}

/// UI Automation on its own thread, with a one-second transaction timeout.
/// Reads of a protected app's window are refused with [`ServiceError::Denied`],
/// and password fields, and fields whose password flag cannot be read, are
/// never read or written. Each read or write checks the element it acts on,
/// inside the same job: its own process and the top-level window it sits in.
/// A job whose caller stopped waiting is dropped unrun. App changes come from
/// a foreground WinEvent hook and a two-second check of the running apps.
pub struct SystemAccessibility {
    worker: JobQueue<Uia>,
    protected: ProtectedCheck,
    subscribers: Arc<Subscribers<AppChange>>,
    watcher: OnceLock<u32>,
}

impl SystemAccessibility {
    pub fn start(protected: ProtectedCheck) -> ServiceResult<Self> {
        Ok(Self {
            worker: start_worker()?,
            protected,
            subscribers: Arc::new(Subscribers::default()),
            watcher: OnceLock::new(),
        })
    }

    /// The foreground window, refused when it belongs to a protected app.
    pub(crate) fn readable_foreground(&self) -> ServiceResult<NativeWindow> {
        let window = foreground_window().ok_or_else(|| ServiceError::NotAvailable("no window is in front".into()))?;
        guard(&window.identity(), &self.protected)?;
        Ok(window)
    }

    pub(crate) fn focus(&self) -> ServiceResult<Focus> {
        self.readable_foreground()?;
        let protected = self.protected.clone();
        self.worker.run(move |uia| focus(&uia.automation, &protected))
    }

    fn set_value(&self, text: &str) -> ServiceResult<()> {
        self.readable_foreground()?;
        let (protected, text) = (self.protected.clone(), text.to_owned());
        self.worker.run(move |uia| set_value_of(&focused(&uia.automation, &protected)?, &text))
    }

    /// Sets an empty writable focused field to `text` and checks it took. A
    /// timeout is an error, never `Ok(false)`, so a caller never falls back to
    /// pasting while the value may still land.
    pub(crate) fn fill_empty(&self, text: &str) -> ServiceResult<bool> {
        self.readable_foreground()?;
        let (protected, text) = (self.protected.clone(), text.to_owned());
        self.worker.run(move |uia| fill_empty(&uia.automation, &protected, &text))
    }
}

impl Drop for SystemAccessibility {
    fn drop(&mut self) {
        if let Some(thread) = self.watcher.get() {
            // SAFETY: asks the watcher thread to leave its loop.
            let _ = unsafe { PostThreadMessageW(*thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
        }
    }
}

impl Accessibility for SystemAccessibility {
    fn focused_element(&self) -> ServiceResult<Option<FocusedElement>> {
        let focus = match self.focus() {
            Ok(focus) => focus,
            Err(ServiceError::NotAvailable(_)) => return Ok(None),
            Err(error) => return Err(error),
        };
        let frame = rect(focus.bounds);
        Ok(Some(FocusedElement {
            app: app_ref(focus.process_id),
            role: uia_role(focus.control_type).to_owned(),
            label: Some(focus.name.clone()).filter(|name| !name.is_empty()),
            frame: (frame.width > 0.0 && frame.height > 0.0).then(|| desktop_layout().to_logical_rect(frame)),
            is_editable: focus.editable(),
            is_secure: focus.is_password,
        }))
    }

    fn focused_value(&self) -> ServiceResult<Option<String>> {
        self.readable_foreground()?;
        let protected = self.protected.clone();
        self.worker.run(move |uia| value_of(&focused(&uia.automation, &protected)?))
    }

    fn set_focused_value(&self, value: &str) -> ServiceResult<()> {
        self.set_value(value)
    }

    /// UI Automation has no document URL, so this is always `None` on Windows.
    fn focused_document_path(&self) -> ServiceResult<Option<PathBuf>> {
        self.readable_foreground()?;
        Ok(None)
    }

    fn app_menu(&self, app: &AppRef) -> ServiceResult<Vec<MenuItem>> {
        let window = app_windows()
            .into_iter()
            .find(|window| window.process_id == app.process_id)
            .ok_or_else(|| ServiceError::NotAvailable(format!("{} has no window", app.name)))?;
        let handle = window.handle.0 as usize;
        let (process_id, protected) = (app.process_id, self.protected.clone());
        self.worker.run(move |uia| {
            let window = native_window(HWND(handle as *mut _))
                .ok_or_else(|| ServiceError::NotAvailable("the window closed".into()))?;
            guard(&window.identity(), &protected)?;
            let in_front = foreground_window().is_some_and(|front| front.handle == window.handle);
            menu(&uia.automation, window.handle, process_id, in_front)
        })
    }

    fn elements_at(&self, app: &AppRef, point: Point) -> ServiceResult<Vec<NearbyElement>> {
        let layout = desktop_layout();
        let physical = layout.to_physical_point(point);
        let point = POINT { x: physical.x.round() as i32, y: physical.y.round() as i32 };
        let (process_id, protected) = (app.process_id, self.protected.clone());
        let found = self.worker.run(move |uia| nearby(&uia.automation, point, process_id, &protected))?;
        Ok(found
            .into_iter()
            .map(|element| {
                let (left, top, right, bottom) = element.bounds;
                NearbyElement {
                    role: uia_role(element.control_type).to_owned(),
                    label: Some(element.name).filter(|name| !name.is_empty()),
                    frame: layout.to_logical_rect(rect(RECT { left, top, right, bottom })),
                    is_secure: element.is_password,
                }
            })
            .collect())
    }

    fn app_change_events(&self) -> Events<AppChange> {
        let receiver = self.subscribers.subscribe();
        self.watcher.get_or_init(|| {
            let (ready, started) = mpsc::channel();
            let subscribers = self.subscribers.clone();
            let spawned =
                std::thread::Builder::new().name("perry-app-changes".into()).spawn(move || watch(subscribers, ready));
            match spawned {
                Ok(_) => started.recv().unwrap_or(0),
                Err(_) => 0,
            }
        });
        receiver
    }
}
