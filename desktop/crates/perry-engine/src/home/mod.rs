pub mod controller;
pub mod hover_intent;
pub mod model;
pub mod scheduler;
pub mod suggestions;

/// Where E10's home, suggestion and scheduler code deliberately differs from the Mac app, by Swift line.
pub const DIVERGENCES: [(&str, &str); 12] = [
    (
        "App/Home/HomeController.swift:571-577",
        "A run that ends after its answer began clears its stopping flag just before its pending question, with no await between, so the thread is never shown idle and still stopping; Swift's `defer` cleared the flag only after the second `refreshThreads`.",
    ),
    (
        "App/Home/HomeController.swift:549-555",
        "A run stopped before it reaches the provider clears its stopping flag and pending question and records its error in one main-actor step before the first await; Swift cleared the flag in a `defer` after awaiting `refreshThreads`, so the next send to that thread could be refused as still stopping (phase 2 plan, section 4.5).",
    ),
    (
        "App/PerrySchedulerController.swift:89-91",
        "A scheduled run records its result on the helper as it is when the run ends, so a pause the person made during the run is kept and a helper removed during the run is not written back; Swift wrote back the copy it read before the run.",
    ),
    (
        "App/PerrySchedulerController.swift:91",
        "A run whose record could not be saved is remembered, so the same due time does not run again every minute; Swift dropped the error with `try?` and reran the helper on the next tick.",
    ),
    (
        "App/PerrySchedulerController.swift:61",
        "The scheduler takes its wall clock and the calendar daily schedules are read in, so day boundaries, zone changes and clock changes can be tested; the app passes the system clock and `Calendar::Local`.",
    ),
    (
        "App/PerrySchedulerController.swift:71",
        "`PerryStore` reads and writes on the main actor without suspending; Swift's store was an actor, so the scheduler's tick has no await before the helpers are listed.",
    ),
    (
        "App/SoundPlayer.swift:65-70",
        "Suggestions read quiet hours from `FocusMode` on each check; Swift cached the Focus state for 30 seconds.",
    ),
    (
        "App/SuggestionController.swift:35-36",
        "Preference changes reach the suggestion controller through `preferences_changed`, which the shell calls after it writes a preference; Swift observed `UserDefaults.didChangeNotification`.",
    ),
    (
        "App/Home/HomeConversationView.swift:80",
        "Following the newest message when a new question starts is model state set in `HomeModel::set_pending_question`; Swift reset the scroll position in the view.",
    ),
    (
        "App/Home/NotchWorkspaceView.swift:87-90",
        "Storage errors, composer notices and the paused-queue line (`App/Home/HomeConversationView.swift:181`) are announced through `HomeModel::set_on_announce`; Swift posted `AccessibilityNotification.Announcement` from the views.",
    ),
    (
        "App/Home/HomeConversationView.swift:417",
        "`answer_parts` splits an answer into text and code blocks; the shell renders the Markdown in each text part, which Swift's `format` did into an `AttributedString`.",
    ),
    (
        "App/Notch/NotchPeekView.swift:29",
        "Peek rows take the background tasks, the parked setup flag and the time from the caller; Swift read `NotchPresentation`, `OnboardingCoordinator.isParked` and `Date.now` itself.",
    ),
];
