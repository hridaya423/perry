use perry_platform::testing::language::TableLanguageDetector;
use perry_voice::language::locale_identifier;

struct Fixture {
    transcript: &'static str,
    detected: &'static str,
    expected: &'static str,
    supported: &'static [&'static str],
}

const FIXTURES: [Fixture; 7] = [
    Fixture {
        transcript: "The quick brown fox jumps over the lazy dog. Please open the settings window.",
        detected: "en",
        expected: "en-US",
        supported: &["en-US", "fr-FR"],
    },
    Fixture {
        transcript: "El zorro marrón salta sobre el perro perezoso. Abre la ventana de configuración.",
        detected: "es",
        expected: "es-ES",
        supported: &["en-US", "es-ES"],
    },
    Fixture {
        transcript: "Le rapide renard brun saute par-dessus le chien paresseux. Ouvre la fenêtre des réglages.",
        detected: "fr",
        expected: "fr-FR",
        supported: &["fr-FR", "en-US"],
    },
    Fixture {
        transcript: "Der schnelle braune Fuchs springt über den faulen Hund. Öffne bitte das Einstellungsfenster.",
        detected: "de",
        expected: "de-DE",
        supported: &["de-DE", "en-US"],
    },
    Fixture {
        transcript: "素早い茶色のキツネが怠惰な犬を飛び越えます。設定ウインドウを開いてください。",
        detected: "ja",
        expected: "ja-JP",
        supported: &["en-US", "ja-JP"],
    },
    Fixture {
        transcript: "快速的棕色狐狸跳过了懒狗。请打开设置窗口。",
        detected: "zh-Hans",
        expected: "zh-CN",
        supported: &["en-US", "zh-CN"],
    },
    Fixture {
        transcript: "O raposo castanho rápido salta sobre o cão preguiçoso. Abra a janela de definições.",
        detected: "pt",
        expected: "pt-PT",
        supported: &["pt-PT", "en-US"],
    },
];

fn detector() -> TableLanguageDetector {
    TableLanguageDetector {
        table: FIXTURES.iter().map(|fixture| (fixture.transcript.to_owned(), fixture.detected.to_owned())).collect(),
    }
}

fn supported(identifiers: &[&str]) -> Vec<String> {
    identifiers.iter().map(|identifier| (*identifier).to_owned()).collect()
}

#[test]
fn test_multilingual_fixtures_resolve_to_exact_supported_locales() {
    let detector = detector();
    for fixture in &FIXTURES {
        let detected = locale_identifier(&detector, fixture.transcript, &supported(fixture.supported));
        assert_eq!(detected.as_deref(), Some(fixture.expected), "{}", fixture.transcript);
        assert!(fixture.supported.contains(&detected.as_deref().unwrap_or("")));
    }
}

#[test]
fn test_unsupported_detected_language_is_filtered_out() {
    let spanish = FIXTURES.iter().find(|fixture| fixture.expected == "es-ES").unwrap();
    assert_eq!(locale_identifier(&detector(), spanish.transcript, &supported(&["en-US", "fr-FR"])), None);
}
