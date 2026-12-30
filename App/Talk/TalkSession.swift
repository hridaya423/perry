import AppKit
import Combine
import OSLog
import PerryBrain
import PerryCore
import PerryGuide
import PerryOverlay

protocol VoiceConversationInput: AnyObject {
    func start() throws
    func finish()
    func cancel()
    var inputLatency: TimeInterval { get }
    func prepare()
}

extension VoiceConversationInput {
    var inputLatency: TimeInterval { 0.03 }
    func prepare() {}
}

enum TalkCaptureFreshness {
    static let maximumAge: TimeInterval = 20

    /// A capture made while the user spoke is reused only if it is of the target still pinned and is recent enough.
    static func isUsable(processID: Int32?, windowID: Int64?, hint: ScreenTargetHint, age: TimeInterval) -> Bool {
        if age > maximumAge { return false }
        if let expected = hint.processID, processID != expected { return false }
        if let expected = hint.windowID, windowID != expected { return false }
        return true
    }
}

extension DictationController: VoiceConversationInput {}

@MainActor
final class TalkSession: ObservableObject {
    enum Phase: Equatable {
        case idle
        case listening
        case thinking
        case speaking
    }

    enum ClickState: Equatable {
        case idle
        case requestingPermission
        case listening
        case thinking
        case speaking
        case failed
    }

    struct Services {
        var makeInput: () -> any TalkSpeechInput
        var output: any TalkSpeechOutput
        var capture: () async throws -> GuideObservation
        var picture: (@Sendable (GuideObservation) async -> GuideObservation)?
        var acceptInput: (String, UUID?, TalkContextKey?) -> HomeController.AcceptedInput
        var targetHint: () -> ScreenTargetHint = { ScreenTargetHint() }
        var circledArea: () -> CGRect? = { nil }
        var run: (HomeController.AcceptedInput, AgentCoordinator.SpatialContext?) -> (threadID: UUID, events: AsyncStream<AgentLoopEvent>, completion: Task<Void, Never>?)
        var waitForConversation: (UUID) async -> Void = { _ in }
        var guide: ((HomeController.AcceptedInput, AgentCoordinator.SpatialContext, Bool) -> Void)? = nil
        var warm: () async -> Void = {}
        var skill: (GuideObservation) -> String? = { _ in nil }
        var prepareInput: () -> Void = {}
        var preparePlan: ((VerifiedPlanCompiler.Compiled, AgentCoordinator.SpatialContext, UUID, UUID) async -> VerifiedAXSession.LocalPreparation?)?
        var rehearse: ((String, ScreenTargetHint) async -> Void)?
        var planBrowser: ((String, ScreenTargetHint) async -> Void)?
        /// False when the request needs the main brain.
        var planAhead: ((String, ScreenTargetHint, _ isFinal: Bool, _ mayHold: Bool) async -> Bool)?
        /// Asks the main brain for its first move, which waits until the user lets go.
        var askAhead: ((_ heard: String, _ done: [EarlySteps.Done], GuideObservation, _ firstPause: @escaping @MainActor () -> Bool) async -> Void)?
        var discardAhead: (() -> Void)?
        var lookFor: ((_ step: String, ScreenTargetHint) async -> VerifiedControl?)?
        var actEarly: ((_ step: String, _ screenIsChanging: Bool) async -> EarlySteps.Outcome)?
        var stopLookingEarly: (() -> Void)?
        /// Reads the window for the model while the request is still being saved.
        var readAhead: ((_ screenIsChanging: Bool) async -> WindowLook.View)?
        var repin: () -> Void = {}
        var requestPermission: () async -> Bool = { await DictationController.ensurePermission() }
        var makeClickInput: (
            _ onTranscript: @escaping (String) -> Void,
            _ onPartial: @escaping (String) -> Void,
            _ onLevel: @escaping (TimeInterval, Double) -> Void,
            _ onFailure: @escaping (Error) -> Void
        ) -> any VoiceConversationInput = { onTranscript, onPartial, onLevel, onFailure in
            let input = DictationController(onTranscript: onTranscript, onPartial: onPartial, onLevel: onLevel, onFailure: onFailure)
            input.configure(.default)
            return input
        }
        var stop: (UUID) -> Void = { _ in }
        var clickOutput: (any TalkSpeechOutput)?
        var hasSteerableTasks: () -> Bool = { false }
        var steer: (String, SteerPointer) -> Bool = { _, _ in false }
        var speechDrain: (() async -> Void)?
        var now: () -> TimeInterval = { ProcessInfo.processInfo.systemUptime }
        var silenceTimeout: TimeInterval = 20
        var finalTranscriptTimeout: TimeInterval = 2
    }

    let sessionController: SessionController
    let overlayState: PerryCursorState
    weak var output: (any GuideSessionOutput)?
    let services: Services
    private let tracer: PointerTraceRecorder

    private(set) var phase: Phase = .idle
    @Published private(set) var clickState = ClickState.idle
    @Published private(set) var transcript = ""
    @Published private(set) var answer = ""
    @Published private(set) var error: String?
    @Published private(set) var level = 0.0
    @Published private(set) var endProgress = 0.0
    private var clickGeneration = 0
    private var clickInput: (any VoiceConversationInput)?
    private var clickPermissionTask: Task<Void, Never>?
    private var clickFinalizeTask: Task<Void, Never>?
    private var clickSilenceTask: Task<Void, Never>?
    private var clickTurnTask: Task<Void, Never>?
    private var clickOpenedForReply = false
    private var clickThreadID: UUID?
    /// The last click-to-talk answer, when it should have been spoken and the sound was off.
    private(set) var unheardAnswer: (threadID: UUID, text: String)?
    private var clickSubmitted = false
    private let endpointer = ClickEndpointer()
    private var speculation: Task<Void, Never>?
    private(set) var isEndPending = false
    private var captureHint: ScreenTargetHint?
    private var captureStartedAt: TimeInterval?
    private var keyDownNS: UInt64?
    private var holdNS: UInt64?
    private var turnGeneration = 0
    private static var screenAccessNoticeShown = false
    private static let bubbleCapacity = 150
    private var input: (any TalkSpeechInput)?
    private var warmTask: Task<Void, Never>?
    private var glimpseTask: Task<VerifiedAXSession.QuickView, Never>?
    private var captureTask: Task<GuideObservation, Error>?
    private var captureRevision: WindowRevision?
    private var labelProbe: Task<Void, Never>?
    private var fileLookup: FileFinder.Lookup?
    private var rehearsal: Task<Void, Never>?
    private var rehearsing = ""
    private var rehearsals = 0
    private var planTask: Task<Void, Never>?, keptPlan: Task<Void, Never>?
    private var lookTask: Task<Void, Never>?
    private var lookingFor: String?
    private var planned = ""
    private var plans = 0
    private var asks = 0
    private var early = TalkSession.noEarlySteps
    private var earlyTask: Task<Void, Never>?
    private var pendingStep: (name: String, task: Task<EarlySteps.Outcome, Never>)?
    private var steadyWait: Task<Void, Error>?
    private var screenChangedAt: ContinuousClock.Instant?
    private var scannedLabels: VerifiedAXSession.LabelScan?
    var turnTask: Task<Void, Never>?
    var presentationTask: Task<Void, Never>?
    var askTransitionTask: Task<Void, Never>?
    var askInputSaveTask: Task<Bool, Never>?
    var activeAskID: UUID?
    let marks: TalkMarks
    private(set) var answerText = ""
    /// The microphone stays on between turns, so silence is no failure and a question needs no new recording.
    var isAlwaysOn = false
    var onWords: ((String) -> Void)?
    private var trim: (String) -> String = { $0 }
    var isHearing: Bool { input != nil }
    private var firstTextMarked = false
    private var speechRequested = false

