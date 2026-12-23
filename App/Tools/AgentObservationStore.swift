import Foundation
import PerryBrain
import PerryGuide

final class AgentObservationStore: @unchecked Sendable {
    struct Snapshot: Sendable {
        var index: ElementIndex
        var window: ScreenWindowTarget?
        var screenshotData: Data?
        var windowBoundsAX: CGRect?
        var imageSize: CGSize?
        /// The picture itself, small and grey, for telling whether the window still looks like it.
        var pixels: WindowEyes.Pixels?
        /// Something was done since the controls were listed, so the list may no longer hold.
        var isStale = false
        var treeComplete = true
        /// The capture the model's fitted image came from, kept only when fitting shrank it. Zoom crops it so a
        /// small region keeps the detail the fitted image lost. `imageSize` is the pixel space crops are asked in.
        var sourceScreenshotData: Data?
        var localPlan: VerifiedAXSession.LocalPreparation?

        /// The picture shows more than the window: what sticks out past its edges too.
        var isWide: Bool {
            guard let window, let bounds = windowBoundsAX else { return false }
            return abs(bounds.width - window.width) > WindowCamera.sizeTolerance || abs(bounds.height - window.height) > WindowCamera.sizeTolerance
        }

        /// Only the picture, once what it shows may have changed.
        func withoutControls() -> Snapshot {
            var snapshot = self
            snapshot.isStale = true
            snapshot.index = ElementIndex(elements: [])
            snapshot.localPlan = nil
            return snapshot
        }

        func screenPoint(fromImage point: CGPoint) -> CGPoint {
            guard let bounds = windowBoundsAX, let imageSize, imageSize.width > 0 else { return point }
            let scale = imageSize.width / bounds.width
            return CGPoint(x: bounds.minX + point.x / scale, y: bounds.minY + point.y / scale)
        }

        func imageRect(fromScreen rect: CGRect) -> CGRect {
            guard let bounds = windowBoundsAX, let imageSize, imageSize.width > 0, bounds.width > 0 else { return rect }
            let scale = imageSize.width / bounds.width
            return CGRect(x: (rect.minX - bounds.minX) * scale, y: (rect.minY - bounds.minY) * scale, width: rect.width * scale, height: rect.height * scale)
        }
    }

    static let shared = AgentObservationStore()

    private struct Context {
        var target: ScreenTargetHint?
        var snapshot: Snapshot?
        var finished: (callID: String, text: String)?
    }

    private var contexts: [UUID: Context] = [:]
    private var generations: [UUID: Int] = [:]
    private var errands: [UUID: Errand] = [:]
    private let lock = NSLock()

    func setTarget(_ target: ScreenTargetHint, runID: UUID) {
        lock.lock()
        defer { lock.unlock() }
        // The last picture of this window still says where things are, though what it shows may have changed.
        if let context = contexts[runID], let snapshot = context.snapshot, snapshot.isStale || snapshot.screenshotData != nil,
           let window = snapshot.window?.windowID ?? context.target?.windowID, window == target.windowID {
            contexts[runID] = Context(target: target, snapshot: snapshot.withoutControls())
        } else {
            contexts[runID] = Context(target: target)
        }
    }

    func begin(_ request: String, seesPictures: Bool, runID: UUID) {
        lock.withLock { errands[runID] = Errand(request: request, seesPictures: seesPictures) }
    }

    func errand(runID: UUID) -> Errand { lock.withLock { errands[runID] ?? Errand() } }

    func did(_ receipt: String, runID: UUID) {
        lock.withLock { errands[runID]?.did(receipt) }
    }

    /// What the user added while the task was running.
    func alsoAsked(_ text: String, runID: UUID) { lock.withLock { errands[runID]?.request += ". " + text } }

    func saw(_ screen: WholeScreen, runID: UUID) { lock.withLock { errands[runID]?.wholeScreen = screen } }

    func menuOpened(at place: CGPoint, runID: UUID) { lock.withLock { errands[runID]?.menuAt = place } }

