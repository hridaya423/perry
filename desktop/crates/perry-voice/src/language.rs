//! `App/SpeechLanguageDetector.swift`.

use perry_platform::language::LanguageDetector;

/// The supported recognizer locale whose language matches the transcript's
/// dominant language, or `None` when the detector is unsure or the language
/// is not supported.
pub fn locale_identifier(detector: &dyn LanguageDetector, transcript: &str, supported: &[String]) -> Option<String> {
    let normalized = transcript.trim();
    if normalized.is_empty() {
        return None;
    }
    let detected = language_code(&detector.detect(normalized)?)?;
    supported.iter().find(|identifier| language_code(identifier).as_deref() == Some(detected.as_str())).cloned()
}

/// `Locale(identifier:).language.languageCode`, lower-cased: the part
/// before the first `-` or `_`.
pub fn language_code(identifier: &str) -> Option<String> {
    let code = identifier.split(['-', '_']).next()?.trim();
    (!code.is_empty() && code.chars().all(|character| character.is_ascii_alphabetic())).then(|| code.to_lowercase())
}