    var onTurnCompleted: (() -> Void)?

    init(
        sessionController: SessionController,
        overlayState: PerryCursorState,
        output: any GuideSessionOutput,
        services: Services,
        tracer: PointerTraceRecorder? = nil
    ) {
        self.sessionController = sessionController
        self.overlayState = overlayState
        self.output = output
        self.services = services
        self.tracer = tracer ?? .live()
        marks = TalkMarks(overlayState: overlayState)
    }

    func keyDown() {
        keyDownNS = DispatchTime.now().uptimeNanoseconds
        output?.guideClearFailure()
        if phase != .idle {
            bargeIn()
        }
        do {
            switch sessionController.state {
            case .talking:
                break
            case .invoking(let invocation):
                var talk = TalkSessionState(id: UUID(), startedAt: Date(), transcript: "")
                talk.isListening = true
                try sessionController.startTalk(talk, attemptID: invocation.id)
            case .reporting, .failed:
                _ = sessionController.requestDismissal()
                fallthrough
            case .idle:
                let attemptID = UUID()
                try sessionController.wake(at: Date(), attemptID: attemptID)
                var talk = TalkSessionState(id: UUID(), startedAt: Date(), transcript: "")
                talk.isListening = true
                try sessionController.startTalk(talk, attemptID: attemptID)
            case .asking, .guiding, .executing:
                output?.guidePlay(.fail)
                output?.guideReportFailure("I’m still on your last task. Finish or stop it, then hold ⌃⌥ again.", recovery: nil)
                return
            }
        } catch {
            output?.guideReportFailure("I couldn’t start listening. Hold ⌃⌥ to try again.", recovery: nil)
            return
        }

        phase = .listening
        overlayState.voiceState = .listening
        overlayState.buddyState = .listening
        sessionController.updateTalk { $0.isListening = true }
        output?.guideShowOverlay()
        PerfMark.mark("talk.listening")
        services.prepareInput()
    }

    /// `speech` is already running when the microphone was on before the user began, and `heard` is what it has so far.
    func holdCommitted(with running: (any TalkSpeechInput)? = nil, saying heard: String = "", trim: @escaping (String) -> String = { $0 }) {
        guard phase == .listening, input == nil else { return }
        holdNS = DispatchTime.now().uptimeNanoseconds
        PerfMark.mark("talk.hold_commit")
        tracer.start()
        let speech = running ?? services.makeInput()
        input = speech
        self.trim = trim
        (speech as? SFSpeechInput)?.onPlanCandidate = { [weak self, weak speech] in
            guard let self, self.phase == .listening, self.input === speech else { return }
            self.probeLabels()
        }
        forgetRehearsal()
        forgetEarlySteps()
        speech.onHeard = { [weak self, weak speech] text in
            guard let self, self.input === speech else { return }
            let text = trim(text)
            self.onWords?(text)
            OnePartial.reading {
                self.revise(text, from: .recognizer)
            }
        }
        speech.onStreamed = { [weak self, weak speech] text in
            guard let self, self.input === speech else { return }
            let text = trim(text)
            self.onWords?(text)
            OnePartial.reading {
                self.revise(text, from: .decoder)
            }
        }
        let startedSynchronously: Bool
        do {
            startedSynchronously = try running != nil || speech.startIfReady()
        } catch {
            inputFailed(error)
            return
        }
        if !startedSynchronously {
            let generation = turnGeneration
            Task { @MainActor [weak self, weak speech] in
                guard let speech, self?.turnGeneration == generation, self?.input === speech else { return }
                do {
                    try await speech.start()
                } catch {
                    guard self?.turnGeneration == generation, self?.input === speech else { return }
                    self?.inputFailed(error)
                }
            }
        }
        captureHint = services.targetHint()
        captureStartedAt = services.now()
        captureRevision = captureHint?.processID.map { WindowRevision(pid: $0) }
        captureTask = Task { @MainActor in try await services.capture() }
        glimpseTask = Task { [captureHint] in await Self.lookAhead(captureHint) }
        services.output.prewarm()
        if !heard.isEmpty { speech.onHeard?(heard) }
    }

    private static func lookAhead(_ hint: ScreenTargetHint?) async -> VerifiedAXSession.QuickView {
        guard let hint else { return .unavailable }
        MenuCommand.take(hint.processID)
        return await SharedLook.take(hint)
    }

    func keyUp() {
        guard phase == .listening else { return }
        let releasedAt = DispatchTime.now().uptimeNanoseconds
        phase = .thinking
        clearLook()
        if pendingStep == nil {
            earlyTask?.cancel()
            earlyTask = nil
        }
        overlayState.voiceState = .processing
        overlayState.buddyState = .thinking
        sessionController.updateTalk { $0.isListening = false; $0.isWorking = true }
        let trace = tracer.stop()
        if let holdNS, releasedAt - holdNS >= 12_000_000_000 { services.output.prewarm() }
        turnTask = Task.now { [weak self] in
            await self?.run(trace: trace, releasedAt: releasedAt)
        }
    }

    func bargeIn() {
        PerfMark.mark("talk.bargein")
        abortActiveWork()
        PerfMark.mark("bargein.stop_returned")
    }

    func holdCancelled() {
        guard phase == .listening else { return }
        PerfMark.mark("talk.cancel.hold")
        abortActiveWork()
        _ = tracer.stop()
        overlayState.buddyState = .idle
        _ = sessionController.requestDismissal()
    }

    /// "Stop", said while Perry works.
    func stopTurn() {
        cancel()
        _ = sessionController.requestDismissal()
    }

    func cancel() {
        PerfMark.mark("talk.cancel.session")
        cancelAsk()
        abortActiveWork()
        _ = tracer.stop()
        marks.clear()
        overlayState.buddyState = .idle
    }

    private func abortActiveWork() {
        turnGeneration += 1
        services.output.shutUp()
        forgetEarlySteps()
        captureHint = nil
        captureStartedAt = nil
        captureRevision = nil
        turnTask?.cancel()
        turnTask = nil
        clearLabelProbe()
        captureTask?.cancel()
        captureTask = nil
        input?.cancel()
        input = nil
        forgetRehearsal()
        sessionController.updateTalk { $0.isListening = false; $0.isWorking = false }
        overlayState.voiceState = .idle
        phase = .idle
    }

    private func inputFailed(_ error: Error) {
        clearLabelProbe()
        PerfMark.mark("talk.input_failed")
        input?.cancel()
        input = nil
        guard phase == .listening else { return }
        output?.guideReportFailure(
            (error as? LocalizedError)?.errorDescription ?? "I couldn’t hear that. Try again.",
            recovery: Self.recovery(forInput: error)
        )
        sessionController.updateTalk { $0.isListening = false }
        overlayState.voiceState = .idle
        overlayState.buddyState = .idle
        phase = .idle
    }

    /// Each early question costs the user a model call. The recognizer adds words every half second or so,
    /// but hands them over one by one within a few milliseconds.
    private static let maxRehearsals = 6
    private static let burst: Duration = .milliseconds(20)

