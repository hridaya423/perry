import Foundation
import os

/// Speech revisions share the window read, never the decision to act.
enum SharedLook {
    private struct Read: Sendable {
        let hint: ScreenTargetHint
        let task: Task<VerifiedAXSession.QuickView, Never>
    }

    private static let last = OSAllocatedUnfairLock<Read?>(initialState: nil)
    private static let life: Duration = .milliseconds(250)

    static func take(_ hint: ScreenTargetHint) async {
        guard !Task.isCancelled else { return }
        let read = last.withLock { current -> Read in
            if let current, current.hint == hint { return current }
            current?.task.cancel()
            let read = Read(hint: hint, task: Task(priority: .userInitiated) {
                await VerifiedAXSession.open(hint, runID: UUID(), budget: QuickPick.readLimit, mayClick: true)
            })
            current = read
            Task {
                _ = await read.task.value
                try? await Task.sleep(for: life)
                discard(read)
            }
            return read
        }
        _ = await read.task.value
    }

    private static func discard(_ read: Read) {
        last.withLock { current in
            if current?.task == read.task { current = nil }
        }
    }

    @concurrent static func open(_ hint: ScreenTargetHint, runID: UUID) async -> VerifiedAXSession.QuickView {
        if let read = last.withLock({ $0 }), read.hint == hint {
            let view = await read.task.value
            if case .controls(_, let session, _, _) = view, await session.canReuse(hint, within: life),
               last.withLock({ $0?.task == read.task }), !Task.isCancelled {
                PerfMark.write("quick.shared", runID: runID)
                return view
            }
            discard(read)
            PerfMark.write("quick.invalidated", runID: runID)
        }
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
