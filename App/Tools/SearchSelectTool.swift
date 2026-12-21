import AppKit
import Foundation
import PerryBrain
import PerryRuntimes

/// Registers `ui.searchSelect` only when `PERRY_PREPARED_ACT=1`. With the flag off the tool does not exist, so the
/// model cannot see or call it and the ordinary ui.type then ui.click path is untouched.
struct SearchSelectTools {
    let workers: ScreenWorkerService
    let lease: ForegroundWorkerLease?
    let observations: AgentObservationStore
    var enabled = PreparedAct.enabledInEnvironment

    var executors: [any ToolExecutor] {
        guard enabled else { return [] }
        return [SearchSelectExecutor(worker: ToolWorkerContext(workers: workers, lease: lease, observations: observations))]
    }
}

struct SearchSelectExecutor: ToolExecutor {
    static let name = "ui.searchSelect"

    let worker: ToolWorkerContext
    var timing = PreparedActTiming()

    var spec: ToolSpec {
        ToolSpec(
            name: Self.name,
            description: "After screen.observe, search the foreground window by exact item name. In Finder, select a visible exact file in the focused column directly. Otherwise type query into an empty search field, selects a single new matching result and checks selection. Never opens it. On uncertainty inspect the returned window before doing anything else. The query may remain in the field.",
            inputSchema: .object([
                "type": .string("object"),
                "properties": .object([
                    "visibleOnly": .object(["type": .string("boolean"), "description": .string("Only select an exact file in Finder’s focused column. Never type or search.")]),
                    "query": .object(["type": .string("string"), "description": .string("The exact name of the item, typed into the search field and matched against result rows")]),
                    "elementID": .object(["type": .string("string"), "description": .string("The search field's id from screen.observe; optional when the window has exactly one search field")]),
                    "bundleID": .object(["type": .string("string"), "description": .string("App to target; must be the app of the latest screen.observe")]),
                ]),
                "required": .array([.string("query")]),
            ]),
            tier: .yellow,
            surfaces: [.agent],
            requiredCapabilities: [.tools, .vision]
        )
    }

    func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
        func fail(_ message: String) -> ToolResult { .text(call.id, "\(Self.name): \(message)", isError: true) }
        guard PreparedAct.enabledInEnvironment else { return fail("this fast path is off") }
        guard !context.unattended else { return fail("requires a foreground task") }
        guard let queryText = call.arguments["query"]?.stringValue else { return fail("needs query") }
        let query: PreparedQuery
        do {
            query = try PreparedQuery(queryText)
        } catch {
            return fail((error as? PreparedArmError)?.explanation ?? "bad query")
        }
        let observations = worker.observations
        let runID = context.runID
        guard let snapshot = observations.snapshot(runID: runID), let window = snapshot.window else {
            return fail("run screen.observe first")
        }
        if snapshot.liveDropped { return fail("the last view is out of date, and I sent nothing. Run screen.observe again, then retry.") }
        if let bundleID = call.arguments["bundleID"]?.stringValue,
           bundleID.caseInsensitiveCompare(window.bundleID) != .orderedSame {
            return fail("\(bundleID) is not the app of the latest screen.observe, and I sent nothing. Run screen.observe on it first.")
        }
        var fieldHint: PreparedFieldHint?
        if let elementID = call.arguments["elementID"]?.stringValue {
            guard let element = observations.resolveElement(elementID, runID: runID) else {
                return fail("element \(elementID) is stale or unknown. Run screen.observe again.")
            }
            fieldHint = PreparedFieldHint(role: element.role, label: element.label)
        }
        guard let identity = observedWindow(window.bundleID, observations: observations, runID: runID) else {
            return fail("the observed window has no stable identity")
        }
        if fieldHint == nil, window.bundleID == "com.apple.finder" {
            let outcome = try await worker.withWorker(runID: runID, resources: targetResources(window.bundleID)) { _ in
                try await FinderColumnSelection.select(queryText, in: window)
            }
            switch outcome {
            case .unavailable: break
            case .selected, .uncertain:
                _ = try observations.prepareCapture(runID: runID)
                guard outcome == .selected else { return fail("Finder selection is uncertain. Observe again before acting. Do not retry.") }
                PerfMark.write("prepared.act.verified.finder", runID: runID)
                return .text(call.id, "Finder confirmed the exact file is selected. It was not opened. Observe again before using element IDs.")
            }
        }
        if call.arguments["visibleOnly"] == .bool(true) { return fail("No verified visible file. Nothing was sent.") }
        let engagedPID = await bringForward(window.bundleID, observations: observations, context: context)
        guard engagedPID == window.processID else { return fail("the selected app is no longer active") }
        let hint = try observations.prepareCapture(runID: runID)
        let job = SearchSelectJob(
            callID: call.id, runID: runID, queryText: queryText, query: query, fieldHint: fieldHint, window: window,
            hint: hint, expectedWindow: identity,
            engagedPID: engagedPID, observations: observations, timing: timing
        )
        return try await worker.withWorker(runID: runID, resources: targetResources(window.bundleID)) { handle in
            try await job.run(on: handle)
        }
    }
}