    private func revise(_ text: String, from source: EarlySteps.Source) {
        let retracted = SpokenSteps.isTakenBack(text)
        if retracted {
            cancelPredictions()
        } else {
            if source == .recognizer {
                rehearse(text)
                if !isAlwaysOn, phase == .listening, !services.hasSteerableTasks(), services.circledArea() == nil {
                    let reference = FileFinder.Reference(text).flatMap { $0.canPrepare ? $0 : nil }
                    if reference != fileLookup?.reference {
                        fileLookup?.result.cancel()
                        fileLookup = reference.map(FileFinder.Lookup.init)
                    }
                }
            }
            lookFor(text)
        }
        actEarly(text, from: source)
        if !retracted { planAhead(text) }
    }

    func pendingTarget(_ text: String) async -> String? {
        guard isAlwaysOn, phase == .listening, VerifiedPlanTool.enabled, early.done.isEmpty,
              !services.hasSteerableTasks(), services.circledArea() == nil, !SpokenSteps.isTakenBack(text),
              let pinned = captureHint, pinned.processID != nil, pinned.windowID != nil,
              services.targetHint() == pinned else { return nil }
        guard let name = QuickPick.literal(text) else {
            if VerifiedPlanCompiler.compile(text) != nil { probeLabels() }
            return nil
        }
        guard let pid = pinned.processID else { return nil }
        let revision = WindowRevision(pid: pid)
        guard let choice = await SharedLook.named(name, hint: pinned, runID: UUID()), !Task.isCancelled,
              let control = choice.target, phase == .listening, early.done.isEmpty, pendingStep == nil,
              services.targetHint() == pinned, revision.isCurrent else { return nil }
        marks.preview(control.frame, pid: pid, revision: revision)
        return control.label
    }

    func resumedSpeaking() {
        guard isAlwaysOn, phase == .listening else { return }
        cancelPredictions()
        clearLabelProbe()
        pendingStep?.task.cancel()
    }

    private func rehearse(_ heard: String) {
        guard let rehearse = services.rehearse, let captureTask, let pinned = captureHint else { return }
        let goal = QuickPick.spokenGoal(heard)
        guard goal != rehearsing else { return }
        rehearsing = goal
        rehearsal?.cancel()
        guard rehearsals < Self.maxRehearsals, QuickPick.eligible(heard), !services.hasSteerableTasks(), services.circledArea() == nil else { return }
        rehearsal = Task { @MainActor [weak self] in
            try? await Task.sleep(for: Self.burst, tolerance: .zero)
            await self?.waitForPause()
            guard !Task.isCancelled, let observation = try? await captureTask.value, !Task.isCancelled,
                  observation.processID == pinned.processID, observation.windowID == pinned.windowID,
                  (try? GuideTargetValidator.requireUnprotected(observation)) != nil else { return }
            self?.rehearsals += 1
            await rehearse(heard, pinned)
        }
    }

    private func planningInBrowser(_ heard: String) -> Bool {
        guard !isAlwaysOn, early.done.isEmpty, let hint = captureHint, services.planBrowser != nil, VerifiedPlanTool.enabled else { return false }
        return BrowserPlan.eligible(heard, target: hint)
    }

    /// Asks for the whole plan while the user is still talking, so the answer is ready or on its way when they stop.
    private func planAhead(_ heard: String, isFinal: Bool = false) {
        let browser = planningInBrowser(heard)
        guard let captureTask, let pinned = captureHint, earlyTask == nil, browser || (services.planAhead != nil && early.next == nil) else { return }
        let done = early.done.map(\.step)
        let goal = done.isEmpty ? heard : SpokenSteps.joined(SpokenSteps(heard).remaining(after: done))
        let key = SpokenNumbers.rehearsalKey(goal)
        // The slower recognizer repeats words the faster one already sent.
        if !browser, QuickPick.literal(goal) != nil || VerifiedPlanCompiler.compile(goal) != nil {
            cancelPlan()
            return
        }
        let canPlan = browser || OnePlan.eligible(goal)
        let canAsk = !isFinal && services.askAhead != nil && !SpokenSteps.saysNothingYet(goal) && AgentCoordinator.canAskAhead(goal)
        guard key.contains(" "), isFinal || (!planned.hasPrefix(key) && plans < Self.maxPlans), canPlan || canAsk,
              !services.hasSteerableTasks(), services.circledArea() == nil else { return }
        // The same words again are the same question, and cancelling it would throw away the answer on its way.
        if isFinal, browser {
            if key != planned { planTask?.cancel() }
            return
        }
        if isFinal, key == planned { keptPlan = planTask } else { planTask?.cancel() }
        planned = key
        planTask = Task { @MainActor [weak self] in
            if !isFinal {
                try? await Task.sleep(for: self?.input?.isPausing == true ? .milliseconds(5) : Self.burst, tolerance: .zero)
                await self?.waitForPause()
            }
            guard !Task.isCancelled, let observation = try? await self?.lookOrGoWithout(pinned, { try await captureTask.value }), !Task.isCancelled,
                  observation.processID == pinned.processID, observation.windowID == pinned.windowID,
                  (try? GuideTargetValidator.requireUnprotected(observation)) != nil else { return }
            if let self, warmTask == nil {
                warmTask = Task { @MainActor [services] in await services.warm() }
            }
            self?.plans += 1
            if browser {
                guard let self, phase == .listening, input != nil, services.targetHint() == pinned else { return }
                await services.planBrowser?(goal, pinned)
                return
            }
            let mayHold = canAsk && self?.asks == 0 && self?.isAlwaysOn == false && self?.input?.isPausing == true
                && self?.phase == .listening && self?.services.targetHint() == pinned && done.isEmpty
                && pinned.processID != nil && pinned.windowID != nil
            if canPlan, await self?.services.planAhead?(goal, pinned, isFinal, mayHold) == true { return }
            // With a key to let go of, a pause is nearly always the end. Without one, people stop to think.
            if self?.isAlwaysOn == true { try? await Task.sleep(for: Self.thoughtTime, tolerance: .zero) }
            guard canAsk, let self, !Task.isCancelled, phase == .listening, input?.isPausing == true, asks < Self.maxAsks else { return }
            asks += 1
            let prepared = await services.picture?(observation) ?? observation
            guard !Task.isCancelled, phase == .listening, services.targetHint() == pinned, input?.isPausing == true else { return }
            await services.askAhead?(heard, early.done, prepared) { [weak self] in
                guard let self else { return false }
                return asks == 1 && !isAlwaysOn && phase == .listening && input?.isPausing == true
                    && services.targetHint() == pinned && services.circledArea() == nil && !services.hasSteerableTasks()
            }
        }
    }

    private static let maxPlans = 10
    private static let maxAsks = 2
    private static let thoughtTime: Duration = .milliseconds(200)
    private static let longestWait: Duration = .milliseconds(400)

    /// A question about half a sentence is thrown away, and each one costs the user a model call. More words cancel this wait.
    private func waitForPause() async {
        if let local = input as? SFSpeechInput {
            await local.waitForPause(within: Self.longestWait)
            return
        }
        let deadline = ContinuousClock.now + Self.longestWait
        while !Task.isCancelled, input?.isPausing == false, ContinuousClock.now < deadline {
            try? await Task.sleep(for: .milliseconds(10), tolerance: .zero)
        }
    }

    /// The words before a step can still change for a moment after they are heard.
    private static let steadyTime: Duration = .milliseconds(60)
    /// "Open Photo" may still become "open Photo Booth".
    private static let appSteadyTime: Duration = .milliseconds(300)
    /// "Go to settings" may still become "go to settings and privacy".
    private static let nameSteadyTime: Duration = .milliseconds(300)
    private static let pausedSteadyTime: Duration = .milliseconds(120)

