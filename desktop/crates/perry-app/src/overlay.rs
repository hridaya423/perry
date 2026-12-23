use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use perry_contract::state::overlay::OverlayState;
use perry_overlay::eyes::NotchEyes;
use perry_overlay::host::{HostOptions, OverlayHost, eyes_panel_frame};
use perry_platform::displays::{Display, Displays, SystemDisplays};
use perry_platform::geometry::Point;
use perry_platform::overlay::{OverlaySurfaces, SystemOverlaySurfaces};
use perry_platform::service::ServiceResult;

pub enum Message {
    State(Box<OverlayState>),
    RestingEyes(bool),
    DisplaysChanged,
}

const OFF_SCREEN: Point = Point { x: -100.0, y: -100.0 };

type Connect = Box<dyn Fn() -> ServiceResult<Box<dyn OverlaySurfaces>>>;

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |elapsed| elapsed.as_secs_f64())
}

pub fn start() -> Sender<Message> {
    let (sender, receiver) = std::sync::mpsc::channel();
    let changes = sender.clone();
    let spawned = std::thread::Builder::new().name("perry-overlay-host".into()).spawn(move || {
        if let Err(error) = run(&receiver, changes) {
            eprintln!("perry: no native eyes or overlay: {error}");
            while receiver.recv().is_ok() {}
        }
    });
    if let Err(error) = spawned {
        eprintln!("perry: the overlay thread did not start: {error}");
    }
    sender
}

fn follow_displays(displays: &SystemDisplays, changes: Sender<Message>) {
    let mut events = displays.events();
    let spawned = std::thread::Builder::new().name("perry-overlay-displays".into()).spawn(move || {
        while events.blocking_recv().is_some() {
            if changes.send(Message::DisplaysChanged).is_err() {
                return;
            }
        }
    });
    if let Err(error) = spawned {
        eprintln!("perry: the overlay will not follow display changes: {error}");
    }
}

fn eyes_under(displays: &[Display], pointer: Point) -> Option<&str> {
    let eyes = NotchEyes::new(None, 0).with_resting_tab();
    displays
        .iter()
        .find(|display| eyes_panel_frame(display, &eyes).contains(pointer))
        .map(|display| display.id.as_str())
}

struct Stage {
    surfaces: Box<dyn OverlaySurfaces>,
    connect: Connect,
    host: OverlayHost,
    displays: Vec<Display>,
    state: OverlayState,
    options: HostOptions,
    eyes_allowed: bool,
    hovered: Option<String>,
    stale: bool,
}

impl Stage {
    fn new(connect: Connect, displays: Vec<Display>, options: HostOptions) -> ServiceResult<Self> {
        let surfaces = connect()?;
        let host = OverlayHost::new(surfaces.as_ref(), &displays, OFF_SCREEN, now(), options)?;
        Ok(Self {
            surfaces,
            connect,
            host,
            displays,
            state: OverlayState::default(),
            options,
            eyes_allowed: options.show_eyes,
            hovered: None,
            stale: false,
        })
    }

    fn pointer(&self) -> Option<Point> {
        self.state.pointer_on_screen.then_some(self.state.pointer_position)
    }

    fn apply(&mut self, message: Message, list: &dyn Fn() -> Vec<Display>, now: f64) {
        match message {
            Message::State(next) => {
                if next.eyes.mood != self.state.eyes.mood {
                    self.host.set_eye_mood(next.eyes.mood, now);
                }
                if next.pointer_on_screen && next.pointer_position != self.state.pointer_position {
                    self.host.pointer_moved(next.pointer_position);
                }
                self.state = *next;
            }
            Message::RestingEyes(show) => {
                self.options.show_eyes = show && self.eyes_allowed;
                self.host.show_eyes(self.options.show_eyes);
            }
            Message::DisplaysChanged => {
                let displays = list();
                if self.stale || displays != self.displays {
                    self.rebuild(displays, now);
                }
            }
        }
        self.hover(now);
    }

    // An overlay connection opened before a monitor was plugged in may not know it (layer shell).
    fn rebuild(&mut self, displays: Vec<Display>, now: f64) {
        let mouse = self.pointer().unwrap_or(OFF_SCREEN);
        let built = OverlayHost::new(self.surfaces.as_ref(), &displays, mouse, now, self.options).or_else(|_| {
            let surfaces = (self.connect)()?;
            let host = OverlayHost::new(surfaces.as_ref(), &displays, mouse, now, self.options)?;
            self.surfaces = surfaces;
            Ok::<_, perry_platform::service::ServiceError>(host)
        });
        match built {
            Ok(mut host) => {
                host.set_eye_mood(self.state.eyes.mood, now);
                self.host = host;
                self.displays = displays;
                self.hovered = None;
                self.stale = false;
            }
            Err(error) => {
                eprintln!("perry: the overlay did not follow the new displays: {error}");
                self.stale = true;
            }
        }
    }

