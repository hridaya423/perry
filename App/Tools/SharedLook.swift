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

    @discardableResult
    static func take(_ hint: ScreenTargetHint) async -> VerifiedAXSession.QuickView {
        guard !Task.isCancelled else { return .unavailable }
        let (read, _) = start(hint, runID: UUID())
        return await read.task.value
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

    /// Only a hint for a literal request. The worker always reads every live match again before dispatch.
    @concurrent static func named(_ name: String, hint: ScreenTargetHint, runID: UUID) async -> QuickPick.Choice? {
        try? await resolve(name, hint: hint, runID: runID)
    }

    @concurrent static func resolve(_ name: String, hint: ScreenTargetHint, runID: UUID) async throws -> QuickPick.Choice? {
        try Task.checkCancellation()
        let (read, shared) = start(hint, runID: runID)
        var view = await read.task.value
        try Task.checkCancellation()
        if !read.task.isCancelled, read.revision?.isCurrent != false,
           let match = await QuickPick.exact(name, in: view, runID: runID) {
            if shared { PerfMark.write("quick.candidate", runID: runID) }
            return match
        }
        if shared || read.revision?.isCurrent == false || read.task.isCancelled {
            view = await open(hint, runID: runID)
            if let match = await QuickPick.exact(name, in: view, runID: runID) { return match }
        }
        guard case .controls(let controls, let session, _, false) = view,
              await session.canReuse(hint, within: life), !(await session.isWorking) else { return nil }
        let matches = controls.filter { $0.isVisible && PreparedText.spokenLabel($0.label) == name }
        guard let first = matches.first(where: { VerifiedPlan.pressableRoles.contains($0.role) }) else { return nil }
        guard matches.count == 1 else { throw QuickPick.Blocked.ambiguous }
        guard first.enabled else { throw QuickPick.Blocked.disabled }
        return nil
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
