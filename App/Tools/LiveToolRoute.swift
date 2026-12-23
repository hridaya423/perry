import CoreGraphics
import Foundation
import ImageIO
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

    /// Models often give a scroll in pixels.
    static func lines(_ amount: Int) -> Int { min(max(amount > 50 ? amount / 40 : amount, 1), 50) }

    /// Why the driver can't do a step that could be asked for differently.
    static func problem(_ operation: ComputerAction.Operation) -> String? {
        switch operation {
        case .steps(let operations): operations.lazy.compactMap(problem).first
        case .pressKey(_, _, _?), .hotkey(_, _?): "a key goes wherever the cursor is, so it takes no elementID, x or y. Click the field in one step and press the key in the next"
        case .scroll(_, _, _, let target?) where (try? pixel(target)) == nil: "scroll takes x and y from the picture, not an elementID"
        default: nil
        }
    }

    private static func pixel(_ target: ComputerTarget) throws -> ComputerCoordinates {
        guard case .point(let point) = target else { throw LiveToolRouteError.unsupported }
        return point
    }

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
            switch target {
            case .label(_, nil), .element(_, _, nil): return .set(try control(target, viewSize), value: value)
            default: throw LiveToolRouteError.unsupported
            }
        case .scroll(let direction, let amount, let unit, let target):
            guard unit == nil || unit == .line, let live = ScreenLiveAction.Direction(rawValue: direction.rawValue) else { throw LiveToolRouteError.unsupported }
            let point: (Int, Int)
            switch target {
            case nil: point = (Int(viewSize.width) / 2, Int(viewSize.height) / 2)
            case .point(let coordinates)?: point = try pixel(coordinates, viewSize)
            default: throw LiveToolRouteError.unsupported
            }
            return .scroll(x: point.0, y: point.1, direction: live, amount: lines(amount))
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
        case .element(let id, _, nil):
            guard let row = LiveRows.number(id)?.row else { throw LiveToolRouteError.unsupported }
            return .row(row)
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
            case .unsupported, .disabled:
                observations.disableLive(runID: runID, forGood: true)
                return nil
            case .unavailable(let reason):
                PerfMark.write("live.unavailable.\(reason.prefix(60))", runID: runID)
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

    /// The control list without what says nothing to a model: made-up identifiers, the actions a role implies, ruler marks. Real names then fit.
    static func slim(_ outline: String) -> String {
        outline.replacing(#/(?: ?\b(?:id=_NS:\d+|(?:custom_)?actions=\[[^\]]*\]))+/#, with: "")
            .replacing(" []", with: "")
            .replacing("[ help=", with: "[help=")
            .split(separator: "\n", omittingEmptySubsequences: true)
            .filter { !$0.contains(" AXRulerMarker") && !$0.hasSuffix(#"AXStaticText = """#) }
            .joined(separator: "\n")
    }

    /// The driver takes PNGs, which are five times the size and keep the model waiting about 0.1 s longer.
    static func picture(_ data: Data, mimeType: String) -> ModelContentPart {
        guard mimeType == "image/png", let image = CGImageSourceCreateWithData(data as CFData, nil).flatMap({ CGImageSourceCreateImageAtIndex($0, 0, nil) }),
              let jpeg = ModelImage.jpeg(image, quality: ModelImage.sentQuality), jpeg.count < data.count else { return .image(data: data, mimeType: mimeType) }
        return .image(data: jpeg, mimeType: "image/jpeg")
    }

    private static func isFrozen(_ outline: String) -> Bool { outline.contains("after 0 node(s)") }

    static func present(_ view: ScreenLiveObservation, observations: AgentObservationStore, runID: UUID) -> [ModelContentPart]? {
        guard let size = view.imageSize, size.width >= 1, size.height >= 1 else {
            observations.disableLive(runID: runID)
            return nil
        }
        let window = CGRect(x: view.target.x, y: view.target.y, width: view.target.width, height: view.target.height)
        let previous = observations.snapshot(runID: runID)
        let outline = String(slim(view.outline).prefix(6000))
        observations.store(
            AgentObservationStore.Snapshot(
                index: ElementIndex(elements: [], prefix: observations.nextIDPrefix(runID: runID)),
                window: view.target,
                screenshotData: view.image,
                windowBoundsAX: window,
                imageSize: size,
                driverScale: window.width > 0 ? size.width / window.width : 1,
                live: view.token,
                liveOutline: outline,
                liveRows: LiveRows(view),
                liveNames: LiveRows.names(in: view.outline),
                isFirstLive: previous?.liveOutline == nil
            ),
            runID: runID
        )
        var summary: [String: JSONValue] = [
            "app": .string(view.target.bundleID),
            "window": .string(view.target.title),
            "onScreen": .bool(view.target.isOnScreen),
            "coordinates": .string("x, y are pixels in the screenshot below, from its top-left corner; click takes the same pixels, or this view and the number a control has in brackets, like click \(view.token.id):12"),
            "live": .bool(true),
            "elements": .array([]),
        ]
        summary["view"] = .number(Double(view.token.id))
        if let age = observations.age(runID: runID) { summary["taken"] = .string(age) }
        if let delta = OutlineDelta(previous: previous.flatMap { $0.window?.windowID == view.target.windowID ? $0.liveOutline : nil },
                                    current: outline, fresh: !view.windowChanged && !view.partial) {
            summary["controlsUnchanged"] = .number(Double(delta.unchanged))
            summary["controlsChanged"] = .string(delta.changed)
            if !delta.removed.isEmpty { summary["controlsRemoved"] = .string(delta.removed) }
            summary["controlsNote"] = .string("only controls that differ from the previous view are listed; the rest are as in that view")
        } else {
            summary["controls"] = .string(outline)
        }
        if view.partial {
            summary["complete"] = .string(isFrozen(outline)
                ? previous?.liveOutline.map(isFrozen) == true
                    ? "no: this is the second look in a row that the app hasn't answered, so it has frozen. Don't look again. Tell the user now that it froze, and what you had done by then"
                    : "no: the app isn't answering. Look once more"
                : "no: the window's control list was cut short; use the screenshot")
        }
        if view.windowChanged { summary["windowChanged"] = .bool(true) }
        let notes = view.notes.filter { !$0.hasPrefix("Windows: ") }
        if !notes.isEmpty { summary["notes"] = .array(notes.map { .string($0) }) }
        return [.text(render(.object(summary))), picture(view.image, mimeType: view.imageMIMEType)]
    }

    static func perform(
        callID: String,
        name: String,
        message: String,
        actions: [ScreenLiveAction],
        finish: FinishClaim? = nil,
        settle: ScreenLiveSettle?,
        token: ScreenLiveViewToken,
        handle: ScreenWorkerHandle,
        observations: AgentObservationStore,
        runID: UUID
    ) async throws -> ToolResult {
        let seen = observations.snapshot(runID: runID), before = seen?.liveRows
        observations.dropLiveView(runID: runID)
        var turn: ScreenLiveTurn, done = 0
        observations.acted(runID: runID)
        do {
            turn = try await handle.liveAct(actions, on: token, settle: settle)
            // A blinking cursor is enough for the driver to hold back. The model would only ask for the same thing again, so while
            // what it aimed at is still there, Perry does.
            for _ in 0..<5 {
                guard turn.outcome == .notSent, let next = turn.next, let seen, let again = Self.reaimed(actions, from: seen, to: next) else { break }
                PerfMark.write("live.resent", runID: runID)
                turn = try await handle.liveAct(again, on: next.token, settle: settle)
            }
            // The driver stops after filling a box so that the value can be checked. Perry checks it, and goes on.
            while turn.outcome == .stoppedBeforeNext, turn.completed > 0, let next = turn.next, let seen,
                  let rest = Self.afterFilling(actions, done: done + turn.completed, from: seen, to: next) {
                done += turn.completed
                PerfMark.write("live.went_on", runID: runID)
                turn = try await handle.liveAct(rest, on: next.token, settle: settle)
            }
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
        let result = report(turn, callID: callID, name: name, message: message, finish: finish, before: before, observations: observations, runID: runID)
        guard done > 0, turn.outcome != .completed else { return result }
        return ToolResult(callID: callID, content: [.text("The first \(done) \(done == 1 ? "step was" : "steps were") done. Then, for the rest:")] + result.content, isError: true)
    }

    /// The same actions in a newer view of the same window. Nil when something they aim at has gone, moved or changed, or a dialog came up.
    static func reaimed(_ actions: [ScreenLiveAction], from seen: AgentObservationStore.Snapshot, to next: ScreenLiveObservation) -> [ScreenLiveAction]? {
        guard !next.windowChanged, next.target.windowID == seen.window?.windowID, next.imageSize == seen.imageSize, let before = seen.liveRows,
              !LiveRows(next).hasNewDialog(since: before) else { return nil }
        if !next.partial, LiveRows(next) == before { return actions }
        var changes: [CGPoint]?
        func isStill(_ x: Int, _ y: Int) -> Bool {
            if changes == nil { changes = Self.changes(from: seen.screenshotData, to: next.image, size: next.imageSize) }
            return changes?.contains { abs($0.x - CGFloat(x)) <= aimMargin && abs($0.y - CGFloat(y)) <= aimMargin } == false
        }
        func again(_ control: ScreenLiveControl) -> ScreenLiveControl? {
            switch control {
            case .name: control
            case .point(let x, let y): isStill(x, y) ? control : nil
            case .row(let row): LiveRows.row(row, of: seen.liveOutline ?? "", in: slim(next.outline)).map { .row($0) }
            }
        }
        var result: [ScreenLiveAction] = []
        for action in actions {
            let moved: ScreenLiveAction? = switch action {
            case .click(let control): again(control).map { .click($0) }
            case .doubleClick(let control): again(control).map { .doubleClick($0) }
            case .rightClick(let control): again(control).map { .rightClick($0) }
            case .set(let control, let value): again(control).map { .set($0, value: value) }
            case .type(let control, let text): again(control).map { .type($0, text: text) }
            case .drag(let fromX, let fromY, let toX, let toY): isStill(fromX, fromY) && isStill(toX, toY) ? action : nil
            case .key, .shortcut, .insert, .scroll, .expect: action
            }
            guard let moved else { return nil }
            result.append(moved)
        }
        return result
    }

    /// What is left once a box holds what was put in it. Nil when it doesn't, or when a key comes next, since a key goes wherever the cursor is.
    static func afterFilling(_ actions: [ScreenLiveAction], done: Int, from seen: AgentObservationStore.Snapshot, to next: ScreenLiveObservation) -> [ScreenLiveAction]? {
        guard done > 0, done < actions.count, case .set(_, let value) = actions[done - 1], !value.isEmpty, next.outline.contains("= \"\(value)\"") else { return nil }
        let rest = Array(actions[done...])
        switch rest[0] {
        case .key, .shortcut, .insert: return nil
        default: return reaimed(rest, from: seen, to: next)
        }
    }

    private static let aimMargin: CGFloat = 24

    /// Where two pictures of a window differ. Nil when they can't be compared.
    private static func changes(from old: Data?, to new: Data, size: CGSize?) -> [CGPoint]? {
        func pixels(_ data: Data) -> WindowEyes.Pixels? {
            CGImageSourceCreateWithData(data as CFData, nil).flatMap { CGImageSourceCreateImageAtIndex($0, 0, nil) }.flatMap(WindowEyes.Pixels.init)
        }
        guard let size, let old = old.flatMap(pixels), let new = pixels(new), old.rows == new.rows else { return nil }
        let columns = WindowEyes.Pixels.columns
        return new.changes(from: old).map { index in
            CGPoint(x: (Double(index % columns) + 0.5) / Double(columns) * size.width, y: (Double(index / columns) + 0.5) / Double(new.rows) * size.height)
        }
    }

    /// A click the driver can't confirm, in a window whose controls stayed the same.
    static let noChange = "no control changed"

    /// The driver hedges every receipt in several ways, and a model that is warned that often looks again instead of going on.
    static func plain(_ summary: String) -> String {
        summary.replacing(#/(?:\d+\/\d+ OK, \d+ unattempted\.|Check effects before retrying\.|(?:Sent = o|O)utcome unconfirmed\.|Check the attached view\.|Do not repeat one-time actions\.|Partial accessibility context\.|Use query to find omitted controls by text\.|Windows are still changing\.|Observe again before continuing\.) ?/#, with: "")
            .trimmingCharacters(in: .whitespaces)
    }

    private static let noViewHint = "\nNo fresh view came back. Run screen.observe before the next step."

    /// A click that opens another window leaves the driver with nothing to show, and one that fails says only why. Either way the
    /// model would spend its next turn asking for the view.
    static func addingView(to result: ToolResult, _ observe: () async throws -> [ModelContentPart]) async -> ToolResult {
        guard case .text(let told)? = result.content.first, result.content.count == 1, result.isError || told.contains(noViewHint), let seen = try? await observe() else { return result }
        PerfMark.mark("live.followed")
        return ToolResult(callID: result.callID, content: [.text(told.replacing(noViewHint, with: "").replacing(" Run screen.observe again.", with: "") + "\nThe window in front now is below; it is the current view, so act on it directly.")] + seen, isError: result.isError)
    }

    /// The driver shows an open menu as a window of its own that has no controls and takes no keys. Its choices can be read and pressed by name.
    static func addingMenu(to result: ToolResult, _ look: () async -> String) async -> ToolResult {
        guard result.content.contains(where: { if case .text(let text) = $0 { text.contains(" elements=0 ") } else { false } }),
              let choices = await look().split(separator: "\n").first(where: { $0.hasPrefix("menu choice: ") }) else { return result }
        PerfMark.mark("live.menu_named")
        return ToolResult(callID: result.callID, content: result.content + [.text("A menu is open. Pick from it with ui.do, such as press <name>. \(choices)")], isError: result.isError)
    }

    /// `before` is the control list the action started from.
    static func report(
        _ turn: ScreenLiveTurn, callID: String, name: String, message: String, finish: FinishClaim?, before: LiveRows?,
        observations: AgentObservationStore, runID: UUID
    ) -> ToolResult {
        let next = turn.next.flatMap { present($0, observations: observations, runID: runID) }
        // The driver's reason for refusing a step is the one thing that says what to do differently.
        let refusal = turn.receipts.first { $0.status == .refused || $0.status == .failed }.map { "Step \($0.index) (\($0.action)): \($0.detail)" }
        let told = plain(turn.summary)
        let summary = [told.isEmpty ? nil : told, refusal.flatMap { turn.summary.contains($0) ? nil : $0 }].compactMap(\.self).joined(separator: " ")
        let after = next == nil ? nil : turn.next.map(LiveRows.init)
        let changed = before.map { before in after.map { $0 != before } ?? false } ?? false
        let outcome = "\noutcome: " + render(outcomeSummary(turn, next: turn.next, presented: next != nil, changed: changed))
        switch turn.outcome {
        case .completed:
            var text: String
            if turn.sentUnconfirmed, changed {
                text = "\(name): done, and the window changed. Go on if this is what you wanted."
            } else if turn.sentUnconfirmed {
                text = "\(name): sent, but \(noChange), as when a click misses or only changes a drawing. The picture shows which."
            } else {
                text = message
            }
            if !summary.isEmpty { text += "\n\(summary)" }
            if next == nil {
                text += noViewHint
            } else {
                text += "\nThis is the window now, so there is no need to observe."
            }
            if let finish, let before, let after {
                if after.proves(finish.expect, since: before) {
                    if let objection = observations.markFinished(callID: callID, text: finish.say, runID: runID) { text += "\n" + objection }
                } else {
                    text += "\ndoneWhen was not seen, so the task is still open."
                }
            }
            return ToolResult(callID: callID, content: [.text(text)] + (next ?? []), isError: turn.sentUnconfirmed && !changed)
        case .notSent:
            return ToolResult(callID: callID, content: [.text("\(name): I sent nothing. \(summary)\(next == nil ? noViewHint : "\nThe window now is below. Check it, then try again.")" + outcome)] + (next ?? []), isError: true)
        case .stoppedBeforeNext:
            let text = "\(name): stopped after \(turn.completed) of \(turn.requested) steps; the rest were not sent. \(summary)\(next == nil ? noViewHint : "")"
            return ToolResult(callID: callID, content: [.text(text + outcome)] + (next ?? []), isError: true)
        case .uncertain:
            let text = "\(name): the action may or may not have happened. Do not repeat it. Look at the window below, then decide. \(summary)\(next == nil ? noViewHint : "")"
            return ToolResult(callID: callID, content: [.text(text + outcome)] + (next ?? []), isError: true)
        }
    }

    /// The same facts as the sentence above in a form a model can key on: what happened, to which window, at which
    /// view, and what was left undone. `confirmed` is true only when every sent step was read back.
    static func outcomeSummary(_ turn: ScreenLiveTurn, next: ScreenLiveObservation?, presented: Bool, changed: Bool = false) -> JSONValue {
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
            "controlsDiffer": .bool(changed),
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

/// What the model says will be on screen once its action has done everything the user asked, and what to tell the user then.
struct FinishClaim: Equatable, Sendable {
    let expect: String
    let say: String

    init?(_ arguments: JSONValue) {
        guard let say = Self.sentence(arguments),
              let expect = arguments["doneWhen"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines),
              expect.count >= 2, expect.utf8.count <= 160, !expect.contains(where: \.isNewline) else { return nil }
        self.expect = expect
        self.say = say
    }

    static func sentence(_ arguments: JSONValue) -> String? {
        guard let say = arguments["say"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines),
              !say.isEmpty, say.utf8.count <= 240 else { return nil }
        return say
    }
}

/// The control list of one live view without row numbers and positions, which move when nothing else does.
struct LiveRows: Equatable, Sendable {
    let windowID: Int64
    let title: String
    let rows: Set<String>
    /// A cut list can bring old rows into view that look new, so only the title counts then.
    let isWhole: Bool

    init(_ view: ScreenLiveObservation) {
        self.init(windowID: view.target.windowID, title: view.target.title, outline: view.outline, partial: view.partial)
    }

    init(windowID: Int64, title: String, outline: String, partial: Bool = false) {
        self.windowID = windowID
        self.title = title
        rows = Set(outline.split(separator: "\n").map(Self.bare).filter { !$0.isEmpty })
        isWhole = !partial
    }

    /// A numbered control: 3:12 is row 12 of view 3. A bare 12 or [12] names no view.
    static func number(_ id: String) -> (view: Int64?, row: Int)? {
        guard let match = id.wholeMatch(of: #/(?:([0-9]{1,9}):)?\[?([0-9]{1,5})\]?/#), let row = Int(match.2) else { return nil }
        return (match.1.flatMap { Int64($0) }, row)
    }

    /// The one numbered control a name or identifier belongs to. Models copy `id=_NS:72` or the label as readily as the number.
    static func row(named wanted: String, in outline: String) -> Int? {
        let wanted = bare(wanted)
        let found = outline.split(separator: "\n").compactMap { line -> Int? in
            guard let row = line.firstMatch(of: #/^\s*- \[([0-9]{1,5})\] /#) else { return nil }
            return names(on: line[row.range.upperBound...]).contains { $0.caseInsensitiveCompare(wanted) == .orderedSame } ? Int(row.1) : nil
        }
        return found.count == 1 ? found[0] : nil
    }

    /// The exact name of the one control that is listed without a number.
    static func unnumbered(_ wanted: String, in outline: String) -> String? {
        let wanted = bare(wanted)
        let found = outline.split(separator: "\n").compactMap { line -> String? in
            guard let start = line.firstMatch(of: #/^\s*- (?=AX)/#), !line.contains("AXStaticText"), !line.contains("AXImage") else { return nil }
            return names(on: line[start.range.upperBound...]).first { $0.caseInsensitiveCompare(wanted) == .orderedSame }
        }
        return found.count == 1 ? found[0] : nil
    }

    /// Models put the number of the view before a name as they do before a control's number.
    private static func bare(_ id: String) -> String { id.replacing(#/^[0-9]{1,9}:/#, with: "") }

    private static func names(on line: Substring) -> [String] {
        [line.firstMatch(of: #/"([^"]*)"/#)?.1, line.firstMatch(of: #/ \(([^)]*)\)/#)?.1, line.firstMatch(of: #/[\[ ]id=(.+?)(?= [a-z_]+=|\])/#)?.1].compactMap { $0.map(String.init) }
    }

    /// What a text area holds. Nil for any other control.
    static func document(_ row: Int, in outline: String) -> String? {
        guard let line = outline.split(separator: "\n").first(where: { $0.contains("- [\(row)] AXTextArea") }) else { return nil }
        return line.firstMatch(of: #/ = "(.*?)"(?: \[|$)/#).map { String($0.1) }
    }

    static func names(in outline: String) -> [Int: String] {
        var names: [Int: String] = [:]
        for line in outline.split(separator: "\n") {
            guard let row = line.firstMatch(of: #/^\s*- \[([0-9]{1,5})\] [^"]*(?:"([^"]*)")?/#), let number = Int(row.1) else { continue }
            names[number] = row.2.map(String.init) ?? ""
        }
        return names
    }

    /// True when `text` is on screen now, in a row or title that was not there before, and nothing else took over the window.
    func proves(_ text: String, since before: LiveRows) -> Bool {
        guard windowID == before.windowID else { return false }
        let added = rows.subtracting(before.rows)
        guard !hasNewDialog(since: before) else { return false }
        if title != before.title, Self.has(text, in: title) { return true }
        return isWhole && before.isWhole && added.contains { Self.has(text, in: $0) }
    }

    func hasNewDialog(since before: LiveRows) -> Bool {
        rows.subtracting(before.rows).contains { $0.firstMatch(of: #/^- (?:AX)?(?:Sheet|Dialog|Alert)\b/#.ignoresCase()) != nil }
    }

    private static func bare(_ line: Substring) -> String {
        line.replacing(#/ ?\[\d+\]/#, with: "").replacing(#/ @\(-?\d+, ?-?\d+\)(?: \d+x\d+)?/#, with: "").trimmingCharacters(in: .whitespaces)
    }

    /// The number a control has in a newer list, when exactly one there reads the same.
    static func row(_ row: Int, of old: String, in new: String) -> Int? {
        guard let line = old.split(separator: "\n").first(where: { $0.trimmingPrefix(#/\s*/#).hasPrefix("- [\(row)] ") }) else { return nil }
        let wanted = bare(line)
        guard old.split(separator: "\n").count(where: { bare($0) == wanted }) == 1 else { return nil }
        let found = new.split(separator: "\n").filter { bare($0) == wanted }
        return found.count == 1 ? found[0].firstMatch(of: #/^\s*- \[(\d+)\] /#).flatMap { Int($0.1) } : nil
    }

    /// A box or document, where a click only places the cursor.
    static func takesText(_ row: Int, in outline: String) -> Bool {
        outline.split(separator: "\n").first { $0.trimmingPrefix(#/\s*/#).hasPrefix("- [\(row)] ") }?.contains(#/\] (?:AXText(?:Field|Area)|AXSearchField|AXComboBox|text (?:field|area))\b/#) == true
    }

    private static func has(_ text: String, in row: String) -> Bool {
        var from = row.startIndex
        while let found = row.range(of: text, options: [.caseInsensitive, .widthInsensitive], range: from..<row.endIndex) {
            let before = found.lowerBound == row.startIndex ? nil : row[row.index(before: found.lowerBound)]
            let after = found.upperBound == row.endIndex ? nil : row[found.upperBound]
            if ![before, after].contains(where: { $0.map { $0.isLetter || $0.isNumber } == true }) { return true }
            from = row.index(after: found.lowerBound)
        }
        return false
    }
}