private struct SearchSelectJob: Sendable {
    let callID: String
    let runID: UUID
    let queryText: String
    let query: PreparedQuery
    let fieldHint: PreparedFieldHint?
    let window: ScreenWindowTarget
    let hint: ScreenTargetHint
    let expectedWindow: ExecutableAction.WindowIdentity
    let engagedPID: pid_t?
    let observations: AgentObservationStore
    let timing: PreparedActTiming

    private var name: String { SearchSelectExecutor.name }
    private var shown: String { "\u{201C}\(queryText.prefix(80))\u{201D}" }

    func run(on handle: ScreenWorkerHandle) async throws -> ToolResult {
        try Task.checkCancellation()
        try await requireFrontmost(engagedPID)
        let monitor = AXAppChangeMonitor()
        guard monitor.arm(pid: window.processID) != nil else {
            return untouched("I can't watch this app for changes, so I can't show its results are current")
        }
        defer { monitor.release() }
        let clock: @Sendable () -> Double = { ProcessInfo.processInfo.systemUptime }

        let before = monitor.changeCount
        let first: ScreenCapturedWindow
        do {
            first = try await handle.capture(target: hint, purpose: .elements)
        } catch is CancellationError {
            throw CancellationError()
        } catch {
            return untouched(error.localizedDescription)
        }
        let target = first.target
        guard PreparedWindow(target) == PreparedWindow(window) else {
            return untouched("the window changed since screen.observe")
        }
        guard first.treeComplete else { return untouched("the window's control list was cut short") }
        let elements = observedElements(first)
        guard !elements.contains(where: { PreparedGuards.modalRoles.contains($0.role) }) else {
            return untouched("a dialog or sheet is open")
        }
        let field: ObservedElement
        switch PreparedAct.searchField(in: elements, hint: fieldHint) {
        case .success(let found): field = found
        case .failure(let problem): return untouched(problem.explanation)
        }
        guard let region = PreparedAct.resultsRegion(in: first) else {
            return untouched("I can't find the results area of this window")
        }
        let intent: PreparedIntent
        do {
            intent = try PreparedIntent(
                runID: runID, window: PreparedWindow(target), rule: .searchResult(query), scope: region,
                armedAt: clock(), lifetime: timing.lifetime
            )
        } catch {
            return untouched("internal timing error")
        }
        let baseline = PreparedObservation(captured: first, runID: runID, sequence: 0, at: clock(), changeCount: before)

        try Task.checkCancellation()
        try await requireFrontmost(engagedPID)
        guard monitor.changeCount == before else { return untouched("the window changed during the search field check") }
        do {
            _ = try await handle.execute(ComputerAction(
                stepID: "\(callID)-type",
                operation: .typeText(text: queryText, target: .element(id: field.id, label: field.label.isEmpty ? nil : field.label, point: nil)),
                expectedWindow: expectedWindow, requiresSnapshotToken: true
            ))
        } catch let error as ScreenDriverError where error.neverReachedApp {
            return untouched(error.localizedDescription)
        } catch is CancellationError {
            throw CancellationError()
        } catch {
            mark("typeUncertain")
            return await finish(
                "I typed \(shown) into the search field, but the app may not have received all of it (\(error.localizedDescription)). Do not call ui.searchSelect again and do not retype it. Look at the window below, then decide.",
                isError: true, handle: handle
            )
        }

        mark("typed")
        let observer = PreparedActPorts(
            observe: { sequence in
                let count = monitor.changeCount
                let at = clock()
                let captured = try await handle.capture(target: hint, purpose: .elements)
                return PreparedObservation(captured: captured, runID: runID, sequence: sequence, at: at, changeCount: count)
            },
            changeCount: { monitor.changeCount },
            now: clock,
            waitForChange: { limit in
                _ = await monitor.waitForChange(pid: window.processID, within: .seconds(limit))
            },
            pause: { try await Task.sleep(for: .seconds($0)) }
        )
        let awaited: PreparedAwaitResult
        do {
            awaited = try await PreparedAwait.result(intent, baseline: baseline, ports: observer, timing: timing)
        } catch is CancellationError {
            throw CancellationError()
        } catch {
            mark("lostWindow")
            return await finish(
                "I typed \(shown) but lost sight of the window (\(error.localizedDescription)), so I selected nothing. The query is still in the search field.",
                isError: true, handle: handle
            )
        }
        let candidate: PreparedCandidate
        let generation: Int
        switch awaited {
        case .refused(let refusal):
            return await notSelected(refusal.explanation, key: refusal.key, handle: handle)
        case .timedOut(let last):
            let detail = last.map { " Last check: \($0.explanation)." } ?? ""
            return await notSelected("the results never settled on exactly one row with that name within \(Int(timing.deadline)) seconds.\(detail)", key: "timedOut", handle: handle)
        case .ready(let ready, let readyCount):
            guard monitor.changeCount == readyCount else {
                return await notSelected(PreparedRefusal.staleEvidence.explanation, key: PreparedRefusal.staleEvidence.key, handle: handle)
            }
            mark("ready")
            generation = readyCount
            candidate = ready
        }

        try Task.checkCancellation()
        let ports = PreparedSelectionPorts(
            select: { [queryText] candidate in
                do { try await requireFrontmost(engagedPID) }
                catch { return .contradicted("the app lost focus") }
                return await PreparedAXSelection.select(candidate, query: queryText) {
                    monitor.changeCount == generation && !Task.isCancelled
                }
            },
            click: { candidate in
                try Task.checkCancellation()
                guard monitor.changeCount == generation else { throw PreparedClickError.notSent("the results changed") }
                try await click(candidate, on: handle)
            },
            probe: { [queryText] candidate in
                guard !Task.isCancelled else { return .unknown }
                if await PreparedAXSelection.probe(candidate, query: queryText) == .selected { return .selected }
                _ = await monitor.settle(since: generation, firstChange: .milliseconds(150), quiet: .milliseconds(12), limit: .milliseconds(150))
                guard !Task.isCancelled else { return .unknown }
                return await PreparedAXSelection.probe(candidate, query: queryText)
            }
        )
        let outcome = try await PreparedSelect.perform(candidate, ports: ports)
        switch outcome {
        case .verified(let method):
            mark("verified.\(method.rawValue)")
            return await finish(
                "Searched \(shown) and selected the one result named exactly that. It reads as selected (checked through \(method == .accessibility ? "accessibility" : "the app's controls")). It is only selected, not opened.",
                isError: false, handle: handle
            )
        case .unconfirmed(let method):
            mark("unconfirmed.\(method.rawValue)")
            return await finish(
                "Searched \(shown) and tried to select the matching result, but I can't confirm it is selected. Do not call ui.searchSelect again and do not click the same row blindly. Look at the window below, then decide.",
                isError: true, handle: handle
            )
        case .notAttempted(let reason):
            return await notSelected("the match was found but I did not select it: \(reason)", key: "notAttempted", handle: handle)
        }
    }