    /// Returns at once when new words make the step another one.
    private func waitUntilSteady(_ step: String) async -> Bool {
        let started = ContinuousClock.now
        var changes = early.changes
        let limit: Duration = if early.next != nil { Self.steadyTime }
            else if let said = early.beingSaid, said.isWhole { QuickPick.mayBeCutShort(said.step) ? Self.appSteadyTime : Self.steadyTime }
            else { Self.nameSteadyTime }
        while !Task.isCancelled, phase == .listening {
            if early.changes != changes {
                changes = early.changes
                if early.next != nil || early.beingSaid?.step != step { return true }
            }
            let waited = ContinuousClock.now - started
            if waited >= limit || waited >= Self.pausedSteadyTime && input?.isPausing == true { return true }
            let delay = min(limit - waited, max(.milliseconds(20), Self.pausedSteadyTime - waited))
            let timer = Task { [input] in
                if waited >= Self.pausedSteadyTime, let local = input as? SFSpeechInput {
                    await local.waitForPause(within: limit - waited)
                    try Task.checkCancellation()
                } else {
                    try await Task.sleep(for: delay, tolerance: .zero)
                }
            }
            steadyWait = timer
            _ = await withTaskCancellationHandler { try? await timer.value } onCancel: { timer.cancel() }
            if steadyWait == timer { steadyWait = nil }
        }
        return false
    }

    /// A site goes on drawing itself after the browser says it has loaded.
    private static let drawingTime: Duration = .seconds(6)

    private func revokeIfChanged(_ heard: String) {
        guard let pendingStep, !pendingStep.task.isCancelled else { return }
        let steps = SpokenSteps(heard).steps
        guard SpokenSteps.isTakenBack(heard) || steps.count <= early.done.count ||
                steps[early.done.count] != pendingStep.name || !zip(early.done, steps).allSatisfy({ $0.step == $1 }) ||
                services.hasSteerableTasks() || services.circledArea() != nil else { return }
        pendingStep.task.cancel()
        PerfMark.mark("talk.step.revoked")
    }

    private func actEarly(_ heard: String, from source: EarlySteps.Source) {
        let previous = early.changes
        early.hear(heard, from: source)
        if previous != early.changes { steadyWait?.cancel() }
        revokeIfChanged(heard)
        guard !planningInBrowser(heard), let act = services.actEarly, earlyTask == nil, early.hasCandidate, phase == .listening,
              !services.hasSteerableTasks(), services.circledArea() == nil else { return }
        earlyTask = Task { @MainActor [weak self] in
            while self?.phase == .listening, let step = self?.early.next ?? self?.early.beingSaid?.step {
                let wasCertain = self?.early.next == step
                guard await self?.waitUntilSteady(step) == true else { break }
                guard self?.early.next == step || wasCertain == false && self?.early.beingSaid?.step == step else { continue }
                if let self, self.planningInBrowser(self.early.latest) { break }
                guard let self, !Task.isCancelled, phase == .listening, !services.hasSteerableTasks(), services.circledArea() == nil else { break }
                let moving = !early.done.isEmpty
                let task = Task { @MainActor () -> EarlySteps.Outcome in
                    guard !Task.isCancelled else { return .notFound }
                    return await act(step, moving)
                }
                clearLook()
                pendingStep = (step, task)
                let outcome = await task.value
                guard !Task.isCancelled else { return }
                pendingStep = nil
                if task.isCancelled, outcome == .notFound { break }
                if outcome == .notFound, early.next == step, let changedAt = screenChangedAt, .now - changedAt < Self.drawingTime { continue }
                early.finish(step, outcome)
                guard case .done(let receipt) = outcome else { continue }
                screenChangedAt = .now
                PerfMark.mark("talk.early_step")
                sessionController.updateTalk { $0.earlyReceipt = receipt }
                lookAgain()
            }
            guard !Task.isCancelled, let self else { return }
            earlyTask = nil
            planned = ""
            planAhead(early.latest)
        }
    }

    /// Finds the button while its name is still being said. Nothing is pressed here.
    private func lookFor(_ heard: String) {
        guard let look = services.lookFor, phase == .listening, let pinned = captureHint, let pid = pinned.processID,
              pinned.windowID != nil, pendingStep == nil, early.done.isEmpty, !services.hasSteerableTasks(),
              services.circledArea() == nil else { clearLook(); return }
        let steps = SpokenSteps(heard).steps
        guard steps.count == 1, SpokenSteps.isPress(steps[0]), !SpokenSteps.isConsequential(steps[0]) else { clearLook(); return }
        let step = steps[0]
        guard step != lookingFor else { return }
        clearLook()
        lookingFor = step
        let revision = WindowRevision(pid: pid)
        lookTask = Task { @MainActor [weak self] in
            guard let control = await look(step, pinned), !Task.isCancelled, let self, phase == .listening,
                  self.lookingFor == step, services.targetHint() == pinned, pendingStep == nil,
                  services.circledArea() == nil, !services.hasSteerableTasks() else { return }
            marks.preview(control.frame, pid: pid, revision: revision)
        }
    }

    private func clearLook() {
        lookTask?.cancel()
        lookTask = nil
        lookingFor = nil
        marks.clearPreview()
    }

    private func actOnTheRest(of transcript: String) async -> Bool {
        let spoken = SpokenSteps(transcript)
        guard !planningInBrowser(transcript), let act = services.actEarly, !early.isClosed, !services.hasSteerableTasks(), services.circledArea() == nil,
              spoken.isLiteral, !spoken.pointsAtSomething, !SpokenSteps.takesBack(transcript), captureHint != nil else { return false }
        let left = spoken.remaining(after: early.done.map(\.step))
        if left.isEmpty { return !early.done.isEmpty && early.done.count == spoken.steps.count }
        guard left.allSatisfy({ !SpokenSteps.isConsequential($0) }) else { return false }
        for step in left {
            guard !Task.isCancelled, !services.hasSteerableTasks(), services.circledArea() == nil else { return false }
            let outcome = await act(step, !early.done.isEmpty)
            guard !Task.isCancelled else { return false }
            early.finish(step, outcome)
            guard case .done(let receipt) = outcome else { return false }
            PerfMark.mark("talk.last_step")
            sessionController.updateTalk { $0.earlyReceipt = receipt }
        }
        return true
    }

    private static let lastSearch: Duration = .milliseconds(150)

    private func readAhead(_ heard: String) -> Task<WindowLook.View, Never>? {
        guard let read = services.readAhead, services.circledArea() == nil, SpokenSteps(heard).onlyAsks(after: early.done.map(\.step)) else { return nil }
        let isChanging = !early.done.isEmpty
        return Task { await read(isChanging) }
    }

    private func lookAgain() {
        services.discardAhead?()
        services.repin()
        captureHint = services.targetHint()
        captureStartedAt = services.now()
        captureRevision = captureHint?.processID.map { WindowRevision(pid: $0) }
        captureTask?.cancel()
        captureTask = Task { @MainActor [services] in try await services.capture() }
        clearLabelProbe()
    }

    private func forgetEarlySteps() {
        earlyTask?.cancel()
        earlyTask = nil
        pendingStep?.task.cancel()
        pendingStep = nil
        steadyWait?.cancel()
        steadyWait = nil
        screenChangedAt = nil
        early = Self.noEarlySteps
    }

