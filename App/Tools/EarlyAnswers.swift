import Foundation
import os

/// Remembers the last question asked while the user was still talking. Its answer is used only for the very same question,
/// so a changed word, window or control means asking again.
final class EarlyAnswers<Question: Equatable & Sendable, Answer: Sendable>: Sendable {
    private struct Entry: Sendable {
        let question: Question
        let asked: ContinuousClock.Instant
        let answer: Task<Answer, Never>
        var isReady = false
    }

    static var life: Duration { .seconds(15) }

    private let last = OSAllocatedUnfairLock<Entry?>(initialState: nil)

    /// Replaces and cancels an earlier question. Cancelling the caller cancels this one.
    func ask(_ question: Question, _ body: @escaping @Sendable () async -> Answer) async {
        let answer: Task<Answer, Never>? = last.withLock { entry in
            if let entry, entry.question == question, !entry.answer.isCancelled { return nil }
            entry?.answer.cancel()
            let answer = Task(priority: .userInitiated, operation: body)
            entry = Entry(question: question, asked: .now, answer: answer)
            return answer
        }
        guard let answer else { return }
        await Self.wait(for: answer)
        last.withLock { entry in
            if entry?.answer == answer { entry?.isReady = true }
        }
    }

    /// A matching reply, optionally skipping questions that are still in flight.
    func answer(to question: Question, within life: Duration = EarlyAnswers.life, onlyIfReady: Bool = false) async -> Answer? {
        guard let entry = last.withLock({ $0 }), entry.question == question, !entry.answer.isCancelled,
              !onlyIfReady || entry.isReady,
              entry.asked.duration(to: .now) < life else { return nil }
        return await Self.wait(for: entry.answer)
    }

    var question: Question? { last.withLock { $0?.question } }

    func forget() {
        last.withLock { entry in
            entry?.answer.cancel()
            entry = nil
        }
    }

    @discardableResult
    private static func wait(for answer: Task<Answer, Never>) async -> Answer {
        await withTaskCancellationHandler { await answer.value } onCancel: { answer.cancel() }
    }
}
