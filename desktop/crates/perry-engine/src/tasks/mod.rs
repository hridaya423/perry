pub mod activity;
pub mod environment;
pub mod finalizer;
pub mod foreground;
pub mod routine_run;
pub mod run_control;
mod screen_workers;
pub mod typed_router;
pub mod verifier;

/// Where E4's foreground task code deliberately differs from the Mac app, by Swift line.
pub const DIVERGENCES: [(&str, &str); 14] = [
    (
        "App/ExecutionFinalizer.swift:85",
        "A failure or block reason that already ends its sentence gets no second period. Swift appends \".\" to every reason, so a provider error read \"Settings > Brain.. I didn’t change anything.\"",
    ),
    (
        "App/RunHandle.swift:42",
        "Pause, Resume and Stop apply at once on the main actor through `RunControl` instead of each spawning a task, so presses cannot be lost or reordered.",
    ),
    (
        "App/ForegroundTaskController.swift:240",
        "`present_run_start` creates the run's `RunControl`, so Pause and Stop pressed while a routine is getting ready are kept and applied when the supervisor starts; Swift had no run to send them to until `activeRun` was set (`App/ForegroundTaskController+Routine.swift:112`), and its supervisor's `run` cleared any earlier control.",
    ),
    (
        "App/ForegroundTaskController.swift:431",
        "Pause during Starting is recorded and the run pauses as soon as it starts; Swift refused it because Starting cannot move to Paused.",
    ),
    (
        "App/SessionController.swift:494",
        "An action the supervisor or agent loop admitted before a Pause or Stop is recorded as it starts, in Paused or Stopping too, so the report counts every action that ran.",
    ),
    (
        "App/ForegroundTaskController.swift:345",
        "Tools that only look or read (`screen.*`, `*.read`) are not recorded as steps, so a run that only observed does not report changed steps or ask the person to check what changed.",
    ),
    (
        "App/IntentCardView.swift:172",
        "The engine enforces the red-tier typed phrase: a red card answered with `Approve`, or with `ApproveTyped` and another phrase, is denied. Swift checked the phrase only in the view.",
    ),
    ("App/AppController.swift:312", "Dismissing during a run stops it at once instead of in a spawned task."),
    (
        "App/ForegroundTaskController.swift:191",
        "`perform` clears the run's control when its operation returns, so a routine that fails after the run is shown does not block every later start.",
    ),
    (
        "App/ForegroundTaskController.swift:461",
        "Continuing after a hand-off stops the paused run at once, then waits for it to clear, instead of awaiting a spawned stop.",
    ),
    (
        "App/ForegroundTaskController.swift:340",
        "An agent-path step is recorded when its tool finishes, and not at all when the tool host refused it before it ran (Stop or Deny at its approval card, or a call it would not run), so a stopped run never reports a step that did not run. Swift recorded the step when the tool started.",
    ),
    (
        "App/ForegroundTaskController+Routine.swift:243",
        "A routine action is announced only after its approval card, its grant and its final Pause and Stop check, and nothing refuses it after that: the supervisor's executor starts it with a token no Stop has reached. Swift announced it before the card and checked Pause and Stop again afterwards, so a Stop in between reported a step that never ran.",
    ),
    (
        "App/ForegroundTaskController.swift:362",
        "When a tool fails with a sentence written for the person (a screen driver's refusal, such as the password-field one), the report shows that sentence alone. Swift wrapped it twice, under the tool host's \"ui.type failed:\" and the step name, and added a second full stop.",
    ),
    (
        "App/ForegroundTaskController.swift:270",
        "A task or routine that cannot capture its window also shows the failure notice (`App/FailureNotice.swift`) in the notch. Swift only spoke the sentence and set the status, which no view shows, so with no voice (Linux without speech-dispatcher, or speech off) the task returned to idle with no sign at all.",
    ),
];
