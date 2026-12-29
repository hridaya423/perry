import Foundation
import os

/// Speech revisions share the window read, never the decision to act.
enum SharedLook {
    private struct Read: Sendable {
        let hint: ScreenTargetHint
        let revision: WindowRevision?
        let task: Task<VerifiedAXSession.QuickView, Never>
    }

    private static let last = OSAllocatedUnfairLock<Read?>(initialState: nil)
    private static let life: Duration = .milliseconds(250)
    private static let candidateLife: Duration = .seconds(3)

    static func take(_ hint: ScreenTargetHint) async {
        guard !Task.isCancelled else { return }
        let (read, _) = start(hint, runID: UUID())
        _ = await read.task.value
    }

    private static func start(_ hint: ScreenTargetHint, runID: UUID) -> (Read, shared: Bool) {
        last.withLock { current in
            if let current, current.hint == hint, current.revision?.isCurrent != false { return (current, true) }
            current?.task.cancel()
            let read = Read(hint: hint, revision: hint.processID.map { WindowRevision(pid: $0) }, task: Task(priority: .userInitiated) {
                await VerifiedAXSession.open(hint, runID: runID, budget: QuickPick.readLimit, mayClick: true)
            })
            current = read
            Task {
                _ = await read.task.value
                try? await Task.sleep(for: candidateLife)
                discard(read)
            }
            return (read, false)
        }
    }

    private static func discard(_ read: Read) {
        last.withLock { current in
            if current?.task == read.task { current = nil }
        }
    }

    static func hasCandidate(_ name: String, hint: ScreenTargetHint, runID: UUID) async -> Bool {
        guard let read = last.withLock({ $0 }), read.hint == hint, read.revision?.isCurrent == true,
              !Task.isCancelled, !read.task.isCancelled else { return false }
        let match = await QuickPick.exact(name, in: read.task.value, runID: runID)
        return match != nil && read.revision?.isCurrent == true && !read.task.isCancelled
    }

    /// Only a hint for a literal request. The worker always reads every live match again before dispatch.
    @concurrent static func named(_ name: String, hint: ScreenTargetHint, runID: UUID) async -> QuickPick.Choice? {
        guard !Task.isCancelled else { return nil }
        let (read, shared) = start(hint, runID: runID)
        let view = await read.task.value
        if !read.task.isCancelled, read.revision?.isCurrent != false,
           let match = await QuickPick.exact(name, in: view, runID: runID) {
            if shared { PerfMark.write("quick.candidate", runID: runID) }
            return match
        }
        guard shared, !Task.isCancelled else { return nil }
        discard(read)
        return await QuickPick.exact(name, in: open(hint, runID: runID), runID: runID)
    }

    @concurrent static func open(_ hint: ScreenTargetHint, runID: UUID) async -> VerifiedAXSession.QuickView {
        guard !Task.isCancelled else { return .unavailable }
        let (read, shared) = start(hint, runID: runID)
        let view = await read.task.value
        guard !Task.isCancelled else { return .unavailable }
        if !shared, !read.task.isCancelled { return view }
        if case .controls(_, let session, _, _) = view, await session.canReuse(hint, within: life),
           last.withLock({ $0?.task == read.task }), !Task.isCancelled {
            PerfMark.write("quick.shared", runID: runID)
            return view
        }
        discard(read)
        PerfMark.write("quick.invalidated", runID: runID)
        guard !Task.isCancelled else { return .unavailable }
        return await VerifiedAXSession.open(hint, runID: runID, budget: QuickPick.readLimit, mayClick: true)
    }

    static func forget() {
        let read = last.withLock { current in
            defer { current = nil }
            return current
        }
        read?.task.cancel()
        MenuCommand.forget()
    }
}
