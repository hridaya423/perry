#![cfg(target_os = "linux")]

mod services_support;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use perry_platform::calendar::{Calendar, CalendarAccess, EdsCalendar};
use perry_platform::focus_mode::{FocusMode, SystemFocusMode};
use perry_platform::machine_probe::{MachineProbe, SystemMachineProbe, free_space, memory_pressure};
use perry_platform::notifier::{Notification, NotificationAction, NotificationResponse, Notifier, SystemNotifier};
use perry_platform::service::{Events, ServiceError};
use perry_platform::session_monitor::{SessionMonitor, SystemSessionMonitor};
use perry_platform::url_opener::{SystemUrlOpener, UrlOpener};
use zbus::zvariant::OwnedValue;

type Posted = Arc<Mutex<Vec<(String, String, Vec<String>)>>>;

struct FakeNotifications {
    posted: Posted,
}

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl FakeNotifications {
    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        _app_name: String,
        _replaces_id: u32,
        _app_icon: String,
        summary: String,
        body: String,
        actions: Vec<String>,
        _hints: HashMap<String, OwnedValue>,
        _expire_timeout: i32,
    ) -> u32 {
        let mut posted = self.posted.lock().unwrap();
        posted.push((summary, body, actions));
        41 + posted.len() as u32
    }

    fn get_capabilities(&self) -> Vec<String> {
        vec!["actions".into(), "body".into()]
    }
}

