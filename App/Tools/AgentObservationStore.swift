import ApplicationServices
import Foundation
import PerryCore
import PerryBrain
import PerryGuide

/// The numbers a model gives places in a picture in.
enum Places: Sendable {
    case pixels, thousandths
    /// In thousandths as well, but the model is better at saying what it means.
    case words

    init(_ model: ModelCapabilities) { self = model.contains(.losesAimWithTools) ? .words : model.contains(.pointsInThousandths) ? .thousandths : .pixels }

    func size(of picture: CGSize) -> CGSize { self == .pixels ? picture : CGSize(width: 1000, height: 1000) }

    /// Goes on from "click takes".
    var told: String {
        switch self {
        case .pixels: "pixels from it"
        case .thousandths: "x,y from it, each from 0 to 1000 across and down the picture"
        case .words: "what you see in it, as in click the red square at the bottom left"
        }
    }
}

extension CGPoint {
    func moved(from old: CGRect, to new: CGRect) -> CGPoint {
        guard old.width > 0, old.height > 0 else { return self }
        return CGPoint(x: new.minX + (x - old.minX) / old.width * new.width, y: new.minY + (y - old.minY) / old.height * new.height)
    }
}

extension CGRect {
    func moved(from old: CGRect, to new: CGRect) -> CGRect {
        guard old.width > 0, old.height > 0 else { return self }
        return CGRect(origin: origin.moved(from: old, to: new), size: CGSize(width: width / old.width * new.width, height: height / old.height * new.height))
    }
}

final class AgentObservationStore: @unchecked Sendable {
    struct Snapshot: Sendable {
        var index: ElementIndex
        var window: ScreenWindowTarget?
        var screenshotData: Data?
        var windowBoundsAX: CGRect?
        /// The size of the picture in the numbers the model gives places in.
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
            guard let bounds = windowBoundsAX, let imageSize else { return point }
            return point.moved(from: CGRect(origin: .zero, size: imageSize), to: bounds)
        }

