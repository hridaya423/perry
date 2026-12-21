//! Spoken-language detection, in place of `NLLanguageRecognizer`.

pub trait LanguageDetector: Send + Sync {
    /// The dominant language of `text` as a BCP 47 tag, or `None` when unsure.
    fn detect(&self, text: &str) -> Option<String>;
}

/// Trigram and script detection with whatlang. It answers only when whatlang calls its guess
/// reliable; `NLLanguageRecognizer` has no such bar, but a wrong guess here switches the
/// dictation language.
#[derive(Debug, Default, Clone, Copy)]
pub struct WhatlangDetector;

impl LanguageDetector for WhatlangDetector {
    fn detect(&self, text: &str) -> Option<String> {
        let info = whatlang::detect(text).filter(whatlang::Info::is_reliable)?;
        bcp47(info.lang().code()).map(str::to_owned)
    }
}

/// The BCP 47 tag `NLLanguage` uses for a whatlang ISO 639-3 code.
pub fn bcp47(code: &str) -> Option<&'static str> {
    Some(match code {
        "afr" => "af",
        "aka" => "ak",
        "amh" => "am",
        "ara" => "ar",
        "aze" => "az",
        "bel" => "be",
        "ben" => "bn",
        "bul" => "bg",
        "cat" => "ca",
        "ces" => "cs",
        "cmn" => "zh-Hans",
        "cym" => "cy",
        "dan" => "da",
        "deu" => "de",
        "ell" => "el",
        "eng" => "en",
        "epo" => "eo",
        "est" => "et",
        "fin" => "fi",
        "fra" => "fr",
        "guj" => "gu",
        "heb" => "he",
        "hin" => "hi",
        "hrv" => "hr",
        "hun" => "hu",
        "hye" => "hy",
        "ind" => "id",
        "ita" => "it",
        "jav" => "jv",
        "jpn" => "ja",
        "kan" => "kn",
        "kat" => "ka",
        "khm" => "km",
        "kor" => "ko",
        "lat" => "la",
        "lav" => "lv",
        "lit" => "lt",
        "mal" => "ml",
        "mar" => "mr",
        "mkd" => "mk",
        "mya" => "my",
        "nep" => "ne",
        "nld" => "nl",
        "nob" => "nb",
        "ori" => "or",
        "pan" => "pa",
        "pes" => "fa",
        "pol" => "pl",
        "por" => "pt",
        "ron" => "ro",
        "rus" => "ru",
        "sin" => "si",
        "slk" => "sk",
        "slv" => "sl",
        "sna" => "sn",
        "spa" => "es",
        "srp" => "sr",
        "swe" => "sv",
        "tam" => "ta",
        "tel" => "te",
        "tgl" => "tl",
        "tha" => "th",
        "tuk" => "tk",
        "tur" => "tr",
        "ukr" => "uk",
        "urd" => "ur",
        "uzb" => "uz",
        "vie" => "vi",
        "yid" => "yi",
        "zul" => "zu",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whatlang_finds_the_dominant_language_as_a_bcp_47_tag() {
        let detector = WhatlangDetector;
        assert_eq!(
            detector.detect("Je voudrais réserver une table pour deux personnes ce soir, s'il vous plaît.").as_deref(),
            Some("fr")
        );
        assert_eq!(
            detector.detect("Could you please send the quarterly report to the whole team before Friday?").as_deref(),
            Some("en")
        );
        assert_eq!(detector.detect("Ich möchte morgen früh mit dem Zug nach Berlin fahren.").as_deref(), Some("de"));
        assert_eq!(detector.detect(""), None);
    }
}
