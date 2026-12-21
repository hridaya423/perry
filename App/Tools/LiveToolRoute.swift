import CoreGraphics
import Foundation
import PerryBrain
import PerryGuide

enum LiveToolRouteError: Error, Equatable {
    case unsupported
    case outsideView
}

enum LiveToolRoute {
    static func settle(for operation: ComputerAction.Operation) -> ScreenLiveSettle? {
        guard let policy = PostActionSettle(operation) else { return nil }
        return ScreenLiveSettle(trigger: .change, milliseconds: policy == .click ? 300 : 250)
    }

    static func actions(for operation: ComputerAction.Operation, viewSize: CGSize) throws -> [ScreenLiveAction] {
        guard viewSize.width.isFinite, viewSize.height.isFinite,
              viewSize.width >= 1, viewSize.height >= 1,
              viewSize.width <= maxViewEdge, viewSize.height <= maxViewEdge else { throw LiveToolRouteError.unsupported }
        if case .steps(let operations) = operation {
            guard (1...12).contains(operations.count) else { throw LiveToolRouteError.unsupported }
            return try operations.map { try action(for: $0, viewSize: viewSize) }
        }
        return [try action(for: operation, viewSize: viewSize)]
    }

    private static let maxViewEdge: CGFloat = 16_384
    private static let scrollAmounts = 1...50

    private static let shortcuts: [String: ScreenLiveShortcut] = ["f": .find, "a": .selectAll, "s": .save, "z": .undo]

    private static func action(for operation: ComputerAction.Operation, viewSize: CGSize) throws -> ScreenLiveAction {
        switch operation {
        case .click(let target): return .click(try control(target, viewSize))
        case .doubleClick(let target): return .doubleClick(try control(target, viewSize))
        case .rightClick(let target): return .rightClick(try control(target, viewSize))
        case .typeText(let text, let target):
            guard let target else { return .insert(text) }
            return .type(try control(target, viewSize), text: text)
        case .setValue(let value, let target):
            guard case .label(let label, nil) = target else { throw LiveToolRouteError.unsupported }
            let name = label.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !name.isEmpty else { throw LiveToolRouteError.unsupported }
            return .set(.name(name), value: value)
        case .scroll(let direction, let amount, let unit, let target):
            guard unit == nil || unit == .line, scrollAmounts.contains(amount),
                  let live = ScreenLiveAction.Direction(rawValue: direction.rawValue) else { throw LiveToolRouteError.unsupported }
            let point: (Int, Int)
            switch target {
            case nil: point = (Int(viewSize.width) / 2, Int(viewSize.height) / 2)
            case .point(let coordinates)?: point = try pixel(coordinates, viewSize)
            default: throw LiveToolRouteError.unsupported
            }
            return .scroll(x: point.0, y: point.1, direction: live, amount: amount)
        case .pressKey(let key, let modifiers, let target):
            guard target == nil else { throw LiveToolRouteError.unsupported }
            return try Self.key(key, modifiers: modifiers ?? [])
        case .hotkey(let keys, let target):
            guard target == nil, let key = keys.last else { throw LiveToolRouteError.unsupported }
            return try Self.key(key, modifiers: Array(keys.dropLast()))
        case .drag(let from, let to, let duration, let steps):
            guard duration == nil, steps == nil else { throw LiveToolRouteError.unsupported }
            let start = try pixel(from, viewSize)
            let end = try pixel(to, viewSize)
            return .drag(fromX: start.0, fromY: start.1, toX: end.0, toY: end.1)
        case .steps:
            throw LiveToolRouteError.unsupported
        }
    }

    private static func key(_ name: String, modifiers: [String]) throws -> ScreenLiveAction {
        let lowered = name.lowercased()
        let canonical = ["return": "enter", "esc": "escape"][lowered] ?? lowered
        let modifiers = modifiers.map { $0.lowercased() }
        if modifiers.isEmpty {
            guard let key = ScreenLiveKey(rawValue: canonical) else { throw LiveToolRouteError.unsupported }
            return .key(key)
        }
        guard modifiers == ["cmd"] || modifiers == ["command"], let shortcut = shortcuts[canonical] else {
            throw LiveToolRouteError.unsupported
        }
        return .shortcut(shortcut)
    }

    private static func control(_ target: ComputerTarget, _ size: CGSize) throws -> ScreenLiveControl {
        switch target {
        case .point(let point), .element(_, _, let point?), .label(_, let point?):
            let live = try pixel(point, size)
            return .point(x: live.0, y: live.1)
        case .label(let label, nil):
            let name = label.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !name.isEmpty else { throw LiveToolRouteError.unsupported }
            return .name(name)
        case .element(_, _, nil):
            throw LiveToolRouteError.unsupported
        }
    }

