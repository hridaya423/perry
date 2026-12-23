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
        var driverScale = 1.0
        /// The picture itself, small and grey, for telling whether the window still looks like it.
        var pixels: WindowEyes.Pixels?
        var live: ScreenLiveViewToken?
        var liveDropped = false
        var treeComplete = true
        /// The capture the model's fitted image came from, kept only when fitting shrank it. Zoom crops it so a
        /// small region keeps the detail the fitted image lost. `imageSize` is the pixel space crops are asked in.
        var sourceScreenshotData: Data?
        /// The control list the model last saw for this live view, so the next view can send only what changed.
        var liveOutline: String?
        var liveRows: LiveRows?
        /// Names of the numbered controls in this live view. The numbers mean nothing in any other view.
        var liveNames: [Int: String] = [:]
        /// The model has seen no earlier live view, so a number without a view can only mean this one.
        var isFirstLive = false
        var localPlan: VerifiedAXSession.LocalPreparation?

        /// The control an id like 3:12 names, only if this is still the view the model read it from. A bare 12 names
        /// no view, so it counts only when the model can have read it nowhere else.
        func liveControl(_ id: String, sawLatest: Bool) -> (row: Int, name: String)? {
            guard let live, let number = LiveRows.number(id),
                  number.view.map({ $0 == Int64(live.id) }) ?? (sawLatest || isFirstLive) else { return nil }
            return liveNames[number.row].map { (number.row, $0) }
        }

        func liveControl(named name: String) -> (row: Int, name: String)? {
            guard live != nil, LiveRows.number(name) == nil, let row = liveOutline.flatMap({ LiveRows.row(named: name, in: $0) }) else { return nil }
            return (row, liveNames[row] ?? name)
        }

        private static let modalRoles: Set<String> = ["AXSheet", "AXDialog", "AXSystemDialog", "AXAlert", "AXPopover", "AXDrawer"]

        func clickCandidates(bundleID: String?) -> [ClickGrounder.Candidate] {
            guard treeComplete, !liveDropped, live == nil, let window, window.isOnScreen, window.isOnCurrentSpace,
                  bundleID == nil || bundleID == window.bundleID, let bounds = windowBoundsAX,
                  !index.entries.contains(where: { Self.modalRoles.contains($0.element.role) }) else { return [] }
            return index.entries.compactMap { entry in
                let element = entry.element
                guard element.windowID == window.windowID, !element.id.isEmpty, !element.frame.isEmpty,
                      bounds.contains(element.frame), !element.label.isEmpty,
                      !PreparedText.isSensitive(element.label) else { return nil }
                return .init(id: entry.compactID, role: element.role, label: element.label,
                             frame: element.frame.offsetBy(dx: -bounds.minX, dy: -bounds.minY))
            }
        }

        /// Only the picture, once what it shows may have changed.
        func withoutControls() -> Snapshot {
            var snapshot = self
            snapshot.live = nil
            snapshot.liveDropped = true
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
    private var liveFailures: [UUID: Int] = [:]
    /// What the numbers in earlier live views stood for.
    private var pastNames: [UUID: [Int64: (window: Int64, names: [Int: String])]] = [:]
    private let lock = NSLock()

    func setTarget(_ target: ScreenTargetHint, runID: UUID) {
        lock.lock()
        defer { lock.unlock() }
        // The last picture of this window still says where things are, though what it shows may have changed.
        if let context = contexts[runID], let snapshot = context.snapshot, snapshot.live != nil || snapshot.liveDropped || snapshot.screenshotData != nil,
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

    func menuOpened(at place: CGPoint, runID: UUID) { lock.withLock { errands[runID]?.menuAt = place } }

    func progress(_ told: String, isError: Bool, isUnchanged: Bool, runID: UUID) -> Errand.Progress {
        lock.withLock { errands[runID]?.progress(told, isError: isError, isUnchanged: isUnchanged) ?? .fine }
    }

    /// Ends the task however much of it is left.
    func giveUp(callID: String, text: String, runID: UUID) { lock.withLock { contexts[runID]?.finished = (callID, text) } }

    func isGoingRound(_ look: String, runID: UUID) -> Bool { lock.withLock { errands[runID]?.isGoingRound(look) ?? false } }

    func isGoingRound(_ pixels: WindowEyes.Pixels, in window: ScreenWindowTarget, runID: UUID) -> Bool {
        lock.withLock { errands[runID]?.isGoingRound(pixels, width: window.width, height: window.height) ?? false }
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
        contexts[runID] = Context(target: hint)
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
        if let live = snapshot.live, let window = snapshot.window { pastNames[runID, default: [:]][Int64(live.id)] = (window.windowID, snapshot.liveNames) }
        lock.unlock()
    }

    /// Pressing by name needs no picture, and the model may still go on from the last one it was given.
    func prepare(_ plan: VerifiedAXSession.LocalPreparation, runID: UUID) {
        lock.withLock {
            let window = plan.window, context = contexts[runID]
            var snapshot = Snapshot(index: ElementIndex(elements: []), window: window)
            if let last = context?.snapshot, last.screenshotData != nil, (last.window?.windowID ?? context?.target?.windowID) == window.windowID,
               let bounds = last.windowBoundsAX, abs(bounds.width - window.width) <= WindowCamera.sizeTolerance, abs(bounds.height - window.height) <= WindowCamera.sizeTolerance {
                snapshot = last.withoutControls()
                snapshot.liveDropped = false
                snapshot.window = window
            }
            snapshot.localPlan = plan
            contexts[runID] = Context(target: window.hint, snapshot: snapshot)
        }
    }

    /// A number from an earlier view of the same window still means the control it named then, if exactly one is called that now.
    func renumbered(_ id: String, runID: UUID) -> (row: Int, name: String)? {
        lock.withLock {
            guard let number = LiveRows.number(id), let view = number.view, let now = contexts[runID]?.snapshot, now.live != nil,
                  let past = pastNames[runID]?[view], past.window == now.window?.windowID, let name = past.names[number.row], !name.isEmpty else { return nil }
            let rows = now.liveNames.filter { $0.value == name }
            return rows.count == 1 ? rows.first.map { ($0.key, $0.value) } : nil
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
        guard let snapshot = contexts[runID]?.snapshot, !snapshot.liveDropped, snapshot.window == window else { return false }
        contexts[runID] = Context(target: window.hint, snapshot: snapshot.screenshotData == nil ? nil : snapshot.withoutControls())
        return true
    }

    /// Records that an action did everything the user asked, proven by the window itself. The next observation clears it.
    /// When part of the request is still open it records nothing, and returns what to tell the model.
    @discardableResult
    func markFinished(callID: String, text: String, afterActing: Bool = false, runID: UUID) -> String? {
        lock.lock()
        defer { lock.unlock() }
        if let objection = errands[runID]?.objection(to: text, afterActing: afterActing) {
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
        liveFailures[runID] = nil
        pastNames[runID] = nil
        lock.unlock()
    }

    func isLiveOff(runID: UUID) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        return liveFailures[runID, default: 0] >= Self.maxLiveFailures
    }

    private static let maxLiveFailures = 3

    /// The other way to act is slower and misses more, so an app that was only busy gets another chance.
    func disableLive(runID: UUID, forGood: Bool = false) {
        lock.lock()
        defer { lock.unlock() }
        liveFailures[runID, default: 0] += forGood ? Self.maxLiveFailures : 1
        dropLocked(runID)
    }

    func liveView(runID: UUID) -> ScreenLiveViewToken? {
        snapshot(runID: runID)?.live
    }

    func dropLiveView(runID: UUID) {
        lock.lock()
        defer { lock.unlock() }
        dropLocked(runID)
    }

    private func dropLocked(_ runID: UUID) {
        guard var snapshot = contexts[runID]?.snapshot, snapshot.live != nil else { return }
        snapshot.live = nil
        snapshot.liveDropped = true
        contexts[runID]?.snapshot = snapshot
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
    init(_ element: AXElement, windowID: Int, detail: ScreenElementDetail? = nil) {
        self.init(
            id: element.stableID,
            role: element.rawRole ?? "AX\(element.role.rawValue)",
            label: element.label ?? "",
            frame: CGRect(x: element.frame.x, y: element.frame.y, width: element.frame.width, height: element.frame.height),
            windowID: windowID,
            value: detail?.value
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
