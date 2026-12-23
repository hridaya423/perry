pub mod controller;
pub mod dictation;
pub mod insertion;
pub mod push_to_talk;
pub mod speech_output;
pub mod wake_word;

/// Deliberate differences from the Swift app: the Swift `path:line`, then what differs here.
pub const DIVERGENCES: [(&str, &str); 18] = [
    (
        "App/DictationController.swift:89",
        "With no microphone chosen, \"Listening on …\" names the system's default input, the device capture opens. The Mac named the built-in or first device, which on a PC with a virtual microphone listed first (Steam Streaming Microphone) named a device Perry was not using.",
    ),
    (
        "App/CuaDriverClient.swift:259",
        "Dictated text is never typed into a secure field, a focused element whose role names a password, a protected app (perry_core::protected_apps) or a protected window title. The Mac typed into secure fields through cua. The refusal is checked before the insertion task and again just before typing, and the text goes to neither the clipboard nor the backup.",
    ),
    (
        "App/Voice/DictationInsertion.swift:94",
        "Text goes in through perry-platform TextInsertion on a blocking thread, not a ScreenWorkerService dictation worker.",
    ),
    (
        "App/Voice/DictationInsertion.swift:100",
        "No PerformanceSample is appended after an insertion: the engine has no performance sample log.",
    ),
    (
        "App/VoiceController.swift:47",
        "AudioOutput has no route, mute or Bluetooth events, so the output route is a closure (OutputRoute adds bluetooth) and the shell calls handle_audio_route_change and handle_muted_output.",
    ),
    (
        "App/VoiceController.swift:236",
        "stopSpeech(at: .word) stops at once: the platform voices report no word boundary.",
    ),
    (
        "App/VoiceController.swift:531",
        "The DEBUG simulate hooks are not ported; tests drive DictationController::handle_recognition and begin_recognition_fixture instead.",
    ),
    (
        "App/DictationController.swift:96",
        "The supported and preferred recognition languages come in through DictationAudio; SpeechToText has no SFSpeechRecognizer.supportedLocales.",
    ),
    (
        "App/DictationController.swift:102",
        "Language names come from a table of 24 English names plus the region code instead of Locale.localizedString.",
    ),
    (
        "App/DictationController.swift:57",
        "The stored input device is an FNV-1a number of the platform device id (perry_voice::mic::device_number), not a Core Audio AudioDeviceID.",
    ),
    (
        "App/Voice/RecognitionSession.swift:184",
        "Custom words reach the request's contextual strings but not the engine: SpeechToText::stream takes none.",
    ),
    (
        "App/PushToTalkController.swift:20",
        "A disabled key tap is the end of the key stream: the controller releases once, as for tapDisabled, and subscribes again.",
    ),
    (
        "App/PushToTalkController.swift:66",
        "PushToTalkController lives in perry_engine::voice::push_to_talk, beside the voice controller that owns it, and takes NSEvent modifier bits as u64.",
    ),
    (
        "App/WakeWordListener.swift:75",
        "The wake word still listens through on-device speech recognition, as Swift does, not perry-platform KeywordSpotter.",
    ),
    (
        "App/Talk/TalkSpeech.swift:199",
        "WAVSpeechInput, the DEBUG lab input, is not ported; ScriptedSpeechInput stands in for tests.",
    ),
    (
        "App/Voice/DictationInsertion.swift:144",
        "When the system refuses or fails to type (an administrator window, a password field, a key still held), its reason follows the copied-text sentence in the status and the spoken reply. A refusal before typing says \"I couldn’t type that\" rather than \"I couldn’t confirm the text went in\", since nothing was typed. Swift has no such reasons to report.",
    ),
    (
        "App/Voice/SpeechOutput.swift:278",
        "With no voice to speak with, a sentence spoken within 1.5 s of a status this controller set leaves that status on screen instead of replacing it with \"Perry has no natural voice yet\". A Mac always has a system voice, so there the status stays visible and the sentence is heard; on Linux without speech-dispatcher the notice replaced every refusal and failure (\"The microphone is off. Type your message instead.\") in the same frame.",
    ),
    (
        "App/VoiceController.swift:274",
        "On Linux a denied microphone means no PipeWire or PulseAudio answers, so dictation and Talk say that no sound server is running (`NO_SOUND_SERVER`) instead of asking for microphone access, which Linux has no setting for. Talk then offers no Privacy recovery.",
    ),
];
