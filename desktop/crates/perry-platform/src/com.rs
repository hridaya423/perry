use ::windows::Win32::System::Com::CoIncrementMTAUsage;

/// Keeps COM open for the whole process until Perry quits, for threads that never set it up.
/// Otherwise it closes, and Windows unloads the code behind it, when the last thread that did set
/// it up ends or finishes a call that did so briefly, such as a signature check.
pub(crate) fn keep_open() {
    static OPEN: std::sync::Once = std::sync::Once::new();
    // SAFETY: only counts a use of the multithreaded apartment, which is never given back.
    OPEN.call_once(|| drop(unsafe { CoIncrementMTAUsage() }));
}