    static func pixel(_ point: ComputerCoordinates, _ size: CGSize) throws -> (Int, Int) {
        guard point.x.isFinite, point.y.isFinite,
              point.x >= 0, point.y >= 0,
              point.x < size.width, point.y < size.height,
              let x = Int(exactly: point.x.rounded(.down)), let y = Int(exactly: point.y.rounded(.down)) else {
            throw LiveToolRouteError.outsideView
        }
        return (x, y)
    }

    static func observe(
        worker: ScreenWorkerHandle,
        hint: ScreenTargetHint,
        observations: AgentObservationStore,
        runID: UUID
    ) async throws -> [ModelContentPart]? {
        guard !observations.isLiveOff(runID: runID), await worker.liveAvailability().isAvailable else { return nil }
        do {
            let view = try await worker.liveObserve(target: hint)
            return present(view, observations: observations, runID: runID)
        } catch is CancellationError {
            throw CancellationError()
        } catch let error as ScreenLiveError {
            switch error {
            case .unsupported, .unavailable, .disabled:
                observations.disableLive(runID: runID)
                return nil
            case .windowMismatch, .noView, .staleView:
                return nil
            case .stopped:
                throw CancellationError()
            case .protectedTarget:
                throw ScreenDriverError.protectedTarget
            case .busy, .invalidAction, .outcomeUncertain:
                throw error.driverError
            }
        }
    }

    static func present(_ view: ScreenLiveObservation, observations: AgentObservationStore, runID: UUID) -> [ModelContentPart]? {
        guard let size = view.imageSize, size.width >= 1, size.height >= 1 else {
            observations.disableLive(runID: runID)
            return nil
        }
        let window = CGRect(x: view.target.x, y: view.target.y, width: view.target.width, height: view.target.height)
        let previous = observations.snapshot(runID: runID)
        let outline = String(view.outline.prefix(6000))
        observations.store(
            AgentObservationStore.Snapshot(
                index: ElementIndex(elements: [], prefix: observations.nextIDPrefix(runID: runID)),
                window: view.target,
                screenshotData: view.image,
                windowBoundsAX: window,
                imageSize: size,
                driverScale: window.width > 0 ? size.width / window.width : 1,
                live: view.token,
                liveOutline: outline
            ),
            runID: runID
        )
        var summary: [String: JSONValue] = [
            "app": .string(view.target.bundleID),
            "window": .string(view.target.title),
            "onScreen": .bool(view.target.isOnScreen),
            "coordinates": .string("x, y are pixels in the screenshot below, from its top-left corner; ui tools take the same pixels, or a label for an exact control name"),
            "live": .bool(true),
            "elements": .array([]),
        ]
        summary["view"] = .number(Double(view.token.id))
        if let delta = OutlineDelta(previous: previous.flatMap { $0.window?.windowID == view.target.windowID ? $0.liveOutline : nil },
                                    current: outline, fresh: !view.windowChanged && !view.partial) {
            summary["controlsUnchanged"] = .number(Double(delta.unchanged))
            summary["controlsChanged"] = .string(delta.changed)
            if !delta.removed.isEmpty { summary["controlsRemoved"] = .string(delta.removed) }
            summary["controlsNote"] = .string("only controls that differ from the previous view are listed; the rest are as in that view")
        } else {
            summary["controls"] = .string(outline)
        }
        if view.partial { summary["complete"] = .string("no: the window's control list was cut short; use the screenshot") }
        if view.windowChanged { summary["windowChanged"] = .bool(true) }
        let notes = view.notes.filter { !$0.hasPrefix("Windows: ") }
        if !notes.isEmpty { summary["notes"] = .array(notes.map { .string($0) }) }
        return [.text(render(.object(summary))), .image(data: view.image, mimeType: view.imageMIMEType)]
    }