    func progress(_ told: String, isError: Bool, isUnchanged: Bool, runID: UUID) -> Errand.Progress {
        lock.withLock { errands[runID]?.progress(told, isError: isError, isUnchanged: isUnchanged) ?? .fine }
    }

    func isGoingRound(_ look: String, runID: UUID) -> Bool { lock.withLock { errands[runID]?.isGoingRound(look) ?? false } }

    func isGoingRound(_ pixels: WindowEyes.Pixels, in window: ScreenWindowTarget, runID: UUID) -> Bool {
        lock.withLock { errands[runID]?.isGoingRound(pixels, width: window.width, height: window.height) ?? false }
    }

    func isNewPicture(_ pixels: WindowEyes.Pixels, in window: ScreenWindowTarget, runID: UUID) -> Bool {
        lock.withLock { errands[runID]?.isNewPicture(pixels, width: window.width, height: window.height) ?? false }
    }

    func acted(runID: UUID) { lock.withLock { errands[runID]?.acted() } }

    func missed(_ spot: CGPoint, clicks: Int, runID: UUID) { lock.withLock { errands[runID]?.missed(spot, clicks: clicks) } }

    /// Without it a model takes a picture that caught the app halfway for proof that nothing happened, and does the step again.
    func age(at taken: ContinuousClock.Instant = .now, runID: UUID) -> String? {
        guard let actedAt = errand(runID: runID).actedAt else { return nil }
        let passed = actedAt.duration(to: taken) / .seconds(1)
        return "\(max(passed, 0).formatted(.number.precision(.fractionLength(1)).locale(Locale(identifier: "en_US_POSIX")).grouping(.never))) s after your last step"
    }

    func wrote(_ text: String, runID: UUID) { lock.withLock { _ = errands[runID]?.typed.append(text) } }

    func prepareCapture(runID: UUID, bundleID: String? = nil, windowTitle: String? = nil) throws -> ScreenTargetHint {
        lock.lock()
        defer { lock.unlock() }
        let bundleID = bundleID.flatMap { value -> String? in
            let trimmed = value.trimmingCharacters(in: .whitespacesAndNewlines)
            return trimmed.isEmpty ? nil : trimmed
        }
        let windowTitle = windowTitle.flatMap { value -> String? in
            let trimmed = value.trimmingCharacters(in: .whitespacesAndNewlines)
            return trimmed.isEmpty ? nil : trimmed
        }
        let previous = contexts[runID]?.target
        let sameApp = bundleID.map { previous?.bundleID?.caseInsensitiveCompare($0) == .orderedSame } ?? true
        let sameWindow = windowTitle.map { previous?.windowTitle?.caseInsensitiveCompare($0) == .orderedSame } ?? true
        let hint = ScreenTargetHint(
            bundleID: bundleID ?? previous?.bundleID,
            processID: sameApp ? previous?.processID : nil,
            windowID: sameApp && sameWindow ? previous?.windowID : nil,
            windowTitle: windowTitle ?? (sameApp ? previous?.windowTitle : nil)
        )
        guard hint.bundleID != nil || hint.processID != nil || hint.windowID != nil else {
            throw TargetError.required
        }
        // A look that finds nothing, or only reads words, leaves the model with the picture it has.
        let last = contexts[runID]?.snapshot.flatMap { $0.screenshotData != nil && hint.windowID != nil && ($0.window?.windowID ?? previous?.windowID) == hint.windowID ? $0.withoutControls() : nil }
        contexts[runID] = Context(target: hint, snapshot: last)
        return hint
    }

    private enum TargetError: LocalizedError {
        case required

        var errorDescription: String? {
            "Choose a window or specify an application before asking Perry to inspect it."
        }
    }

    func store(_ snapshot: Snapshot, runID: UUID) {
        lock.lock()
        let target = snapshot.window?.hint ?? contexts[runID]?.target
        contexts[runID] = Context(target: target, snapshot: snapshot)
        if snapshot.screenshotData != nil { errands[runID]?.wholeScreen = nil }
        lock.unlock()
    }