    private static var noEarlySteps: EarlySteps { EarlySteps { QuickPick.opens($0) } }

    private func cancelPlan() {
        planTask?.cancel()
        keptPlan?.cancel()
        warmTask?.cancel()
        (planTask, keptPlan, warmTask) = (nil, nil, nil)
        planned = ""
        services.discardAhead?()
    }

    private func cancelPredictions() {
        fileLookup?.result.cancel()
        fileLookup = nil
        cancelPlan()
        rehearsal?.cancel()
        rehearsal = nil
        rehearsing = ""
        clearLook()
        QuickPick.forgetRehearsal()
    }

    private func forgetRehearsal() {
        cancelPredictions()
        glimpseTask?.cancel()
        glimpseTask = nil
        rehearsals = 0
        plans = 0
        asks = 0
    }

    private func probeLabels() {
        if scannedLabels?.isFresh == false { clearLabelProbe() }
        guard labelProbe == nil, VerifiedPlanTool.enabled, !services.hasSteerableTasks(), services.circledArea() == nil,
              let pinned = captureHint, pinned.processID != nil, pinned.windowID != nil else { return }
        labelProbe = Task { @MainActor [weak self] in
            defer { if !Task.isCancelled { self?.labelProbe = nil } }
            let hint = pinned
            let deadline = ContinuousClock.now + .seconds(3)
            while !Task.isCancelled, ContinuousClock.now < deadline, self?.captureHint == pinned {
                guard let scan = await VerifiedAXSession.scanLabels(hint: hint), !Task.isCancelled else { return }
                self?.scannedLabels = scan
                guard await scan.changed(within: deadline - .now), !Task.isCancelled else { return }
                self?.scannedLabels = nil
                // Coalesce a burst from one layout pass without retaining the old labels.
                try? await Task.sleep(for: .milliseconds(8), tolerance: .zero)
            }
        }
    }

    private func clearLabelProbe() {
        labelProbe?.cancel()
        labelProbe = nil
        scannedLabels = nil
    }

    private func scanOnRelease() -> Task<VerifiedAXSession.ReleaseRead?, Never>? {
        guard VerifiedPlanTool.enabled, !isAlwaysOn, early.done.isEmpty, !early.isClosed, pendingStep == nil,
              !services.hasSteerableTasks(), services.circledArea() == nil,
              let glimpseTask, captureHint == services.targetHint() else { return nil }
        let words = QuickPick.spokenGoal(early.latest)
        guard words.isEmpty || words.hasPrefix("click") || words.hasPrefix("tap") ||
                QuickPick.namesAControl(words) || SpokenSteps.movesBetweenScreens(words) else { return nil }
        return Task(priority: .userInitiated) { await VerifiedAXSession.scanOnRelease(glimpseTask) }
    }

