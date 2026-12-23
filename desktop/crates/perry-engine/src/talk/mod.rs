pub mod capture;
pub mod context;
pub mod ink_accent;
pub mod marks;
pub mod observer;
pub mod pointer_trace;
pub mod session;
pub mod speech;

/// Deliberate differences from the Mac's `App/Talk`, each with the Swift line it departs from.
pub const DIVERGENCES: &[(&str, &str)] = &[
    (
        "App/Talk/TalkSession.swift:35",
        "Services gains speech_audible (SpeechOutput.speechIsAudible, read at :344), screen_recording_granted \
         (CGPreflightScreenCaptureAccess, :295), and the codec and window frames TalkMarks needs. request_permission \
         and make_click_input refuse until the app wires them; Swift defaulted to a new DictationController.",
    ),
    (
        "App/Talk/TalkSession.swift:9",
        "VoiceConversationInput starts and fails with DictationError, the error of its one Swift conformer.",
    ),
    (
        "App/Talk/TalkSession.swift:68",
        "output is TalkOutput, the part of GuideSessionOutput a talk session calls, held strongly.",
    ),
    (
        "App/Talk/TalkSession.swift:90",
        "The Screen Recording notice is offered once per session object, not once per process.",
    ),
    (
        "App/Talk/TalkSession.swift:159",
        "The OSLog failure lines (:366, :375) are not ported. Of the talk markers, `talk.capture_begin`, `capture.done` and `answer.first_text` are marked, through `TalkServices::mark`, which takes only fixed names; `talk.capture_begin` is marked on the ask path, not inside the capture.",
    ),
    (
        "App/Talk/TalkSession.swift:195",
        "Task cancellation is AbortHandle::abort: an aborted turn stops at its next await, where Swift checked \
         Task.isCancelled after each await.",
    ),
    (
        "App/Talk/TalkSession.swift:146",
        "Windows and Linux failure copy says Ctrl+Alt where the Mac says ⌃⌥, because these sentences are also spoken.",
    ),
    (
        "App/Talk/TalkSession.swift:245",
        "Only DictationError counts as a LocalizedError when a hold's input fails; other speech errors get \
         \"I couldn’t hear that. Try again.\"",
    ),
    (
        "App/Notch/NotchListeningView.swift:52",
        "Escape's choice between reset and cancel moved into the engine: ClickCancel resets a failed conversation.",
    ),
    (
        "App/Talk/TalkSession+Ask.swift:62",
        "after_current_answer takes prepare explicitly; Swift defaulted it to { true }.",
    ),
    (
        "App/Talk/TalkObservationCapture.swift:29",
        "The screen worker reads first and the local observer is the fallback: the worker's tree carries the \
         element IDs the screen tools act on, and the local observer reads only the elements around the pointer. A read the worker refused as protected, or that was cancelled, never falls back. No \
         accessibility warm-up (:25).",
    ),
    (
        "App/Talk/LocalTalkObserver.swift:48",
        "The local observation reads the elements around the pointer through Accessibility::elements_at (the \
         window's middle when no pointer is known), with the system's role names mapped by ax_guide_role, and no \
         subroles. It carries no menu bar items (:49).",
    ),
    (
        "App/Talk/LocalTalkObserver.swift:47",
        "Harm fix: a protected window is refused before its screenshot is taken. Swift captured it and refused it \
         afterwards.",
    ),
    (
        "App/Talk/LocalTalkObserver.swift:79",
        "Windows are ordered by the workspace's z order; there is no CGWindow layer to filter on.",
    ),
    (
        "App/Talk/TalkMarks.swift:46",
        "Marks use global top-left points like element frames, so nothing is flipped and window moves are \
         measured in the same space.",
    ),
    ("App/Talk/TalkMarks.swift:23", "beginTurn and its first-ink PerfMark are dropped with PerfMark."),
    (
        "App/Talk/PointerTraceRecorder.swift:89",
        "Perry's windows come from the shell as PerryWindow descriptions. \
         AppTests/PointerTraceRecorderTests.swift:77 checks the filter against overlay descriptions, as the \
         engine has no overlay window.",
    ),
    (
        "App/Talk/InkAccentSampler.swift:40",
        "The 4 by 4 sample is a Lanczos resize, not Core Graphics' high-quality interpolation.",
    ),
    (
        "App/Talk/TalkSpeech.swift:8",
        "Talk uses perry-voice's TalkSpeechInput and TalkSpeechOutput (the realtime voice's), with adapters for \
         the dictation input and shared output.",
    ),
    (
        "App/Home/HomeController.swift:10",
        "AcceptedInput lives in talk::session, and home::controller imports it; saved is a shared future.",
    ),
    (
        "AppTests/TalkSessionAskTests.swift:455",
        "The protected-window test uses 1Password's identifier on the system it runs on.",
    ),
    (
        "App/Talk/TalkSession.swift:155",
        "While Talk hears a held shortcut, the microphone level (the click meter's -60 to -10 dBFS scale) goes to \
         the overlay's audio_power_level, which the companion's mouth reads. Swift's PerryTypes.swift declared currentAudioPowerLevel \
         but never set it, so the companion stayed still.",
    ),
    (
        "App/Talk/LocalTalkObserver.swift:14",
        "When no app window is open to observe, Talk says so in a sentence (`NO_WINDOW_TO_SEE`). Swift's \
         `Failure.noTargetWindow` is not a LocalizedError, so it showed \"I couldn’t answer that (noTargetWindow).\" \
         A Linux desktop with no app open reaches it often.",
    ),
];