        func imageRect(fromScreen rect: CGRect) -> CGRect {
            guard let bounds = windowBoundsAX, let imageSize else { return rect }
            return rect.moved(from: bounds, to: CGRect(origin: .zero, size: imageSize))
        }
    }

    static let shared = AgentObservationStore()

    private struct Context {
        var target: ScreenTargetHint?
        var snapshot: Snapshot?
        var finished: (callID: String, text: String)?
    }

    private struct TypingTarget {
        let hint: ScreenTargetHint
        let field: AXUIElement?

        init(_ hint: ScreenTargetHint) {
            self.hint = hint
            guard let pid = hint.processID, let window = hint.windowID,
                  let focused = CursorText.field(pid), AXQuery.windowID(focused) == window,
                  [kAXTextAreaRole, kAXTextFieldRole, kAXComboBoxRole].contains(AXQuery.string(focused, kAXRoleAttribute)) else {
                field = nil
                return
            }
            field = focused
        }
    }

    private var typingTargets: [UUID: TypingTarget] = [:]
    private var contexts: [UUID: Context] = [:]
    private var generations: [UUID: Int] = [:]
    private var errands: [UUID: Errand] = [:]
    private let lock = NSLock()
    /// Nil while the user doesn't want anything remembered.
    private var memory: PlanMemory?

    var sites: [String] { lock.withLock { memory }?.sites ?? [] }

    func remember(in memory: PlanMemory?) { lock.withLock { self.memory = memory } }

    /// The site Perry has just worked in.
    func noteSite() {
        let front = EnvironmentProbe.frontmostTarget()
        guard let memory = lock.withLock({ memory }), let bundleID = front.bundleID, let pid = front.processID, AppTools.isBrowser(bundleID), !TrustGuard().isPrivate(front.windowTitle ?? ""),
              let window = AXQuery.frontWindow(AXUIElementCreateApplication(pid)), let address = AXQuery.string(window, kAXDocumentAttribute).flatMap(URL.init(string:)),
              let host = AppTools.site(of: address), !AppTools.isSearch(address) else { return }
        memory.used(site: host)
    }

    func typingTarget(runID: UUID) -> ScreenTargetHint? {
        lock.withLock { typingTargets[runID]?.hint }
    }

    func recordNavigation(runID: UUID, withinWindow: Bool) {
        let front = EnvironmentProbe.frontmostTarget()
        guard let bundle = front.bundleID, front.windowID != nil,
              !TrustGuard.systemPromptBundleIDs.contains(bundle.lowercased()) else { return }
        let next = TypingTarget(front)
        lock.withLock {
            if let previous = typingTargets[runID] {
                guard previous.hint.processID == front.processID, previous.hint.bundleID == bundle else { return }
                if previous.hint.windowID != front.windowID {
                    guard !withinWindow else { return }
                } else if previous.field != nil, next.field == nil { return }
            }
            typingTargets[runID] = next
        }
    }

    func checkTypingTarget(_ front: ScreenTargetHint, runID: UUID) throws {
        guard let captured = lock.withLock({ typingTargets[runID] }) else { return }
        let target = captured.hint
        guard target.bundleID == front.bundleID, target.processID == front.processID,
              target.windowID == front.windowID else { throw ScreenError.targetMismatch }
        if let field = captured.field {
            guard let pid = front.processID, let now = CursorText.field(pid), CFEqual(field, now) else {
                throw ScreenError.targetMismatch
            }
        }
    }

    /// Passive reads can follow focus without authorizing a write in the newly observed field.
    func setTarget(_ target: ScreenTargetHint, runID: UUID, selecting: Bool = false) {
        let capture = target.windowID != nil && (selecting || typingTarget(runID: runID) == nil) ? TypingTarget(target) : nil
        lock.lock()
        defer { lock.unlock() }
        if let capture, selecting || typingTargets[runID] == nil { typingTargets[runID] = capture }
        // The last picture of this window still says where things are, though what it shows may have changed.
        if let context = contexts[runID], let snapshot = context.snapshot, snapshot.isStale || snapshot.screenshotData != nil,
           let window = snapshot.window?.windowID ?? context.target?.windowID, window == target.windowID {
            contexts[runID] = Context(target: target, snapshot: snapshot.withoutControls())
        } else {
            contexts[runID] = Context(target: target)
        }
    }

    func begin(_ request: String, for model: ModelCapabilities, aim: Aim? = nil, runID: UUID) {
        lock.withLock { errands[runID] = Errand(request: request, seesPictures: model.contains(.vision), places: .init(model), aim: aim) }
    }

    /// Another model goes on with the task, from the next picture on in its own numbers.
    func handOver(to provider: any ModelProvider, runID: UUID) {
        lock.withLock {
            errands[runID]?.places = .init(provider.capabilities)
            errands[runID]?.aim = Aim(provider)
        }
    }

    func errand(runID: UUID) -> Errand { lock.withLock { errands[runID] ?? Errand() } }

    func keep(own window: Int64, runID: UUID) { lock.withLock { errands[runID]?.keep(own: window) } }

    func did(_ receipt: String, runID: UUID) {
        lock.withLock { errands[runID]?.did(receipt) }
    }

    /// What the user added while the task was running.
    func alsoAsked(_ text: String, runID: UUID) { lock.withLock { errands[runID]?.request += ". " + text } }

    func forgetScreen(runID: UUID) { lock.withLock { errands[runID]?.wholeScreen = nil } }

    func saw(_ screen: WholeScreen, runID: UUID) { lock.withLock { errands[runID]?.wholeScreen = screen } }

    func menuOpened(at place: CGPoint, runID: UUID) { lock.withLock { errands[runID]?.menuAt = place } }

    /// `isStuck` once the model has gone on as before after a warning.
    func progress(_ told: String, isError: Bool, isUnchanged: Bool, runID: UUID) -> (Errand.Progress, isStuck: Bool) {
        lock.withLock {
            guard let progress = errands[runID]?.progress(told, isError: isError, isUnchanged: isUnchanged) else { return (.fine, false) }
            return (progress, (isUnchanged || progress != .fine) && errands[runID]?.warned() == true)
        }
    }

    func vainSearches(runID: UUID) -> (words: [String], areEnough: Bool) { lock.withLock { (errands[runID]?.vainNow ?? [], errands[runID]?.hasSearchedEnough == true) } }

    func isNewQuestion(_ question: String, runID: UUID) -> Bool { lock.withLock { errands[runID]?.isNewQuestion(question) ?? true } }

    func isGoingRound(_ look: String, runID: UUID) -> Bool { lock.withLock { errands[runID]?.isGoingRound(look) ?? false } }

    func isGoingRound(_ pixels: WindowEyes.Pixels, in window: ScreenWindowTarget, runID: UUID) -> Bool {
        lock.withLock { errands[runID]?.isGoingRound(pixels, width: window.width, height: window.height) ?? false }
    }

    func isNewPicture(_ pixels: WindowEyes.Pixels, in window: ScreenWindowTarget, runID: UUID) -> Bool {
        lock.withLock { errands[runID]?.isNewPicture(pixels, width: window.width, height: window.height) ?? false }
    }

    func began(with newestWindow: () -> Int64?, runID: UUID) {
        guard let errand = lock.withLock({ errands[runID] }), !errand.hasMadeDocument, let newest = newestWindow() else { return }
        lock.withLock { errands[runID]?.newestWindow = newest }
    }

    func overlong(runID: UUID) -> Int? { lock.withLock { errands[runID]?.overlong() } }

    func lookedClosely(at rect: CGRect, runID: UUID) -> Int { lock.withLock { errands[runID]?.lookedClosely(at: rect) ?? 1 } }

    func pasted(rows: Int?, runID: UUID) { lock.withLock { errands[runID]?.pastedRows = rows } }

    func acted(runID: UUID) { lock.withLock { errands[runID]?.acted() } }

    func missed(_ spot: CGPoint, clicks: Int, runID: UUID) { lock.withLock { errands[runID]?.missed(spot, clicks: clicks) } }

    /// Without it a model takes a picture that caught the app halfway for proof that nothing happened, and does the step again.
    func age(at taken: ContinuousClock.Instant = .now, runID: UUID) -> String? {
        guard let actedAt = errand(runID: runID).actedAt else { return nil }
        let passed = actedAt.duration(to: taken) / .seconds(1)
        return "\(max(passed, 0).formatted(.number.precision(.fractionLength(1)).locale(Locale(identifier: "en_US_POSIX")).grouping(.never))) s after your last step"
    }

    func landsAgain(at place: CGPoint, runID: UUID) -> Bool { lock.withLock { errands[runID]?.landsAgain(at: place) ?? false } }

    func filled(_ text: String, runID: UUID) { lock.withLock { errands[runID]?.filled(text) } }

    func wrote(_ text: String, onCanvas window: Int64? = nil, runID: UUID) {
        lock.withLock { errands[runID]?.wrote(text, onCanvas: window) }
    }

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

    /// Why this answer can't end the task yet. An empty one only asks whether something could be left, and changes nothing.
    func doubt(_ answer: String, runID: UUID) -> String? {
        lock.withLock {
            guard var errand = errands[runID], !errand.done.isEmpty else { return nil }
            let doubt = errand.objection(to: answer, afterActing: false)
            if !answer.isEmpty { errands[runID] = errand }
            return doubt
        }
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
        typingTargets[runID] = nil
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
