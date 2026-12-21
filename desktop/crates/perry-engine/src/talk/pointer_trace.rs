//! `App/Talk/PointerTraceRecorder.swift`: where the pointer went while the
//! person held the talk key, sampled at 60 Hz, so "this" and "that" can be
//! matched to what they pointed at. Points are global screen points with a
//! top-left origin, the space the platform's window and element frames use.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::{Duration, Instant};

use perry_brain::geometry::{CgPoint, CgRect};
use perry_brain::talk::deixis_resolver::TraceSample;
use perry_platform::geometry::Point;
use perry_platform::input::InputMonitor;
use perry_platform::workspace::Workspace;
use tokio::task::AbortHandle;

pub type PointProvider = Box<dyn Fn() -> CgPoint>;
pub type FrameListProvider = Box<dyn Fn() -> Vec<CgRect>>;
pub type WindowProbe = Box<dyn Fn(CgPoint) -> Option<i64>>;

/// One of Perry's own windows, as the shell reports it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PerryWindow {
    pub frame: CgRect,
    pub is_visible: bool,
    pub ignores_mouse_events: bool,
    pub alpha: f64,
}

/// `perryInteractiveFrames(of:)`: the frames of Perry's windows a pointer can
/// rest on. Click-through windows, such as the overlay, and hidden or
/// transparent ones do not count.
pub fn perry_interactive_frames(windows: &[PerryWindow]) -> Vec<CgRect> {
    windows
        .iter()
        .filter(|window| window.is_visible && !window.ignores_mouse_events && window.alpha > 0.01)
        .map(|window| window.frame)
        .collect()
}

struct Recorder {
    point: PointProvider,
    perry_frames: FrameListProvider,
    window_under: WindowProbe,
    interval: Duration,
    capacity: usize,
    now: Box<dyn Fn() -> f64>,
    timer: RefCell<Option<AbortHandle>>,
    started_at: Cell<f64>,
    samples: RefCell<Vec<TraceSample>>,
}

impl Drop for Recorder {
    fn drop(&mut self) {
        if let Some(timer) = self.timer.get_mut().take() {
            timer.abort();
        }
    }
}

/// `PointerTraceRecorder`. Main actor only.
#[derive(Clone)]
pub struct PointerTraceRecorder {
    inner: Rc<Recorder>,
}

pub struct PointerTraceOptions {
    pub perry_frames: FrameListProvider,
    pub window_under: WindowProbe,
    pub interval: Duration,
    pub capacity: usize,
    pub now: Box<dyn Fn() -> f64>,
}

impl Default for PointerTraceOptions {
    fn default() -> Self {
        let epoch = Instant::now();
        Self {
            perry_frames: Box::new(Vec::new),
            window_under: Box::new(|_| None),
            interval: Duration::from_secs_f64(1.0 / 60.0),
            capacity: 360,
            now: Box::new(move || epoch.elapsed().as_secs_f64()),
        }
    }
}

impl PointerTraceRecorder {
    pub fn new(point: PointProvider, options: PointerTraceOptions) -> Self {
        Self {
            inner: Rc::new(Recorder {
                point,
                perry_frames: options.perry_frames,
                window_under: options.window_under,
                interval: options.interval,
                capacity: options.capacity,
                now: options.now,
                timer: RefCell::new(None),
                started_at: Cell::new(0.0),
                samples: RefCell::new(Vec::new()),
            }),
        }
    }

    /// `PointerTraceRecorder.live()`: the pointer from the input monitor, the
    /// window under it from the workspace (never one of Perry's), and Perry's
    /// own windows from the shell.
    pub fn live(
        input: Arc<dyn InputMonitor>,
        workspace: Arc<dyn Workspace>,
        perry_windows: Box<dyn Fn() -> Vec<PerryWindow>>,
    ) -> Self {
        let own = workspace.current_process_id();
        Self::new(
            Box::new(move || input.pointer_location().map_or(CgPoint::ZERO, |point| CgPoint::new(point.x, point.y))),
            PointerTraceOptions {
                perry_frames: Box::new(move || perry_interactive_frames(&perry_windows())),
                window_under: Box::new(move |point| {
                    workspace
                        .window_at(Point::new(point.x, point.y))
                        .filter(|window| window.app.process_id != own)
                        .and_then(|window| i64::try_from(window.id).ok())
                }),
                ..PointerTraceOptions::default()
            },
        )
    }

    pub fn samples(&self) -> Vec<TraceSample> {
        self.inner.samples.borrow().clone()
    }

    /// Clears the trace and samples every `interval` until [`Self::stop`].
    pub fn start(&self) {
        if let Some(timer) = self.inner.timer.borrow_mut().take() {
            timer.abort();
        }
        self.inner.samples.borrow_mut().clear();
        self.inner.started_at.set((self.inner.now)());
        let recorder: Weak<Recorder> = Rc::downgrade(&self.inner);
        let interval = self.inner.interval;
        let timer = tokio::task::spawn_local(async move {
            loop {
                tokio::time::sleep(interval).await;
                let Some(inner) = recorder.upgrade() else { return };
                PointerTraceRecorder { inner }.record();
            }
        });
        *self.inner.timer.borrow_mut() = Some(timer.abort_handle());
    }

    pub fn stop(&self) -> Vec<TraceSample> {
        if let Some(timer) = self.inner.timer.borrow_mut().take() {
            timer.abort();
        }
        self.samples()
    }

    pub fn record(&self) -> TraceSample {
        let inner = &self.inner;
        let point = (inner.point)();
        let over_perry = (inner.perry_frames)().iter().any(|frame| frame.contains(point));
        let sample =
            TraceSample::new((inner.now)() - inner.started_at.get(), point, (inner.window_under)(point), over_perry);
        let mut samples = inner.samples.borrow_mut();
        samples.push(sample.clone());
        if samples.len() > inner.capacity {
            let excess = samples.len() - inner.capacity;
            samples.drain(..excess);
        }
        sample
    }
}
