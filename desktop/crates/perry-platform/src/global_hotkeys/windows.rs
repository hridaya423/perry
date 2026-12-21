use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, mpsc};

use ::windows::Win32::Foundation::{ERROR_HOTKEY_ALREADY_REGISTERED, LPARAM, WPARAM};
use ::windows::Win32::System::Threading::GetCurrentThreadId;
use ::windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, HOT_KEY_MODIFIERS, RegisterHotKey, UnregisterHotKey,
};
use ::windows::Win32::UI::WindowsAndMessaging::{
    GetMessageW, KillTimer, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, SetTimer, WM_APP, WM_HOTKEY, WM_QUIT,
    WM_TIMER, WM_USER,
};
use ::windows::core::HRESULT;

use super::{Chord, GlobalHotkeys, HotkeyEvent};
use crate::input::tracker::Fanout;
use crate::service::{Events, ServiceError, ServiceResult};

const WAKE: u32 = WM_APP + 0x51;
const RELEASE_POLL_MS: u32 = 30;

enum Command {
    Register(String, Chord, mpsc::Sender<ServiceResult<()>>),
    Unregister(String),
}

#[derive(Default)]
struct Shared {
    commands: Mutex<Vec<Command>>,
    events: Fanout<HotkeyEvent>,
}

struct Registered {
    number: i32,
    virtual_key: u32,
    held: bool,
}

struct Thread {
    shared: Arc<Shared>,
    registered: BTreeMap<String, Registered>,
    next: i32,
    poll: Option<usize>,
}

impl Thread {
    fn remove(&mut self, id: &str) {
        if let Some(old) = self.registered.remove(id) {
            // SAFETY: a hotkey this thread registered under `old.number`.
            let _ = unsafe { UnregisterHotKey(None, old.number) };
        }
    }

    fn register(&mut self, id: String, chord: Chord) -> ServiceResult<()> {
        self.remove(&id);
        let (modifiers, virtual_key) =
            chord.windows().ok_or_else(|| ServiceError::NotAvailable(format!("{chord:?} has no key on Windows")))?;
        let number = self.next;
        self.next = if self.next >= 0xBFFF { 1 } else { self.next + 1 };
        // SAFETY: registers for this thread's message queue; WM_HOTKEY arrives in `run`.
        match unsafe { RegisterHotKey(None, number, HOT_KEY_MODIFIERS(modifiers), virtual_key) } {
            Ok(()) => {
                self.registered.insert(id, Registered { number, virtual_key, held: false });
                Ok(())
            }
            Err(error) if error.code() == HRESULT::from_win32(ERROR_HOTKEY_ALREADY_REGISTERED.0) => {
                Err(ServiceError::Denied(format!("{chord:?} is taken by another app")))
            }
            Err(error) => Err(ServiceError::Failed(error.to_string())),
        }
    }

    fn commands(&mut self) {
        let commands = std::mem::take(&mut *self.shared.commands.lock().unwrap_or_else(|poison| poison.into_inner()));
        for command in commands {
            match command {
                Command::Register(id, chord, answer) => {
                    let _ = answer.send(self.register(id, chord));
                }
                Command::Unregister(id) => self.remove(&id),
            }
        }
    }

    fn pressed(&mut self, number: i32) {
        let Some((id, registered)) = self.registered.iter_mut().find(|(_, registered)| registered.number == number)
        else {
            return;
        };
        registered.held = true;
        self.shared.events.send(HotkeyEvent::Activated(id.clone()));
        if self.poll.is_none() {
            // SAFETY: a thread timer on this thread's queue.
            self.poll = Some(unsafe { SetTimer(None, 0, RELEASE_POLL_MS, None) });
        }
    }

    fn poll_releases(&mut self) {
        for (id, registered) in self.registered.iter_mut().filter(|(_, registered)| registered.held) {
            // SAFETY: reads the physical state of one key.
            let down = unsafe { GetAsyncKeyState(registered.virtual_key as i32) } as u16 & 0x8000 != 0;
            if !down {
                registered.held = false;
                self.shared.events.send(HotkeyEvent::Deactivated(id.clone()));
            }
        }
        if !self.registered.values().any(|registered| registered.held)
            && let Some(timer) = self.poll.take()
        {
            // SAFETY: the thread timer `pressed` set.
            let _ = unsafe { KillTimer(None, timer) };
        }
    }
}

fn run(shared: Arc<Shared>, ready: mpsc::Sender<u32>) {
    let mut message = MSG::default();
    // SAFETY: creates this thread's message queue before its id is handed out.
    let thread = unsafe {
        let _ = PeekMessageW(&mut message, None, WM_USER, WM_USER, PM_NOREMOVE);
        GetCurrentThreadId()
    };
    let _ = ready.send(thread);
    let mut state = Thread { shared, registered: BTreeMap::new(), next: 1, poll: None };
    // SAFETY: a message loop on the thread that owns the registrations.
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
        match message.message {
            WAKE => state.commands(),
            WM_HOTKEY => state.pressed(message.wParam.0 as i32),
            WM_TIMER if Some(message.wParam.0) == state.poll => state.poll_releases(),
            _ => {}
        }
    }
    for id in state.registered.keys().cloned().collect::<Vec<_>>() {
        state.remove(&id);
    }
}

/// `RegisterHotKey` on a thread of its own, with `MOD_NOREPEAT`. Windows
/// reports only the press, so while a chord is held its key is polled every
/// 30 ms and the release is reported as `Deactivated`.
pub struct SystemGlobalHotkeys {
    shared: Arc<Shared>,
    thread: u32,
}

impl SystemGlobalHotkeys {
    pub fn start() -> ServiceResult<Self> {
        let shared = Arc::new(Shared::default());
        let (ready, started) = mpsc::channel();
        let thread_shared = shared.clone();
        std::thread::Builder::new()
            .name("perry-hotkeys".into())
            .spawn(move || run(thread_shared, ready))
            .map_err(|error| ServiceError::Failed(error.to_string()))?;
        let thread = started.recv().map_err(|_| ServiceError::Failed("the hotkey thread ended".into()))?;
        Ok(Self { shared, thread })
    }

    fn send(&self, command: Command) -> ServiceResult<()> {
        self.shared.commands.lock().unwrap_or_else(|poison| poison.into_inner()).push(command);
        // SAFETY: posts to the hotkey thread started in `start`.
        unsafe { PostThreadMessageW(self.thread, WAKE, WPARAM(0), LPARAM(0)) }
            .map_err(|error| ServiceError::Failed(error.to_string()))
    }
}

impl Drop for SystemGlobalHotkeys {
    fn drop(&mut self) {
        // SAFETY: asks the hotkey thread to leave its loop, which unregisters everything.
        let _ = unsafe { PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
    }
}

impl GlobalHotkeys for SystemGlobalHotkeys {
    fn register(&self, id: &str, chord: Chord) -> ServiceResult<()> {
        let (answer, answered) = mpsc::channel();
        self.send(Command::Register(id.into(), chord, answer))?;
        answered.recv().map_err(|_| ServiceError::Failed("the hotkey thread ended".into()))?
    }

    fn unregister(&self, id: &str) {
        let _ = self.send(Command::Unregister(id.into()));
    }

    fn events(&self) -> Events<HotkeyEvent> {
        self.shared.events.subscribe()
    }
}
