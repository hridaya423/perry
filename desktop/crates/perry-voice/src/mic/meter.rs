//! `App/Voice/MicrophoneLevelMeter.swift`: the live level in Settings.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use perry_platform::audio_input::AudioInput;
use perry_platform::{PermissionProbe, PermissionStatus};
use tokio::task::JoinHandle;

use super::{MicCapture, device_with_number, rms};
use crate::stt::DictationError;

/// How long the meter listens before it closes the microphone by itself.
pub const TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MeterState {
    pub level: f64,
    pub is_running: bool,
    pub problem: Option<String>,
}

struct Inner {
    input: Arc<dyn AudioInput>,
    permissions: Arc<dyn PermissionProbe>,
    state: RefCell<MeterState>,
    mic: RefCell<MicCapture>,
    timeout: RefCell<Option<JoinHandle<()>>>,
    on_change: RefCell<ChangeHandler>,
}

type ChangeHandler = Rc<dyn Fn(&MeterState)>;

/// Runs on the main actor.
#[derive(Clone)]
pub struct MicrophoneLevelMeter {
    inner: Rc<Inner>,
}

impl MicrophoneLevelMeter {
    pub fn new(input: Arc<dyn AudioInput>, permissions: Arc<dyn PermissionProbe>) -> Self {
        Self {
            inner: Rc::new(Inner {
                input,
                permissions,
                state: RefCell::default(),
                mic: RefCell::default(),
                timeout: RefCell::default(),
                on_change: RefCell::new(Rc::new(|_| {})),
            }),
        }
    }

    pub fn set_on_change(&self, on_change: impl Fn(&MeterState) + 'static) {
        *self.inner.on_change.borrow_mut() = Rc::new(on_change);
    }

    pub fn state(&self) -> MeterState {
        self.inner.state.borrow().clone()
    }

    /// `normalized(_:)`: -60 dBFS reads 0 and -10 dBFS reads 1.
    pub fn normalized(rms: f64) -> f64 {
        ((20.0 * rms.max(1e-7).log10() + 60.0) / 50.0).clamp(0.0, 1.0)
    }

    pub fn start(&self, device_id: Option<u32>) {
        self.stop();
        self.edit(|state| state.problem = None);
        let allowed = match self.inner.permissions.check_microphone() {
            PermissionStatus::Granted => true,
            PermissionStatus::NotDetermined => self.inner.permissions.request_microphone(),
            _ => false,
        };
        if !allowed {
            let problem = if cfg!(target_os = "linux") {
                "No sound server is running, so I can’t hear you. Start PipeWire or PulseAudio."
            } else {
                "I can’t hear the microphone. Turn on Microphone in Privacy."
            };
            self.edit(|state| state.problem = Some(problem.into()));
            return;
        }
        let device = device_id.and_then(|number| device_with_number(self.inner.input.as_ref(), number));
        if device_id.is_some() && device.is_none() {
            self.edit(|state| {
                state.problem = Some("That microphone isn’t available, so I’ll use the built-in one.".into());
            });
            return;
        }
        let weak = Rc::downgrade(&self.inner);
        let started = self.inner.mic.borrow_mut().start(self.inner.input.as_ref(), device.as_ref(), move |frames| {
            if let Some(inner) = weak.upgrade() {
                let level = Self::normalized(rms(&frames));
                Self { inner }.edit(|state| state.level = level);
            }
        });
        match started {
            Ok(()) => {}
            Err(DictationError::DeviceUnavailable | DictationError::Unavailable) => {
                self.edit(|state| {
                    state.problem = Some("That microphone isn’t available, so I’ll use the built-in one.".into());
                });
                return;
            }
            Err(_) => {
                self.edit(|state| state.problem = Some("I couldn’t open that microphone.".into()));
                return;
            }
        }
        self.edit(|state| state.is_running = true);
        let weak = Rc::downgrade(&self.inner);
        *self.inner.timeout.borrow_mut() = Some(tokio::task::spawn_local(async move {
            tokio::time::sleep(TIMEOUT).await;
            if let Some(inner) = weak.upgrade() {
                inner.timeout.borrow_mut().take();
                Self { inner }.stop();
            }
        }));
    }

    pub fn stop(&self) {
        if let Some(timeout) = self.inner.timeout.borrow_mut().take() {
            timeout.abort();
        }
        self.inner.mic.borrow_mut().stop();
        self.edit(|state| {
            state.is_running = false;
            state.level = 0.0;
        });
    }

    pub fn microphone_open(&self) -> bool {
        self.inner.mic.borrow().is_running()
    }

    fn edit(&self, change: impl FnOnce(&mut MeterState)) {
        let snapshot = {
            let mut state = self.inner.state.borrow_mut();
            let before = state.clone();
            change(&mut state);
            (*state != before).then(|| state.clone())
        };
        if let Some(snapshot) = snapshot {
            let on_change = self.inner.on_change.borrow().clone();
            on_change(&snapshot);
        }
    }
}
