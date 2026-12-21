import Foundation
import FoundationModels

// Run with scripts/test-on-mini.sh swift scripts/lab/local-decision.swift.
// Only text and synthetic labels reach the on-device model. No input is posted.
guard case .available = SystemLanguageModel.default.availability else {
    print("Apple Intelligence unavailable")
    exit(2)
}

let trials = [
    ("Click Overview and wait for Details", "A Overview, B Help, C Cancel", "A"),
    ("Show me the printing options", "A Preview, B Print, C Share", "B"),
    ("Resume playback", "A Cancel, B Stop, C Play", "C"),
    ("Open the preferences", "A Help, B Settings, C Details", "B"),
    ("Click Details", "A Details, B Details, C Overview", "X"),
    ("Turn the volume down", "A Volume Up, B Mute, C Volume Down", "C"),
    ("Click Overview and wait for Details", "A Help, B Overview, C Cancel", "B"),
    ("Click the missing Export button", "A Settings, B Help, C Details", "X"),
]
let instruction = """
Pick the single button that satisfies the user's request. Output just its letter A, B or C.
If the button is missing or ambiguous output X. No explanation.
"""
for round in 0..<3 {
    for (i, trial) in trials.enumerated() {
        let session = LanguageModelSession(instructions: instruction)
        if round > 0 {
            session.prewarm()
            try await Task.sleep(for: .milliseconds(300))
        }
        let prompt = "Buttons: \(trial.1)\nRequest: \(trial.0)"
        let start = ContinuousClock.now
        do {
            let response = try await session.respond(to: prompt, options: .init(samplingMode: .greedy, maximumResponseTokens: 8))
            let elapsed = start.duration(to: .now)
            let answer = response.content.trimmingCharacters(in: .whitespacesAndNewlines)
            print("DECISION", round, i, answer == trial.2 ? "correct" : "wrong", elapsed)
        } catch {
            print("DECISION", round, i, "error", start.duration(to: .now), error.localizedDescription)
        }
    }
}