fn next<T>(events: &mut Events<T>, within: Duration) -> Option<T> {
    let deadline = Instant::now() + within;
    loop {
        if let Ok(event) = events.try_recv() {
            return Some(event);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
#[ignore = "live: the session bus"]
fn live_notifications_round_trip_through_the_session_bus() {
    let posted: Posted = Arc::default();
    let server = zbus::blocking::connection::Builder::session()
        .unwrap()
        .name("org.freedesktop.Notifications")
        .unwrap()
        .serve_at("/org/freedesktop/Notifications", FakeNotifications { posted: posted.clone() })
        .unwrap()
        .build()
        .unwrap();
    let notifier = SystemNotifier::new().unwrap();
    let mut responses = notifier.responses();
    notifier
        .post(Notification {
            id: "task-7".into(),
            title: "Approve <b>this</b>".into(),
            body: "Perry wants to continue.".into(),
            actions: vec![
                NotificationAction { id: "perry.background.approve".into(), title: "Approve".into() },
                NotificationAction { id: "perry.background.deny".into(), title: "Deny".into() },
            ],
        })
        .unwrap();
    assert_eq!(
        posted.lock().unwrap().as_slice(),
        [(
            "Approve <b>this</b>".to_owned(),
            "Perry wants to continue.".to_owned(),
            ["default", "", "perry.background.approve", "Approve", "perry.background.deny", "Deny"].map(Into::into).to_vec()
        )]
    );
    let path = "/org/freedesktop/Notifications";
    let interface = "org.freedesktop.Notifications";
    let impostor = zbus::blocking::Connection::session().unwrap();
    impostor.emit_signal(None::<&str>, path, interface, "ActionInvoked", &(42u32, "perry.background.approve")).unwrap();
    server.emit_signal(None::<&str>, path, interface, "ActionInvoked", &(42u32, "run-something-else")).unwrap();
    server.emit_signal(None::<&str>, path, interface, "ActionInvoked", &(9u32, "perry.background.approve")).unwrap();
    server.emit_signal(None::<&str>, path, interface, "ActionInvoked", &(42u32, "perry.background.deny")).unwrap();
    server.emit_signal(None::<&str>, path, interface, "ActionInvoked", &(42u32, "default")).unwrap();
    assert_eq!(
        next(&mut responses, Duration::from_secs(5)),
        Some(NotificationResponse { notification_id: "task-7".into(), action_id: Some("perry.background.deny".into()) })
    );
    assert_eq!(
        next(&mut responses, Duration::from_secs(5)),
        Some(NotificationResponse { notification_id: "task-7".into(), action_id: None })
    );
    assert_eq!(next(&mut responses, Duration::from_millis(500)), None);
    drop(server);
}

fn gsettings(arguments: &[&str]) {
    assert!(Command::new("gsettings").args(arguments).status().unwrap().success(), "gsettings {arguments:?}");
}

#[test]
#[ignore = "live: GNOME settings through dconf"]
fn live_focus_mode_follows_gnome_banners() {
    gsettings(&["set", "org.gnome.desktop.notifications", "show-banners", "false"]);
    assert!(SystemFocusMode.is_quiet());
    gsettings(&["set", "org.gnome.desktop.notifications", "show-banners", "true"]);
    assert!(!SystemFocusMode.is_quiet());
    gsettings(&["reset", "org.gnome.desktop.notifications", "show-banners"]);
}

#[test]
#[ignore = "live: logind and the network portal"]
fn live_session_monitor_reads_logind_and_the_portal() {
    let portal = Command::new("busctl")
        .args([
            "--user",
            "call",
            "org.freedesktop.portal.Desktop",
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.NetworkMonitor",
            "GetAvailable",
        ])
        .output()
        .unwrap();
    assert!(portal.status.success(), "the network portal must answer: {}", String::from_utf8_lossy(&portal.stderr));
    let available = String::from_utf8_lossy(&portal.stdout).trim() == "b true";
    let monitor = SystemSessionMonitor::start().unwrap();
    assert_eq!(monitor.is_online(), available);
    assert!(available, "WSL has a network");
    assert!(!monitor.is_locked());
    let mut events = monitor.events();
    assert!(events.try_recv().is_err());
}

#[test]
#[ignore = "live: this machine's /proc and /sys"]
fn live_machine_probe_reads_this_machine() {
    let probe = SystemMachineProbe;
    let total = probe.total_memory();
    assert!(total > 1 << 30, "{total}");
    let available = probe.available_memory().unwrap();
    assert!(available > 0 && available <= total);
    assert!(probe.cpu_brand().is_some_and(|brand| !brand.is_empty()));
    assert!(!probe.on_battery());
    let free = free_space(Path::new("/")).unwrap();
    assert!(free > 1 << 30, "{free}");
    assert!(free_space(Path::new("/no/such/folder")).is_err());
    let mut levels = memory_pressure(Duration::from_millis(200)).unwrap();
    assert!(levels.blocking_recv().is_some());
}

#[test]
#[ignore = "live: needs the pinned pdfium in PERRY_PDFIUM_DIR"]
fn live_pdf_text_reads_with_bundled_pdfium_and_survives_hostile_files() {
    services_support::check_pdf_text();
}

const LIVE_CALENDAR: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Perry//Live//EN\r\n\
BEGIN:VEVENT\r\nUID:standup\r\nDTSTAMP:20261101T000000Z\r\nSUMMARY:Standup\r\nLOCATION:Room 4\r\n\
DTSTART;TZID=/freeassociation.sourceforge.net/Europe/Berlin:20261102T093000\r\n\
DTEND;TZID=/freeassociation.sourceforge.net/Europe/Berlin:20261102T094500\r\n\
RRULE:FREQ=WEEKLY;BYDAY=MO,WE;COUNT=4\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:holiday\r\nDTSTAMP:20261101T000000Z\r\nSUMMARY:Holiday\r\n\
DTSTART;VALUE=DATE:20261106\r\nDTEND;VALUE=DATE:20261107\r\nEND:VEVENT\r\n\
BEGIN:VEVENT\r\nUID:later\r\nDTSTAMP:20261101T000000Z\r\nSUMMARY:Later\r\n\
DTSTART:20270101T100000Z\r\nDTEND:20270101T110000Z\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

fn xdg(variable: &str) -> PathBuf {
    PathBuf::from(std::env::var(variable).unwrap_or_else(|_| panic!("{variable} must point at the live run's temp folder")))
}

#[tokio::test]
#[ignore = "live: Evolution Data Server on the session bus"]
async fn live_eds_calendar_reads_a_local_calendar_after_consent() {
    let config = xdg("XDG_CONFIG_HOME");
    let data = xdg("XDG_DATA_HOME");
    let sources = config.join("evolution/sources");
    std::fs::create_dir_all(&sources).unwrap();
    std::fs::write(
        sources.join("perry-live.source"),
        "[Data Source]\nDisplayName=Perry Live\nEnabled=true\nParent=local-stub\n\n[Calendar]\nBackendName=local\nSelected=true\n",
    )
    .unwrap();
    let store = data.join("evolution/calendar/perry-live");
    std::fs::create_dir_all(&store).unwrap();
    std::fs::write(store.join("calendar.ics"), LIVE_CALENDAR).unwrap();

    let consent = config.join("Perry/calendar-consent");
    let calendar = EdsCalendar::new(&consent);
    assert_eq!(calendar.access(), CalendarAccess::NotAsked);
    let november = (1_793_491_200.0, 1_796_083_200.0);
    assert!(matches!(calendar.events(november.0, november.1).await, Err(ServiceError::Denied(_))));
    assert!(calendar.request_access().await.unwrap());
    assert_eq!(calendar.access(), CalendarAccess::Granted);
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(std::fs::metadata(&consent).unwrap().permissions().mode() & 0o777, 0o600);

    let mut events = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline {
        events = calendar.events(november.0, november.1).await.unwrap();
        if events.len() >= 5 {
            break;
        }
        tokio::task::yield_now().await;
        std::thread::sleep(Duration::from_millis(500));
    }
    events.sort_by(|left, right| left.start.total_cmp(&right.start));
    let summary: Vec<(String, i64, i64, bool, Option<String>, String)> = events
        .iter()
        .map(|event| {
            (event.title.clone(), event.start as i64, event.end as i64, event.all_day, event.location.clone(), event.calendar.clone())
        })
        .collect();
    let standup = |start: i64| ("Standup".to_owned(), start, start + 900, false, Some("Room 4".to_owned()), "Perry Live".to_owned());
    assert_eq!(
        summary,
        [
            standup(1_793_608_200),
            standup(1_793_781_000),
            ("Holiday".to_owned(), 1_793_919_600, 1_794_006_000, true, None, "Perry Live".to_owned()),
            standup(1_794_213_000),
            standup(1_794_385_800),
        ]
    );
}

#[test]
#[ignore = "desktop: opens the browser; run only in an open desktop window"]
fn live_desktop_url_opener_opens_the_browser_through_the_portal() {
    SystemUrlOpener.open("https://example.com/").unwrap();
}