    private func run(trace: [TraceSample], releasedAt: UInt64) async {
        let generation = turnGeneration
        do {
            try Task.checkCancellation()
            guard let speech = input else { throw CancellationError() }
            if speech.needsLabels { probeLabels() }
            defer {
                if generation == turnGeneration {
                    clearLabelProbe()
                    forgetRehearsal()
                }
            }
            var reading = earlyTask == nil ? readAhead(early.latest) : nil
            defer { reading?.cancel() }
            var releaseRead: Task<VerifiedAXSession.ReleaseRead?, Never>?
            defer { releaseRead?.cancel() }
            try await speech.drainAfterRelease {
                if generation == turnGeneration { releaseRead = scanOnRelease() }
            }
            try Task.checkCancellation()
            let tailDone = DispatchTime.now().uptimeNanoseconds
            PerfMark.mark("talk.stt.tail_done")
            let (heard, words) = await speech.finalize()
            try Task.checkCancellation()
            guard turnGeneration == generation, input === speech else { throw CancellationError() }
            let transcript = trim(heard)
            let transcriptReady = DispatchTime.now().uptimeNanoseconds
            let lastVoice = speech.lastVoicedUptime
            let allowsSpeechPlan = speech.allowsSpeechPlan
            let preparedSpeech = speech.preparedSpeech
            PerfMark.mark("talk.stt.final")
            revokeIfChanged(transcript)
            input = nil
            if let earlyTask {
                let giveUp = Task { [services] in
                    try await Task.sleep(for: Self.lastSearch)
                    services.stopLookingEarly?()
                }
                await earlyTask.value
                giveUp.cancel()
            }
            try Task.checkCancellation()
            if !SpokenSteps(transcript).onlyAsks(after: early.done.map(\.step)) { reading?.cancel(); reading = nil }
            else if reading == nil { reading = readAhead(transcript) }
            sessionController.updateTalk { $0.transcript = transcript }
            guard !transcript.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
                if !isAlwaysOn { output?.guideReportFailure("I didn’t catch that. Hold ⌃⌥ and try again.", recovery: nil) }
                overlayState.voiceState = .idle
                overlayState.buddyState = .idle
                sessionController.updateTalk { $0.isWorking = false }
                phase = .idle
                return
            }
            try Task.checkCancellation()
            if services.hasSteerableTasks() {
                let captured = try? await captureTask?.value
                try Task.checkCancellation()
                let visible = captured.flatMap { (try? GuideTargetValidator.requireUnprotected($0)) != nil ? $0 : nil }
                let pointer = SteerPointer.read(words: words, trace: trace, elements: visible?.observedElements ?? [],
                                                window: SteerPointer.liveWindow)
                if services.steer(transcript, pointer) {
                    cancel()
                    _ = sessionController.requestDismissal()
                    return
                }
            }
            guard case .talking(let original) = sessionController.state else { throw CancellationError() }
            var hint = services.targetHint()
            let accepted = services.acceptInput(transcript, original.threadID, TalkContextKey(hint.processID, hint.windowID))
            let runID = accepted.request.id
            PerfMark.write("voice.accepted", runID: runID)
            if !isAlwaysOn, let keyDownNS, let holdNS {
                PerfMark.write("voice.key_down", runID: runID, atUptimeNS: keyDownNS)
                PerfMark.write("voice.hold", runID: runID, atUptimeNS: holdNS)
                if let first = (speech as? SFSpeechInput)?.firstBufferNS, first >= holdNS {
                    PerfMark.write("voice.first_input", runID: runID, atUptimeNS: first)
                }
            }
            if let lastVoice, lastVoice > 0, lastVoice <= Double(transcriptReady) / 1e9 {
                PerfMark.write("voice.last_buffer", runID: runID, atUptimeNS: UInt64(lastVoice * 1e9))
            }
            PerfMark.write("voice.released", runID: runID, atUptimeNS: releasedAt)
            PerfMark.write("voice.audio_end", runID: runID, atUptimeNS: tailDone)
            PerfMark.write("voice.transcript", runID: runID, atUptimeNS: transcriptReady)
            sessionController.updateTalk { $0.threadID = accepted.threadID }
            let guide: (start: (HomeController.AcceptedInput, AgentCoordinator.SpatialContext, Bool) -> Void, full: Bool)? = services.guide.flatMap {
                switch GuideIntentParser.parse(transcript) {
                case .guide: ($0, false)
                case .showEverything: ($0, true)
                default: nil
                }
            }
            var isDone = false
            var named: QuickPick.Choice?
            if allowsSpeechPlan, guide == nil {
                let before = early.done.count
                if !isAlwaysOn, early.done.isEmpty, captureHint == hint, let glimpseTask,
                   !services.hasSteerableTasks(), services.circledArea() == nil {
                    named = await QuickPick.requested(transcript, prepared: preparedSpeech, hint: hint, glimpse: glimpseTask, runID: runID)
                    named?.preparation?.releaseRead = releaseRead
                    try Task.checkCancellation()
                }
                if named == nil { isDone = await actOnTheRest(of: transcript) }
                try Task.checkCancellation()
                if !isDone {
                    if early.done.count > before {
                        lookAgain()
                        hint = services.targetHint()
                    }
                    planAhead(transcript, isFinal: true)
                }
            }
            // With everything done, the picture from before the presses is only a record of what the request was about.
            let taken = isDone ? try? await captureTask?.value : nil
            let captured = if let taken { taken } else { try await observationForTurn(hint: hint) }
            let needsPicture = guide != nil || services.circledArea() != nil
            let observation = needsPicture ? await services.picture?(captured) ?? captured : captured
            PerfMark.write("voice.observed", runID: runID)
            try Task.checkCancellation()
            if observation.screenshotData == nil, !Self.screenAccessNoticeShown, !CGPreflightScreenCaptureAccess() {
                Self.screenAccessNoticeShown = true
                output?.guideReportFailure(
                    "I can’t see your screen. Until you turn on Screen Recording, I answer from window text.",
                    recovery: .privacy(.screenRecording)
                )
            }

            let elements = observation.observedElements
            PerfMark.markDynamic("deixis.index.\(elements.count)")
            marks.index = ElementIndex(elements: elements)
            let bindings = DeixisResolver.resolve(words: words, trace: trace, elements: elements)
            if bindings.isEmpty {
                PerfMark.markDynamic("deixis.none")
            } else if bindings.contains(where: { $0.element != nil }) {
                PerfMark.markDynamic("deixis.element")
            } else if bindings.contains(where: { !$0.isWindowLevel }) {
                PerfMark.markDynamic("deixis.point")
            } else {
                PerfMark.markDynamic("deixis.window")
            }
            var spatial = AgentCoordinator.SpatialContext(
                observation: observation, bindings: bindings, skill: services.skill(observation),
                circledArea: services.circledArea()
            )
            if !isDone, !needsPicture { spatial.picture = services.picture }
            spatial.early = early.done
            spatial.unverifiedStep = early.isClosed
            spatial.isAlwaysOn = isAlwaysOn
            if let fileLookup, fileLookup.reference == FileFinder.Reference(accepted.request.text) {
                spatial.fileLookup = fileLookup
                self.fileLookup = nil
            }
            spatial.reading = reading
            if allowsSpeechPlan, let pinned = captureHint, accepted.request.text.utf8.elementsEqual(transcript.utf8),
               pinned.processID == observation.processID, pinned.windowID == observation.windowID {
                spatial.allowsSpeechPlan = true
                spatial.preparedSpeech = preparedSpeech
                if hint == pinned {
                    labelProbe?.cancel()
                    spatial.named = named.map { (transcript, $0) }
                    spatial.earlyLabels = scannedLabels
                    if named == nil, let prepare = services.preparePlan, VerifiedPlanTool.enabled, spatial.circledArea == nil,
                       pinned.processID != nil, pinned.windowID != nil, spatial.target == pinned,
                       let command = AgentCoordinator.speechPlan(spatial, goal: transcript),
                       scannedLabels?.isFresh != true {
                        clearLabelProbe()
                        spatial.preparedSpeech = command
                        let context = spatial
                        spatial.preparedPlan = .init(command: command, preparation: Task {
                            await prepare(command, context, accepted.threadID, runID)
                        })
                    }
                }
                if preparedSpeech != nil { PerfMark.write("voice.plan_reused", runID: runID) }
            }
            defer { spatial.preparedPlan?.preparation.cancel() }
            PerfMark.write("voice.context", runID: runID)
            try await accepted.saved.value
            PerfMark.write("voice.saved", runID: runID)
            PerfMark.mark("talk.saved")
            await presentationTask?.value
            try Task.checkCancellation()
            guard generation == turnGeneration else { throw CancellationError() }
            guard case .talking(let talk) = sessionController.state else { throw CancellationError() }
            if let guide {
                if let threadID = talk.threadID { await services.waitForConversation(threadID) }
                try Task.checkCancellation()
                guard case .talking(let current) = sessionController.state, current.id == talk.id else { throw CancellationError() }
                cancel()
                _ = sessionController.requestDismissal()
                guide.start(accepted, spatial, guide.full)
                return
            }
            PerfMark.mark("voice.routed", runID: runID)
            let run = services.run(accepted, spatial)
            presentationTask = run.completion
            sessionController.updateTalk { $0.threadID = run.threadID }
            try await SpeechTrace.$current.withValue(SpeechTrace(runID)) {
                try await stream(events: run.events, request: transcript, observation: observation)
            }
            if answerText.count > Self.bubbleCapacity, !VoiceController.speechIsAudible() {
                output?.guideReportFailure("Your sound is off, so the full answer is in our conversation.", recovery: .thread(run.threadID))
            }
            if !isAlwaysOn, Self.asksForReply(answerText) {
                await services.output.waitUntilFinished(limit: Self.speechWaitLimit)
                try Task.checkCancellation()
                startClick(forReply: true)
            }
        } catch is CancellationError {
            guard !Task.isCancelled else { return }
            PerfMark.markDynamic("talk.turn_cancelled")
            services.output.shutUp()
            sessionController.updateTalk { $0.isWorking = false }
            overlayState.voiceState = .idle
            overlayState.buddyState = .idle
            phase = .idle
        } catch {
            guard !Task.isCancelled else { return }
            PerfMark.markDynamic("talk.turn_failed.\(String(describing: type(of: error)))")
            services.output.shutUp()
            sessionController.updateTalk { $0.isWorking = false }
            overlayState.voiceState = .idle
            overlayState.buddyState = .blocked
            Self.logger.error("talk turn failed: \(String(describing: error), privacy: .public)")
            output?.guideReportFailure(
                (error as? ModelProviderError).map { AgentLoop.describe($0) } ?? Self.failureText(error),
                recovery: error is ResponseError || error is ModelProviderError ? .settings(.brain) : nil
            )
            phase = .idle
        }
    }

    static let speechWaitLimit: Duration = .seconds(180)
    static let logger = Logger(subsystem: "ai.perry.talk", category: "turn")

    static func failureText(_ error: Error) -> String {
        if let description = (error as? LocalizedError)?.errorDescription { return description }
        return "I couldn’t answer that (\(String(describing: error))). Try again."
    }

    private static func recovery(forInput error: Error) -> FailureRecovery? {
        switch error as? DictationController.DictationError {
        case .permissionDenied?: .privacy(.microphone)
        case .deviceUnavailable?: .settings(.voice)
        default: nil
        }
    }

    private struct ResponseError: LocalizedError {
        let message: String
        var errorDescription: String? { message }
    }

    private func observationForTurn(hint: ScreenTargetHint) async throws -> GuideObservation {
        try await lookOrGoWithout(hint) {
            guard let captureTask = self.captureTask else { return try await self.services.capture() }
            let startedAt = self.captureStartedAt
            let observation = try await captureTask.value
            try Task.checkCancellation()
            self.captureTask = nil
            let age = startedAt.map { self.services.now() - $0 } ?? 0
            guard self.captureRevision?.isCurrent != false, TalkCaptureFreshness.isUsable(
                processID: observation.processID, windowID: observation.windowID, hint: hint, age: age
            ) else {
                PerfMark.mark("talk.capture_stale")
                try Task.checkCancellation()
                return try await self.services.capture()
            }
            return observation
        }
    }

    /// "Open my browser" needs no window, so a request goes on without one when there is none to look at.
    func lookOrGoWithout(_ hint: ScreenTargetHint, _ look: () async throws -> GuideObservation) async throws -> GuideObservation {
        do {
            return try await look()
        } catch let error as ScreenError {
            try Task.checkCancellation()
            PerfMark.markDynamic("talk.no_look.\(error)")
            let isOwn = hint.processID == ProcessInfo.processInfo.processIdentifier
            return GuideObservation(
                snapshot: AXSnapshot(appBundleID: isOwn ? "" : hint.bundleID ?? "", windowTitle: "", elements: []),
                processID: isOwn ? nil : hint.processID
            )
        }
    }

    private func stream(events: AsyncStream<AgentLoopEvent>, request: String, observation: GuideObservation) async throws {
        var chunker = SentenceChunker()
        var completed = false
        let speaks = !SpokenSteps.onlyActs(request)
        var remark = "", isActing = false
        answerText = ""
        let preview = AnswerPreview { [weak self] text in
            self?.sessionController.updateTalk { $0.answerText = text }
        }
        defer { preview.flush() }
        firstTextMarked = false
        marks.beginTurn()
        speechRequested = false
        for await event in events {
            try Task.checkCancellation()
            switch event {
            case .textDelta(let delta):
                answerText += answerText.isEmpty ? String(delta.drop(while: \.isWhitespace)) : delta
                preview.submit(answerText)
                if !firstTextMarked, !answerText.isEmpty {
                    firstTextMarked = true
                    PerfMark.mark("answer.first_text", runID: SpeechTrace.current?.id)
                }
                if speaks, !isActing { chunker.feed(delta).forEach(speak) }
            case .draw(let command):
                marks.draw(command, observation: observation)
            case .finished(.completed):
                completed = true
            case .finished(.interrupted), .finished(.paused):
                throw CancellationError()
            case .finished(let outcome):
                throw ResponseError(message: outcome.failureReason ?? "I couldn’t finish that answer. Try again.")
            case .toolCallStarted(let call):
                isActing = true
                if !answerText.isEmpty { (remark, answerText) = (answerText, "") }
                chunker = SentenceChunker()
                if ToolGate.observeTools.contains(call.name) {
                    marks.clearForNewObservation()
                }
            case .toolCallFinished, .note:
                break
            }
        }
        try Task.checkCancellation()
        let endedActing = answerText.isEmpty
        if endedActing { answerText = remark }
        preview.submit(answerText)
        preview.flush()
        guard completed else {
            throw ResponseError(message: "The spoken answer ended unexpectedly. Your question and partial answer are still shown.")
        }
        if speaks {
            if isActing {
                if !endedActing || !speechRequested, !answerText.isEmpty { speak(answerText) }
            } else if let remainder = chunker.finish() { speak(remainder) }
        } else if Self.needsHearing(answerText) {
            speak(answerText)
        } else {
            output?.guidePlay(.done)
        }
        sessionController.updateTalk { $0.isWorking = false; $0.turnCount += 1 }
        await services.output.waitUntilFinished(limit: Self.speechWaitLimit)
        try Task.checkCancellation()
        overlayState.voiceState = .idle
        overlayState.buddyState = .success
        phase = .idle
        onTurnCompleted?()
    }

    private func speak(_ sentence: String) {
        if !speechRequested {
            speechRequested = true
            SpeechTrace.current?.first("speech.requested")
        }
        phase = .speaking
        overlayState.voiceState = .responding
        services.output.speak(sentence)
    }

    private var clickSpeech: any TalkSpeechOutput { services.clickOutput ?? services.output }

    /// After "open my bookmarks" only a question or bad news is worth saying aloud.
    static func needsHearing(_ answer: String) -> Bool {
        asksForReply(answer) || answer.contains(#/(?i)\b(?:not|cannot|unable|failed|need|only)\b|n[’']t\b/#)
    }

    static func asksForReply(_ answer: String) -> Bool {
        answer.trimmingCharacters(in: .whitespacesAndNewlines).hasSuffix("?")
    }

    func startClick(forReply: Bool = false) {
        guard clickState == .idle || clickState == .failed else { return }
        clickOpenedForReply = forReply
        clickGeneration += 1
        let generation = clickGeneration
        clickSubmitted = false
        transcript = ""
        answer = ""
        error = nil
        clickThreadID = nil
        unheardAnswer = nil
        clickState = .requestingPermission
        let endpointer = self.endpointer
        let input = services.makeClickInput(
            { [weak self] text in Task { @MainActor in self?.handleClickTranscript(text, generation: generation) } },
            { [weak self] text in Task { @MainActor in self?.handleClickPartial(text, generation: generation) } },
            { [weak self, endpointer] time, rms in
                guard let outcome = endpointer.frame(rms: rms, at: time, generation: generation) else { return }
                Task { @MainActor in self?.handleClickOutcome(outcome, generation: generation) }
            },
            { [weak self] failure in Task { @MainActor in self?.handleClickFailure(failure, generation: generation) } }
        )
        clickInput = input
        input.prepare()
        clickPermissionTask = Task { [weak self] in
            guard let self else { return }
            let granted = await services.requestPermission()
            guard self.clickGeneration == generation, self.clickState == .requestingPermission else { return }
            guard granted else {
                failClick("I need microphone and speech recognition access. Turn both on for Perry in System Settings.")
                return
            }
            do {
                try input.start()
            } catch {
                failClick((error as? LocalizedError)?.errorDescription ?? "I couldn’t start listening. Check your microphone.")
                return
            }
            guard self.clickGeneration == generation, self.clickState == .requestingPermission else {
                input.cancel()
                return
            }
            endpointer.arm(generation: generation, startedAt: services.now())
            clickState = .listening
            clickSpeech.prewarm()
            armClickSilenceTimeout(generation: generation)
        }
    }

    func sendNow() {
        guard clickState == .listening else { return }
        if transcript.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            cancelClick()
        } else {
            finishListening(drainingOutstandingAudio: true)
        }
    }

    func finishListening(drainingOutstandingAudio: Bool = false) {
        guard clickState == .listening else { return }
        level = 0
        endProgress = 0
        clickState = .thinking
        clickFinalizeTask?.cancel()
        clickFinalizeTask = nil
        clickSilenceTask?.cancel()
        clickSilenceTask = nil
        endpointer.disarm()
        isEndPending = false
        speculation = nil
        let generation = clickGeneration
        let pad = drainingOutstandingAudio
            ? endpointer.releasePad(now: services.now(), latency: clickInput?.inputLatency ?? 0, generation: generation)
            : .zero
        guard pad > .zero else {
            closeClickInput(generation: generation)
            return
        }
        PerfMark.mark("talk.click.release_drain")
        clickFinalizeTask = Task { [weak self] in
            try? await Task.sleep(for: pad)
            guard let self, !Task.isCancelled, self.clickGeneration == generation, self.clickState == .thinking else { return }
            self.closeClickInput(generation: generation)
        }
    }

    private func closeClickInput(generation: Int) {
        clickInput?.finish()
        let timeout = services.finalTranscriptTimeout
        clickFinalizeTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: UInt64(timeout * 1_000_000_000))
            guard let self, !Task.isCancelled, self.clickGeneration == generation, self.clickState == .thinking, !self.clickSubmitted else { return }
            self.submitClick(self.transcript, generation: generation)
        }
    }

    func resetConversation() {
        cancelClick()
        transcript = ""
        answer = ""
        error = nil
    }

    func cancelClick() {
        clickGeneration += 1
        endpointer.disarm()
        isEndPending = false
        speculation?.cancel()
        speculation = nil
        clickPermissionTask?.cancel()
        clickPermissionTask = nil
        clickFinalizeTask?.cancel()
        clickFinalizeTask = nil
        clickSilenceTask?.cancel()
        clickSilenceTask = nil
        clickTurnTask?.cancel()
        clickTurnTask = nil
        clickInput?.cancel()
        clickInput = nil
        if let clickThreadID {
            services.stop(clickThreadID)
        }
        clickThreadID = nil
        clickSubmitted = false
        level = 0
        endProgress = 0
        guard clickState != .idle else { return }
        clickSpeech.shutUp()
        clickState = .idle
    }

    private func handleClickTranscript(_ text: String, generation: Int) {
        guard clickGeneration == generation else { return }
        switch clickState {
        case .listening, .thinking:
            clickInput = nil
            submitClick(text, generation: generation)
        default:
            break
        }
    }

    private func handleClickPartial(_ text: String, generation: Int) {
        guard clickGeneration == generation, clickState == .listening, !clickSubmitted, !text.isEmpty else { return }
        transcript = text
        if let outcome = endpointer.transcript(text, at: services.now(), generation: generation) {
            handleClickOutcome(outcome, generation: generation)
        }
        armClickSilenceTimeout(generation: generation)
    }

    func handleClickOutcome(_ outcome: ClickEndpointer.Outcome, generation: Int) {
        guard clickGeneration == generation, clickState == .listening else { return }
        switch outcome {
        case .meter(let value, let progress):
            level = value
            endProgress = progress
        case .pending:
            beginSpeculation()
        case .resumed:
            cancelSpeculation()
        case .commit:
            finishListening()
        case .abort:
            failClick("I didn’t hear anything. Check your microphone.")
        }
    }

    /// While the user may still continue, prepare only what is local and read-only. Nothing the draft says leaves the
    /// device, no tool runs, and nothing is saved until the turn commits.
    private func beginSpeculation() {
        guard speculation == nil, !clickSubmitted else { return }
        isEndPending = true
        PerfMark.mark("talk.end.pending")
        clickSpeech.prewarm()
        speculation = Task { @MainActor [services] in await services.warm() }
    }

    private func cancelSpeculation() {
        guard isEndPending else { return }
        PerfMark.mark("talk.end.resumed")
        isEndPending = false
        speculation?.cancel()
        speculation = nil
    }

    private func handleClickFailure(_ failure: Error, generation: Int) {
        guard clickGeneration == generation else { return }
        let message = (failure as? LocalizedError)?.errorDescription ?? "I couldn’t hear that. Try again."
        switch clickState {
        case .listening:
            failClick(message)
        case .thinking where !clickSubmitted:
            if transcript.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                failClick("I didn’t catch that. Try again.")
            } else {
                submitClick(transcript, generation: generation)
            }
        default:
            break
        }
    }

    private func submitClick(_ text: String, generation: Int) {
        guard clickGeneration == generation, !clickSubmitted else { return }
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            failClick("I didn’t catch that. Try again.")
            return
        }
        clickSubmitted = true
        clickFinalizeTask?.cancel()
        clickFinalizeTask = nil
        clickSilenceTask?.cancel()
        clickSilenceTask = nil
        transcript = trimmed
        clickState = .thinking
        clickInput = nil
        clickSpeech.prewarm()
        let accepted = services.acceptInput(trimmed, nil, nil)
        let run = services.run(accepted, nil)
        clickThreadID = run.threadID
        clickTurnTask = Task { [weak self] in
            await SpeechTrace.$current.withValue(SpeechTrace(accepted.request.id)) {
                await self?.consumeClick(events: run.events, request: trimmed, generation: generation)
            }
        }
    }

    private func consumeClick(events: AsyncStream<AgentLoopEvent>, request: String, generation: Int) async {
        let speaks = !SpokenSteps.onlyActs(request)
        var markup = InlineMarkupParser(validElementIDs: [])
        var chunker = SentenceChunker()
        var completed = false
        var interrupted = false
        var failureMessage: String?
        for await event in events {
            guard clickGeneration == generation else { return }
            switch event {
            case .textDelta(let delta):
                let result = markup.feed(delta)
                if !result.text.isEmpty {
                    SpeechTrace.current?.first("answer.first_text")
                    answer += result.text
                    for sentence in chunker.feed(result.text) where speaks {
                        clickState = .speaking
                        clickSpeech.speak(sentence)
                    }
                }
            case .finished(let outcome):
                switch outcome {
                case .completed:
                    completed = true
                case .interrupted, .paused:
                    interrupted = true
                default:
                    failureMessage = outcome.failureReason ?? "I couldn’t finish that answer. Try again."
                }
            case .toolCallStarted, .toolCallFinished, .note, .draw:
                break
            }
        }
        guard clickGeneration == generation else { return }
        if completed {
            let tail = markup.finish()
            if !tail.text.isEmpty {
                answer += tail.text
                for sentence in chunker.feed(tail.text) where speaks {
                    clickState = .speaking
                    clickSpeech.speak(sentence)
                }
            }
            if let rest = speaks ? chunker.finish() : Self.needsHearing(answer) ? answer : nil {
                clickState = .speaking
                clickSpeech.speak(rest)
            }
            if clickState == .speaking {
                await waitForClickSpeechEnd()
            }
            guard clickGeneration == generation else { return }
            if clickState == .speaking, !VoiceController.speechIsAudible() { unheardAnswer = clickThreadID.map { ($0, answer) } }
            clickThreadID = nil
            clickState = .idle
            onTurnCompleted?()
            if Self.asksForReply(answer) { startClick(forReply: true) }
        } else if interrupted {
            clickSpeech.shutUp()
            clickState = .idle
        } else {
            clickSpeech.shutUp()
            if failureMessage == nil { Self.logger.error("click turn ended without a result") }
            error = failureMessage ?? "My answer stopped before it finished. Try again."
            clickState = .failed
        }
    }

    private func waitForClickSpeechEnd() async {
        if let speechDrain = services.speechDrain {
            await speechDrain()
            return
        }
        await clickSpeech.waitUntilFinished(limit: Self.speechWaitLimit)
    }

    private func armClickSilenceTimeout(generation: Int) {
        clickSilenceTask?.cancel()
        let timeout = services.silenceTimeout
        clickSilenceTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: UInt64(timeout * 1_000_000_000))
            guard let self, !Task.isCancelled, self.clickGeneration == generation, self.clickState == .listening else { return }
            if self.clickOpenedForReply { return self.cancelClick() }
            self.failClick("I didn’t hear anything. Check your microphone.")
        }
    }

    private func failClick(_ message: String) {
        endpointer.disarm()
        isEndPending = false
        speculation?.cancel()
        speculation = nil
        clickFinalizeTask?.cancel()
        clickFinalizeTask = nil
        clickSilenceTask?.cancel()
        clickSilenceTask = nil
        clickInput?.cancel()
        clickInput = nil
        error = message
        clickState = .failed
    }
}