    static func perform(
        callID: String,
        name: String,
        message: String,
        actions: [ScreenLiveAction],
        settle: ScreenLiveSettle?,
        token: ScreenLiveViewToken,
        handle: ScreenWorkerHandle,
        observations: AgentObservationStore,
        runID: UUID
    ) async throws -> ToolResult {
        observations.dropLiveView(runID: runID)
        let turn: ScreenLiveTurn
        do {
            turn = try await handle.liveAct(actions, on: token, settle: settle)
        } catch let error as ScreenLiveError {
            switch error {
            case .stopped: throw CancellationError()
            case .staleView, .noView, .busy, .windowMismatch:
                return .text(callID, "\(name): the window changed since screen.observe, so I didn't act. Run screen.observe again.", isError: true)
            case .unsupported, .unavailable, .disabled:
                observations.disableLive(runID: runID)
                return .text(callID, "\(name): live control stopped, and I sent nothing. Run screen.observe again.", isError: true)
            default:
                return .text(callID, "\(name): \(error.localizedDescription)", isError: true)
            }
        }
        let next = turn.next.flatMap { present($0, observations: observations, runID: runID) }
        let summary = turn.summary
        let outcome = "\noutcome: " + render(outcomeSummary(turn, next: turn.next, presented: next != nil))
        switch turn.outcome {
        case .completed:
            var text: String
            if turn.sentUnconfirmed {
                text = "\(name): sent, but I can't confirm it worked. Check the window below before repeating anything."
            } else {
                text = message
            }
            if !summary.isEmpty { text += "\n\(summary)" }
            if next == nil {
                text += "\nNo fresh view came back. Run screen.observe before the next step."
            } else {
                text += "\nThe window after this action is below; it is the current view, so act on it directly."
            }
            return ToolResult(callID: callID, content: [.text(text + outcome)] + (next ?? []), isError: turn.sentUnconfirmed)
        case .notSent:
            return ToolResult(callID: callID, content: [.text("\(name): I sent nothing. \(summary)\nRun screen.observe again." + outcome)] + (next ?? []), isError: true)
        case .stoppedBeforeNext:
            let text = "\(name): stopped after \(turn.completed) of \(turn.requested) steps; the rest were not sent. \(summary)"
            return ToolResult(callID: callID, content: [.text(text + outcome)] + (next ?? []), isError: true)
        case .uncertain:
            let text = "\(name): the action may or may not have happened. Do not repeat it. Look at the window below, then decide. \(summary)"
            return ToolResult(callID: callID, content: [.text(text + outcome)] + (next ?? []), isError: true)
        }
    }

    /// The same facts as the sentence above in a form a model can key on: what happened, to which window, at which
    /// view, and what was left undone. `confirmed` is true only when every sent step was read back.
    static func outcomeSummary(_ turn: ScreenLiveTurn, next: ScreenLiveObservation?, presented: Bool) -> JSONValue {
        let status: String
        switch turn.outcome {
        case .completed: status = turn.sentUnconfirmed ? "sentUnconfirmed" : "confirmed"
        case .notSent: status = "notSent"
        case .stoppedBeforeNext: status = "stopped"
        case .uncertain: status = "uncertain"
        }
        func indices(_ wanted: (ScreenLiveReceipt.Status) -> Bool) -> JSONValue {
            .array(turn.receipts.filter { wanted($0.status) }.map { .number(Double($0.index)) })
        }
        var fields: [String: JSONValue] = [
            "status": .string(status),
            "confirmed": .bool(turn.outcome == .completed && !turn.sentUnconfirmed),
            "uncertain": .bool(turn.outcome == .uncertain || turn.sentUnconfirmed),
            "retrySafe": .bool(!turn.mustNotRetry),
            "steps": .object([
                "requested": .number(Double(turn.requested)),
                "attempted": .number(Double(turn.attempted)),
                "completed": .number(Double(turn.completed)),
                "remaining": .number(Double(max(turn.requested - turn.completed, 0))),
            ]),
            "unconfirmedSteps": indices { $0 == .sentUnconfirmed },
            "refusedSteps": indices { $0 == .refused || $0 == .failed },
            "freshView": .bool(presented),
        ]
        if let next {
            fields["target"] = .object(["app": .string(next.target.bundleID), "window": .string(next.target.title)])
            fields["view"] = .number(Double(next.token.id))
            if next.windowChanged { fields["windowChanged"] = .bool(true) }
        }
        return .object(fields)
    }

    struct OutlineDelta: Equatable {
        let unchanged: Int
        let changed: String
        let removed: String

        /// Nil unless the list is long, belongs to the same window as the previous view, and shrinks by at least
        /// a third. A window or layout change, or a partial list, always sends the full list.
        init?(previous: String?, current: String, fresh: Bool) {
            guard fresh, let previous, current.count > 1_200 else { return nil }
            let before = Set(previous.split(separator: "\n", omittingEmptySubsequences: true))
            let now = current.split(separator: "\n", omittingEmptySubsequences: true)
            guard !before.isEmpty, !now.isEmpty else { return nil }
            let nowSet = Set(now)
            let added = now.filter { !before.contains($0) }
            let gone = previous.split(separator: "\n", omittingEmptySubsequences: true).filter { !nowSet.contains($0) }
            let changed = added.joined(separator: "\n")
            let removed = gone.prefix(12).joined(separator: "\n")
            guard changed.count + removed.count < current.count * 2 / 3 else { return nil }
            self.unchanged = now.count - added.count
            self.changed = changed
            self.removed = removed
        }
    }

    private static func render(_ value: JSONValue) -> String {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys]
        guard let data = try? encoder.encode(value), let string = String(data: data, encoding: .utf8) else { return "{}" }
        return string
    }
}
