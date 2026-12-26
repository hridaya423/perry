import Foundation
import os
import PerryCore

/// Runs the hands-free end-of-turn detector on the audio thread. Only decisions and throttled meter updates reach
/// the main actor, so a 20 ms buffer cadence no longer costs a main-actor task per buffer.
final class ClickEndpointer: @unchecked Sendable {
    enum Outcome: Equatable, Sendable {
        case meter(level: Double, progress: Double)
        case pending
        case resumed
        case commit
        case abort
    }

    private struct State {
        var generation = -1
        var detector: EndOfTurnDetector?
        var tail = SpeechReleaseTail()
        var frames = 0
        var meteredAt = -TimeInterval.infinity
    }

    private let lock = OSAllocatedUnfairLock(initialState: State())
    static let meterInterval: TimeInterval = 0.05

    func arm(generation: Int, startedAt: TimeInterval, parameters: EndOfTurnDetector.Parameters = .init()) {
        lock.withLock { $0 = State(generation: generation, detector: EndOfTurnDetector(startedAt: startedAt, parameters: parameters)) }
    }

    func disarm() {
        lock.withLock { $0.detector = nil }
    }

    func frame(rms: Double, at time: TimeInterval, generation: Int) -> Outcome? {
        lock.withLock { state in
            guard state.generation == generation, state.detector != nil else { return nil }
            state.frames += 1
            state.tail.record(time: time, rms: rms)
            var progress = 0.0
            switch state.detector?.frame(at: time, rms: rms) {
            case .commit?:
                state.detector = nil
                return .commit
            case .abort?:
                state.detector = nil
                return .abort
            case .pending?:
                return .pending
            case .resumed?:
                return .resumed
            case .silence(_, let value)?:
                progress = value
            default:
                break
            }
            guard time - state.meteredAt >= Self.meterInterval else { return nil }
            state.meteredAt = time
            return .meter(level: min(max((20 * log10(max(rms, 1e-7)) + 60) / 50, 0), 1), progress: progress)
        }
    }

    func transcript(_ text: String, at time: TimeInterval, generation: Int) -> Outcome? {
        lock.withLock { state in
            guard state.generation == generation, state.detector != nil else { return nil }
            switch state.detector?.transcript(at: time, text: text, lastWordEnd: 0) {
            case .resumed?: return .resumed
            default: return nil
            }
        }
    }

    /// The wait that lets audio already spoken before an explicit send reach the recognizer. Zero when nothing is
    /// outstanding or when no audio has been heard, so a send with no speech stays immediate.
    func releasePad(now: TimeInterval, latency: TimeInterval, generation: Int) -> Duration {
        lock.withLock { state in
            guard state.generation == generation, state.frames > 0 else { return .zero }
            return state.tail.pad(now: now, latency: latency)
        }
    }
}
