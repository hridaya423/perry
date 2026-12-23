pub mod copy;
pub mod library;
pub mod offer;
pub mod recorder;
pub mod review;

/// Where this module deliberately differs from the Mac app, by Swift line.
pub const DIVERGENCES: &[(&str, &str)] = &[
    (
        "App/DemonstrationRecorder.swift:124",
        "Platform key events carry no typed characters, so the recorder derives them from the key code on a US layout, with Shift upper-casing letters only. Shifted symbols and other layouts record the unshifted US character.",
    ),
    (
        "App/DemonstrationRecorder.swift:104",
        "Keys wait behind a click whose element is still being looked up, so typing right after a click is recorded after it and into its field. Swift chained only clicks; a Mac's accessibility lookup usually finishes first, but on Linux the driver's lookup takes long enough that the typing came first and named the previous field.",
    ),
    (
        "App/DemonstrationRecorder.swift:111",
        "A click made while recording is kept when its element lookup starts after Done, because a slower lookup before it held it in the queue. Swift checked again that recording was on when the lookup began; a Mac's lookup is quick enough that this dropped nothing, but a Linux driver's lookup can take seconds.",
    ),
];