    /// Pressing by name needs no picture, and the model may still go on from the last one it was given.
    func prepare(_ plan: VerifiedAXSession.LocalPreparation, runID: UUID) {
        lock.withLock {
            let window = plan.window, context = contexts[runID]
            var snapshot = Snapshot(index: ElementIndex(elements: []), window: window)
            if let last = context?.snapshot, last.screenshotData != nil, (last.window?.windowID ?? context?.target?.windowID) == window.windowID,
               let bounds = last.window?.frame ?? last.windowBoundsAX, abs(bounds.width - window.width) <= WindowCamera.sizeTolerance, abs(bounds.height - window.height) <= WindowCamera.sizeTolerance {
                snapshot = last.withoutControls()
                snapshot.isStale = false
                snapshot.window = window
            }
            snapshot.localPlan = plan
            contexts[runID] = Context(target: window.hint, snapshot: snapshot)
        }
    }

    func snapshot(runID: UUID) -> Snapshot? {
        lock.lock()
        defer { lock.unlock() }
        return contexts[runID]?.snapshot
    }

    func target(runID: UUID) -> ScreenTargetHint? {
        lock.lock()
        defer { lock.unlock() }
        return contexts[runID]?.target
    }

    func consumeWindow(_ window: ScreenWindowTarget, runID: UUID) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        guard let snapshot = contexts[runID]?.snapshot, !snapshot.isStale, snapshot.window == window else { return false }
        contexts[runID] = Context(target: window.hint, snapshot: snapshot.screenshotData == nil ? nil : snapshot.withoutControls())
        return true
    }

    /// Records that an action did everything the user asked, proven by the window itself. The next observation clears it.
    /// When part of the request is still open it records nothing, and returns what to tell the model.
    @discardableResult
    func markFinished(callID: String, text: String, afterActing: Bool = false, isUnsaved: Bool = false, runID: UUID) -> String? {
        lock.lock()
        defer { lock.unlock() }
        if let objection = errands[runID]?.objection(to: text, afterActing: afterActing, isUnsaved: isUnsaved) {
            PerfMark.write("agent.held_open", runID: runID)
            return objection
        }
        contexts[runID]?.finished = (callID, text)
        return nil
    }

    func finishedText(callID: String, runID: UUID) -> String? {
        lock.lock()
        defer { lock.unlock() }
        guard let finished = contexts[runID]?.finished, finished.callID == callID else { return nil }
        return finished.text
    }

    func remove(runID: UUID) {
        lock.lock()
        contexts[runID] = nil
        generations[runID] = nil
        errands[runID] = nil
        lock.unlock()
        Leave.forget(runID)
    }

    func restartIDs(runID: UUID) -> String {
        lock.lock()
        defer { lock.unlock() }
        generations[runID] = 1
        return "e"
    }

    func nextIDPrefix(runID: UUID) -> String {
        lock.lock()
        defer { lock.unlock() }
        let generation = (generations[runID] ?? 0) + 1
        generations[runID] = generation
        return generation == 1 ? "e" : "v\(generation)e"
    }

    func screenPoint(fromImage point: CGPoint, runID: UUID) -> CGPoint {
        snapshot(runID: runID)?.screenPoint(fromImage: point) ?? point
    }

    func resolveElement(_ elementID: String, runID: UUID) -> ObservedElement? {
        snapshot(runID: runID)?.index.element(for: elementID)
    }
}

extension ObservedElement {
    init(_ element: AXElement, windowID: Int, value: String? = nil) {
        self.init(
            id: element.stableID,
            role: element.rawRole ?? "AX\(element.role.rawValue)",
            label: element.label ?? "",
            frame: CGRect(x: element.frame.x, y: element.frame.y, width: element.frame.width, height: element.frame.height),
            windowID: windowID,
            value: value
        )
    }
}

extension GuideObservation {
    var observedElements: [ObservedElement] {
        let observedWindowID = Int(windowID ?? 0)
        return snapshot.elements
            .filter { $0.sensitivity != .secure }
            .map { ObservedElement($0, windowID: observedWindowID) }
    }
}