    fn hover(&mut self, now: f64) {
        let under =
            self.pointer().filter(|_| self.options.show_eyes).and_then(|pointer| eyes_under(&self.displays, pointer));
        if under == self.hovered.as_deref() {
            return;
        }
        let under = under.map(str::to_owned);
        if let Some(left) = &self.hovered {
            self.host.hover_eyes(left, false, now);
        }
        if let Some(entered) = &under {
            self.host.hover_eyes(entered, true, now);
        }
        self.hovered = under;
    }

    // A surface of a monitor just unplugged can fail to draw before the change is reported.
    fn render(&mut self, now: f64) -> Option<f64> {
        match self.host.render(&self.state, now) {
            Ok(wake) => wake,
            Err(error) => {
                if !self.stale {
                    eprintln!("perry: the overlay did not draw: {error}");
                }
                self.stale = true;
                None
            }
        }
    }
}

fn run(messages: &Receiver<Message>, changes: Sender<Message>) -> Result<(), String> {
    let monitors = SystemDisplays::start().map_err(|error| error.to_string())?;
    follow_displays(&monitors, changes);
    let allowed = std::env::var_os("PERRY_HIDE_EYES").is_none();
    let allow_capture = cfg!(debug_assertions) && std::env::var_os("PERRY_LAB_CAPTURE_OVERLAY").is_some();
    let options = HostOptions { show_eyes: allowed, allow_capture, ..HostOptions::default() };
    let connect: Connect =
        Box::new(|| SystemOverlaySurfaces::start().map(|surfaces| Box::new(surfaces) as Box<dyn OverlaySurfaces>));
    let mut stage = Stage::new(connect, monitors.list(), options).map_err(|error| error.to_string())?;
    let mut wake = stage.render(now());
    loop {
        let message = match wake {
            Some(at) => match messages.recv_timeout(Duration::from_secs_f64((at - now()).max(0.0))) {
                Ok(message) => Some(message),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            },
            None => match messages.recv() {
                Ok(message) => Some(message),
                Err(_) => return Ok(()),
            },
        };
        for message in message.into_iter().chain(messages.try_iter()) {
            stage.apply(message, &|| monitors.list(), now());
        }
        wake = stage.render(now());
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use perry_platform::geometry::Rect;
    use perry_platform::testing::overlay::{RecordingOverlaySurfaces, SurfaceRecord};

    use super::*;

    fn display(id: &str, x: f64, scale: f64) -> Display {
        let frame = Rect::new(x, 0.0, 1920.0, 1080.0);
        Display { id: id.into(), frame, visible_frame: frame, scale, has_notch: false }
    }

    fn stage(displays: Vec<Display>) -> (Stage, Arc<Mutex<Vec<SurfaceRecord>>>) {
        let records: Arc<Mutex<Vec<SurfaceRecord>>> = Arc::default();
        let shared = records.clone();
        let connect: Connect = Box::new(move || {
            let frames = vec![
                ("left".to_owned(), Rect::new(0.0, 0.0, 1920.0, 1080.0)),
                ("right".to_owned(), Rect::new(1920.0, 0.0, 1920.0, 1080.0)),
            ];
            Ok(Box::new(RecordingOverlaySurfaces { frames, surfaces: shared.clone() }) as Box<dyn OverlaySurfaces>)
        });
        (Stage::new(connect, displays, HostOptions::default()).unwrap(), records)
    }

    fn pointer_at(x: f64, y: f64) -> Message {
        Message::State(Box::new(OverlayState {
            pointer_on_screen: true,
            pointer_position: Point::new(x, y),
            ..OverlayState::default()
        }))
    }

    #[test]
    fn the_pointer_over_the_top_centre_of_a_display_hovers_its_eyes_while_they_show() {
        let (mut stage, _) = stage(vec![display("left", 0.0, 1.0), display("right", 1920.0, 1.5)]);
        let list = Vec::new;
        stage.apply(pointer_at(2880.0, 4.0), &list, 1.0);
        assert_eq!(stage.hovered.as_deref(), Some("right"));
        stage.apply(Message::RestingEyes(false), &list, 1.1);
        assert_eq!(stage.hovered, None);
        stage.apply(Message::RestingEyes(true), &list, 1.2);
        assert_eq!(stage.hovered.as_deref(), Some("right"));
        stage.apply(pointer_at(960.0, 500.0), &list, 1.3);
        assert_eq!(stage.hovered, None);
    }

    #[test]
    fn a_changed_display_list_rebuilds_the_surfaces_and_keeps_the_eyes_hidden() {
        let (mut stage, records) = stage(vec![display("left", 0.0, 1.0)]);
        stage.apply(Message::RestingEyes(false), &Vec::new, 1.0);
        stage.apply(Message::DisplaysChanged, &|| vec![display("left", 0.0, 1.0)], 1.1);
        assert_eq!(records.lock().unwrap().len(), 2, "an equal list is not rebuilt");
        stage.apply(Message::DisplaysChanged, &|| vec![display("left", 0.0, 1.0), display("right", 1920.0, 1.5)], 1.2);
        let records = records.lock().unwrap();
        assert_eq!(records.len(), 6);
        assert!(records[2..].iter().all(|surface| !surface.visible));
        assert_eq!(stage.displays.len(), 2);
    }
}
