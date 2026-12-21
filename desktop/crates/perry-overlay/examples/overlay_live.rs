//! Shows the overlay on the real screens for live checks. Reads one command
//! per line on stdin and prints `ready <command>` once it has drawn it:
//!
//! `pointer X Y` (companion beside the pointer), `ring X Y W H [label]`,
//! `ink X Y W H [caption]`, `caption TEXT`, `clear`,
//! `eyes resting|listening|working|needs_you|asleep`, `hover on|off`,
//! `tab on|off` (rebuilds with or without the resting tab), `stats`, `quit`.

#[cfg(any(target_os = "linux", windows))]
fn main() {
    live::run();
}

#[cfg(not(any(target_os = "linux", windows)))]
fn main() {
    eprintln!("overlay_live runs on Windows and Linux only");
}

#[cfg(any(target_os = "linux", windows))]
mod live {
    use std::io::BufRead;
    use std::sync::mpsc;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    use perry_overlay::host::{HostOptions, OverlayHost};
    use perry_overlay::state::{BuddyState, EyeMood, GuidanceKind, GuidanceOverlay, GuidanceStyle, OverlayState};
    use perry_platform::displays::{Displays, SystemDisplays};
    use perry_platform::geometry::{Point, Rect};
    use perry_platform::overlay::SystemOverlaySurfaces;
    use uuid::Uuid;

    fn unix_now() -> f64 {
        SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
    }

    fn numbers(words: &[&str]) -> Vec<f64> {
        words.iter().filter_map(|w| w.parse().ok()).collect()
    }

    fn mood(word: &str) -> Option<EyeMood> {
        Some(match word {
            "resting" => EyeMood::Resting,
            "listening" => EyeMood::Listening,
            "working" => EyeMood::Working,
            "needs_you" => EyeMood::NeedsYou,
            "asleep" => EyeMood::Asleep,
            _ => return None,
        })
    }

    pub fn run() {
        let surfaces = SystemOverlaySurfaces::start().expect("overlay surfaces");
        let displays = SystemDisplays::start().expect("displays").list();
        #[cfg(target_os = "linux")]
        println!("composited {}", surfaces.composited());
        println!("backend {:?}", surfaces.backend());
        for display in &displays {
            println!("display {} {:?} scale {}", display.id, display.frame, display.scale);
        }
        let mut options = HostOptions::default();
        let build = |options: HostOptions| {
            OverlayHost::new(&surfaces, &displays, Point::new(-100.0, -100.0), unix_now(), options).expect("host")
        };
        let mut host = build(options);
        let (lines, inbox) = mpsc::channel::<String>();
        std::thread::spawn(move || {
            for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                if lines.send(line).is_err() {
                    break;
                }
            }
        });
        let mut state = OverlayState::default();
        let mut wake = host.render(&state, unix_now()).expect("render");
        let started = Instant::now();
        let mut renders = 0u64;
        let mut busy = Duration::ZERO;
        loop {
            let timeout = wake.map_or(Duration::from_secs(3600), |at| Duration::from_secs_f64((at - unix_now()).max(0.0)));
            let command = match inbox.recv_timeout(timeout) {
                Ok(line) => Some(line),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            };
            let now = unix_now();
            if let Some(line) = &command {
                let words: Vec<&str> = line.split_whitespace().collect();
                match words.first().copied() {
                    Some("quit") => break,
                    Some("stats") => {}
                    Some("clear") => {
                        state = OverlayState::default();
                        host.pointer_moved(Point::new(-100.0, -100.0));
                    }
                    Some("pointer") => {
                        let n = numbers(&words[1..]);
                        state.overlay_visible = true;
                        host.pointer_moved(Point::new(n[0], n[1]));
                    }
                    Some("ring") => {
                        let n = numbers(&words[1..5]);
                        let target = Rect::new(n[0], n[1], n[2], n[3]);
                        state.overlay_visible = true;
                        state.buddy_state = BuddyState::Guiding;
                        state.control_glow_rect =
                            Some(Rect::new(target.x - 6.0, target.y - 6.0, target.width + 12.0, target.height + 12.0));
                        state.control_glow_label = words.get(5).map(|w| w.replace('_', " "));
                        state.detected_element_location =
                            Some(Point::new(target.x + target.width / 2.0, target.y + target.height / 2.0));
                        state.detected_element_frame = Some(target);
                    }
                    Some("ink") => {
                        let n = numbers(&words[1..5]);
                        let rect = Rect::new(n[0], n[1], n[2], n[3]);
                        state.overlay_visible = true;
                        state.guidance_overlays.push(GuidanceOverlay {
                            id: Uuid::new_v4(),
                            kind: GuidanceKind::Ellipse,
                            points: Vec::new(),
                            rect: Some(rect),
                            style: GuidanceStyle {
                                accent_hex: None,
                                line_width: 4.0,
                                fill_opacity: 0.05,
                                caption: words.get(5).map(|_| words[5..].join(" ")),
                            },
                            duration: 3600.0,
                            created_at: now,
                            nearby_controls: None,
                        });
                    }
                    Some("caption") => {
                        state.overlay_visible = true;
                        state.set_task_bubble_text(Some(words[1..].join(" ")));
                    }
                    Some("eyes") => {
                        if let Some(mood) = words.get(1).and_then(|w| mood(w)) {
                            host.set_eye_mood(mood, now);
                        }
                    }
                    Some("hover") => {
                        for display in &displays {
                            host.hover_eyes(&display.id, words.get(1) == Some(&"on"), now);
                        }
                    }
                    Some("tab") => {
                        options.resting_tab = words.get(1) == Some(&"on");
                        drop(host);
                        host = build(options);
                    }
                    _ => println!("unknown {line}"),
                }
            }
            let timed = Instant::now();
            wake = host.render(&state, now).expect("render");
            busy += timed.elapsed();
            renders += 1;
            if let Some(line) = command {
                let settle = Instant::now();
                while let Some(at) = wake.filter(|_| settle.elapsed() < Duration::from_secs(5)) {
                    std::thread::sleep(Duration::from_secs_f64((at - unix_now()).clamp(0.0, 0.05)));
                    let now = unix_now();
                    let timed = Instant::now();
                    wake = host.render(&state, now).expect("render");
                    busy += timed.elapsed();
                    renders += 1;
                    if wake.is_some_and(|at| at - now > 0.5) {
                        break;
                    }
                }
                println!(
                    "ready {line} renders={renders} render_ms={:.1} uptime={:.1}",
                    busy.as_secs_f64() * 1000.0,
                    started.elapsed().as_secs_f64()
                );
            }
        }
        println!("renders {renders} in {:.1}s", started.elapsed().as_secs_f64());
    }
}
