import Foundation
import os
import PerryBrain
import PerryGuide

struct VerifiedPlanTool: ToolExecutor {
    static let name = "ui.verifiedPlan"
    static let enabled = ProcessInfo.processInfo.environment["PERRY_PREPARED_ACT"].map { $0 == "1" } ?? true
    let worker: ToolWorkerContext
    var didDispatch: (@Sendable () -> Void)?
    /// A last press that only changes how the window looks ends the plan as soon as the picture is still, as `nothingChanged`.
    var trustsPicture = false

    var spec: ToolSpec { Self.schema }

    private static let schema: ToolSpec = {
        let step = JSONValue.object([
            "type": .string("array"), "items": .object(["type": .string("string")]),
            "minItems": .number(2), "maxItems": .number(4)
        ])
        return ToolSpec(
            name: Self.name,
            description: """
            After screen.observe, run known steps in one focused window. For a single action use the direct tool.
            Each step is an array of strings. Use exact unique labels.
            ["set","Field","old","new"] checks the old text, writes and verifies. Use "" for empty.
            ["click","Button","New label"] requires the new label to appear. ["wait","Label"] waits for it.
            For two possible views after one click, use ["branch","Button","A","B"], steps for A,
            ["else","B"], steps for B, ["end","Button"], then shared steps. Exactly one new label must appear.
            Both routes must be authorized. Omit say for branches.
            If the steps do everything the user asked, put a word or two for the user in say: Perry ends the task
            once every step is verified. Leave it out if anything is left to do or read back.
            No secrets, submissions, destructive actions or switching windows. On failure observe again before continuing.
            """,
            inputSchema: .object([
                "type": .string("object"), "additionalProperties": .bool(false),
                "properties": .object(["steps": .object([
                    "type": .string("array"), "items": step, "minItems": .number(1), "maxItems": .number(12)
                ]), "say": .object(["type": .string("string")])]),
                "required": .array([.string("steps")])
            ]),
            tier: .yellow, surfaces: [.agent], requiredCapabilities: [.tools, .vision]
        )
    }()

    func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
        guard Self.enabled, !context.unattended else {
            return .text(call.id, "Verified plans require an enabled foreground session.", isError: true)
        }
        let store = worker.observations
        let runID = context.runID
        guard let snapshot = store.snapshot(runID: runID), !snapshot.isStale,
              let target = snapshot.window, target.isOnScreen else {
            return .text(call.id, "Run screen.observe on the foreground window first.", isError: true)
        }
        let local = snapshot.localPlan
        if let local, local.callID != call.id || local.window != target {
            return .text(call.id, "The prepared request changed. Observe again.", isError: true)
        }
        let plan = try VerifiedPlan(wire: .object(["steps": call.arguments["steps"] ?? .null])).boundForExecution(to: local?.values ?? [:])
        guard !plan.isQuickPress || local != nil else {
            return .text(call.id, "Unknown step. Use set, click or wait.", isError: true)
        }
        return try await worker.withWorker(runID: runID, resources: targetResources(target.bundleID)) { _ in
            guard store.consumeWindow(target, runID: runID) else {
                return .text(call.id, "The observation changed. Observe again.", isError: true)
            }
            if let seen = local?.seen {
                PerfMark.write("plan.begin", runID: runID)
                defer { PerfMark.write("plan.end", runID: runID) }
                try await seen.press(mayContinue: { try await context.checkContinuation() }, didPress: {
                    AppActionJournal.shared.record(AppUndoCapture.planStep(.click, seen.control, pid: target.processID), run: runID)
                    store.writes(in: nil, runID: runID)
                    didDispatch?()
                    PerfMark.write("plan.dispatched", runID: runID)
                })
                PerfMark.write("plan.verified", runID: runID)
                return .text(call.id, "Pressed once, and the window changed. Observe again before using element IDs.")
            }
            let joined = await local?.joinRead()
            let session = joined?.session ?? local?.session ?? VerifiedAXSession(target: target)
            // Colours, a selection or a drawing change without any name changing, and waiting longer for one proves nothing.
            let settling = trustsPicture && plan.endsWithPlainPress ? await WindowEyes.Watch.begin(target, ifReady: true).map(WindowEyes.Watch.Settling.init) : nil
            let sent = OSAllocatedUnfairLock(initialState: 0)
            PerfMark.write("plan.begin", runID: runID)
            defer { PerfMark.write("plan.end", runID: runID) }
            let count = try await plan.run(spokenLabels: local != nil && context.surface == .talk, anchored: local?.anchor != nil,
                                           runID: runID, confirmPress: { control in
                try await context.checkContinuation()
                guard await session.confirmsPress(control) else { return false }
                PerfMark.write("plan.target_proof", runID: runID)
                return true
            }, read: { valueLabels in
                try await context.checkContinuation()
                do {
                    PerfMark.write("plan.read", runID: runID)
                    defer { PerfMark.write("plan.readback", runID: runID) }
                    let anchor = sent.withLock { $0 == 0 } ? local?.anchor : nil
                    if let joined, anchor != nil {
                        PerfMark.write("plan.joined", runID: runID)
                        return joined.controls
                    }
                    return try await session.readForPlan(valueLabels: valueLabels, anchor: anchor)
                } catch let failure as VerifiedAXSession.Failure {
                    PerfMark.write("plan.read_failed.\(failure)", runID: runID)
                    throw failure
                }
            }, perform: { action, control in
                try await context.checkContinuation()
                PerfMark.write("plan.perform", runID: runID)
                let undo = AppUndoCapture.planStep(action, control, pid: target.processID)
                do { try await session.perform(action, control, runID: runID) } catch {
                    PerfMark.write("plan.perform_failed.\(error as? VerifiedAXSession.Failure ?? .cancelled)", runID: runID)
                    // The app only turns down what it was sent. Every other failure comes before that.
                    if let failure = error as? VerifiedAXSession.Failure, failure != .rejected { throw NothingSent() }
                    throw error
                }
                AppActionJournal.shared.record(undo, run: runID)
                store.writes(in: nil, runID: runID)
                didDispatch?()
                sent.withLock { $0 += 1 }
                PerfMark.write("plan.dispatched", runID: runID)
                if action == .click { try await session.waitForPostedClick() }
            }, wake: { delay in
                PerfMark.write("plan.pending", runID: runID)
                guard let settling, sent.withLock({ $0 }) == plan.count else { return try await session.waitForChange(within: delay) }
                try await session.waitForChange(within: min(delay, .milliseconds(30)))
                guard await settling.isDone() else { return }
                PerfMark.write("plan.seen_only", runID: runID)
                throw VerifiedPlanError(reason: .nothingChanged, step: plan.count - 1, verified: plan.count - 1, possibleSideEffect: true, detail: nil)
            })
            try Task.checkCancellation()
            PerfMark.write("plan.verified", runID: runID)
            if local == nil, !plan.branches, let say = FinishClaim.sentence(call.arguments) {
                store.markFinished(callID: call.id, text: say, runID: runID)
            }
            return .text(call.id, "Verified all \(count) steps in order. Observe again before using element IDs.")
        }
    }
}