    private func click(_ candidate: PreparedCandidate, on handle: ScreenWorkerHandle) async throws {
        do {
            try await requireFrontmost(engagedPID)
        } catch {
            throw PreparedClickError.notSent("the app is no longer in front")
        }
        do {
            _ = try await handle.execute(ComputerAction(
                stepID: "\(callID)-select",
                operation: .click(.element(id: candidate.elementID, label: candidate.label, point: nil)),
                expectedWindow: expectedWindow, requiresSnapshotToken: true
            ))
        } catch let error as ScreenDriverError where error.neverReachedApp {
            throw PreparedClickError.notSent(error.localizedDescription)
        }
    }

    private func mark(_ outcome: String) {
        PerfMark.write("prepared.act.\(outcome)", runID: runID)
    }

    private func untouched(_ reason: String) -> ToolResult {
        mark("untouched")
        return .text(
            callID,
            "\(name): I sent nothing: \(reason). Use ui.type and ui.click, or run screen.observe and try again.",
            isError: true
        )
    }

    private func notSelected(_ reason: String, key: String, handle: ScreenWorkerHandle) async -> ToolResult {
        mark("refused.\(key)")
        return await finish(
            "Searched \(shown) but selected nothing: \(reason). The query is still in the search field. Pick the result yourself from the window below.",
            isError: true, handle: handle
        )
    }

    private func finish(_ message: String, isError: Bool, handle: ScreenWorkerHandle) async -> ToolResult {
        let text = "\(name): \(message)"
        guard !Task.isCancelled,
              let current = try? observations.prepareCapture(runID: runID),
              let after = try? await observeWindow(worker: handle, hint: current, observations: observations, runID: runID) else {
            return .text(callID, text, isError: isError)
        }
        return ToolResult(
            callID: callID,
            content: [.text("\(text)\nThe window after this is below. Element ids are refreshed, so use these ids from now on.")] + after,
            isError: isError
        )
    }
}

private extension ScreenDriverError {
    /// Errors raised before anything reaches the app. Every other failure leaves the action's effect unknown.
    var neverReachedApp: Bool {
        switch self {
        case .unavailable, .noTargetWindow, .targetNotFound, .staleTarget, .targetSessionMismatch, .protectedTarget,
             .unsupportedAction, .targetMismatch, .appBusy, .windowNotInFront, .toolRejected:
            true
        case .processExited, .requestTimedOut, .protocolFailure, .noScreenshot, .terminationUnconfirmed, .actionUnanswered:
            false
        }
    }
}
