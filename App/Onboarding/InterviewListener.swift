import AppKit
import PerryBrain
import PerryCore
import PerryGuide
import SwiftUI

@MainActor
final class InterviewListener: ObservableObject {
    @Published private(set) var listening = false
    private var input: DictationController?
    private var detector: EndOfTurnDetector?
    private var session: UUID?

    func start(onPartial: @escaping (String) -> Void, onDone: @escaping (String) -> Void) {
        guard session == nil else { return }
        let id = UUID()
        session = id
        Task { [weak self] in
            guard self?.session == id else { return }
            let allowed = await DictationController.ensurePermission()
            guard let self, self.session == id else { return }
            guard allowed else { return self.stop() }
            let input = DictationController(
                onTranscript: { [weak self] text in
                    Task { @MainActor in
                        guard let self, self.session == id else { return }
                        self.stop()
                        onDone(text)
                    }
                },
                onPartial: { [weak self] text in
                    Task { @MainActor in
                        guard let self, self.session == id, self.listening else { return }
                        onPartial(text)
                        _ = self.detector?.transcript(at: ProcessInfo.processInfo.systemUptime, text: text, lastWordEnd: 0)
                    }
                },
                onLevel: { [weak self] time, rms in
                    Task { @MainActor in
                        guard let self, self.session == id else { return }
                        self.level(rms, at: time)
                    }
                },
                onFailure: { [weak self] _ in
                    Task { @MainActor in
                        guard let self, self.session == id else { return }
                        self.stop()
                    }
                }
            )
            do {
                try input.start()
            } catch {
                return self.stop()
            }
            self.input = input
            self.detector = EndOfTurnDetector(startedAt: ProcessInfo.processInfo.systemUptime)
            self.listening = true
        }
    }

    func finish() {
        guard listening else { return }
        listening = false
        input?.finish()
    }

    func stop() {
        session = nil
        listening = false
        input?.cancel()
        input = nil
        detector = nil
    }

    private func level(_ rms: Double, at time: TimeInterval) {
        guard listening else { return }
        switch detector?.frame(at: time, rms: rms) {
        case .commit?: finish()
        case .abort?: stop()
        default: break
        }
    }
}
