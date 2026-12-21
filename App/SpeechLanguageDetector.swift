import Foundation
import NaturalLanguage

enum SpeechLanguageDetector {
    static func localeIdentifier(for transcript: String, supportedIdentifiers: [String]) -> String? {
        let normalized = transcript.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !normalized.isEmpty else { return nil }

        let recognizer = NLLanguageRecognizer()
        recognizer.processString(normalized)
        guard let language = recognizer.dominantLanguage else { return nil }

        guard let detectedCode = languageCode(for: language.rawValue) else { return nil }
        return supportedIdentifiers.first { languageCode(for: $0) == detectedCode }
    }

    /// A replay re-recognizes the whole buffer, so it is worth paying only when the text is clearly not in the language the first engine ran in.
    static func warrantsReplay(
        transcript: String,
        activeLanguageCode: String,
        detectedLanguageCode: String,
        detectedMinimum: Double = 0.6,
        activeMaximum: Double = 0.25
    ) -> Bool {
        let normalized = transcript.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !normalized.isEmpty else { return false }
        let recognizer = NLLanguageRecognizer()
        recognizer.processString(normalized)
        let hypotheses = recognizer.languageHypotheses(withMaximum: 5)
        func probability(of code: String) -> Double {
            hypotheses.first { languageCode(for: $0.key.rawValue) == code.lowercased() }?.value ?? 0
        }
        return probability(of: detectedLanguageCode) >= detectedMinimum && probability(of: activeLanguageCode) <= activeMaximum
    }

    private static func languageCode(for identifier: String) -> String? {
        Locale(identifier: identifier).language.languageCode?.identifier.lowercased()
    }
}
