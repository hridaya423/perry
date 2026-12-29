import Foundation
import PerryBrain
import PerryCore
import PerryGuide

/// Does what the user said step by step: by the names on screen where it can, and with one plan where it can't.
@MainActor
struct SpokenRun {
    let observations: AgentObservationStore
    let quickProvider: () -> (any ModelProvider)?
    let planner: () async -> (any ModelProvider)?
    let quickEyes: () -> (any ModelProvider)?
    let planMemory: () -> PlanMemory?

    /// The spoken steps still to do. Going to a step's page first leaves its press in the queue.
    @MainActor final class StepQueue {
        var steps: [String]
        var navigationWindow: ScreenTargetHint?
        /// Takes over from `steps` when what is left is more than presses by name.
        var plan: Plan?
        var awaitingApp: String?
        var openForModel: String?
        var askedForPlan = false
        var wentToPage = false
        /// A plan that says it is finished with part of the request untouched is asked for the rest once.
        var wasHeld = false
        /// Found before the loop began, and pressed inside it.
        var first: QuickPick.Choice?
        /// Still looking for the first press when the loop began.
        var search: Task<(QuickPick.Choice?, Plan?), Never>?
        var screenIsChanging: Bool
        let usesModel: Bool
        /// What to tell the user, a sentence for each part that is done.
        var said: [String] = []
        /// The page the next step was meant for, once it is open.
        var page: String?
        let namesCalculator: Bool

        /// Opening an app says something only when it was the last thing asked for.
        var told: String? {
            let told = said.enumerated().filter { $0.offset == said.count - 1 || !$0.element.hasPrefix("Opened ") }.map(\.element)
            return told.isEmpty ? nil : told.joined(separator: " ")
        }

        init(_ steps: [String], usesModel: Bool, screenIsChanging: Bool, said: [String] = []) {
            self.steps = steps
            self.usesModel = usesModel
            self.said = said
            self.screenIsChanging = screenIsChanging
            namesCalculator = steps.contains { $0.contains("calculator") }
        }
    }

    /// A sum needs no calculator, unless the user asked for one or is using it.
    func sum(_ goal: String, runID: UUID) async -> String? {
        guard let told = SpokenSum.answer(to: goal), !goal.localizedCaseInsensitiveContains("calculator"),
              let front = await frontWindow(runID: runID)?.bundleID, front != "com.apple.calculator" else { return nil }
        PerfMark.write("one.sum", runID: runID)
        return told
    }

    /// Does the front of a mixed request without a model: "9 times 9, then open Clock" is a sum and an app.
    private func takeKnownPart(of queue: StepQueue, runID: UUID) async -> Bool {
        for count in (1...min(queue.steps.count, 6)).reversed() {
            let goal = SpokenSteps.joined(Array(queue.steps.prefix(count)))
            guard count == 1 || OnePlan.mayBeKnown(goal) else { continue }
            if !queue.namesCalculator, let told = await sum(goal, runID: runID) {
                queue.said.append(told)
            } else if let plan = await plan(goal, screenIsChanging: queue.screenIsChanging, onlyKnown: true, runID: runID) {
                queue.plan = plan
            } else { continue }
            queue.steps.removeFirst(count)
            return true
        }
        return false
    }

    func next(in queue: StepQueue, runID: UUID) async -> SpokenStepsProvider.Next {
        if let first = queue.first {
            queue.first = nil
            return .press(first)
        }
        if queue.openForModel != nil { return .stuck }
        if let expected = queue.awaitingApp {
            guard let front = await frontWindow(runID: runID), front.bundleID == expected, front.windowID != nil else { return .stuck }
            queue.awaitingApp = nil
        }
        if let window = queue.navigationWindow {
            guard let name = queue.steps.first else { return .finished(nil) }
            guard let choice = await QuickPick.navigation(name, in: window, runID: runID) else { return .stuck }
            queue.steps.removeFirst()
            return .press(ready(choice, runID: runID))
        }
        if let search = queue.search {
            queue.search = nil
            let (chosen, plan) = await search.value
            guard !Task.isCancelled, plan != nil || chosen != nil else { return .stuck }
            queue.plan = plan
            if plan == nil, let chosen {
                queue.said.append(chosen.receipt)
                return .press(ready(chosen, runID: runID))
            }
        }
        defer { queue.screenIsChanging = true }
        while !Task.isCancelled {
            if queue.plan != nil {
                let found = await nextPlanned(in: queue, runID: runID)
                guard case .finished(let say) = found else { return found }
                if let say { queue.said.append(say) }
                queue.plan = nil
                continue
            }
            guard let step = queue.steps.first else { return .finished(queue.told) }
            if let page = await openPage(for: step, in: queue, runID: runID) { return .press(page) }
            if await takeKnownPart(of: queue, runID: runID) { continue }
            if let choice = await place(step, runID: runID, withModel: queue.usesModel && queue.page == nil && queue.steps.count == 1, screenIsChanging: queue.screenIsChanging) {
                queue.steps.removeFirst()
                queue.page = nil
                if choice.call.name == AppTools.launchName { queue.awaitingApp = choice.call.arguments["name"]?.stringValue }
                queue.said.append(choice.receipt)
                return .press(choice)
            }
            if let page = queue.page, let told = SpokenSteps.isAlready(step, page: page, showing: QuickPick.pressable(await shown(runID: runID)).map(\.label)) {
                queue.steps.removeFirst()
                queue.said.append(told)
                queue.page = nil
                continue
            }
            queue.askedForPlan = true
            let question = queue.steps.last.flatMap { SpokenSteps.isQuestion($0) ? $0 : nil }, doable = question == nil ? queue.steps : queue.steps.dropLast()
            if doable.isEmpty, let question, !queue.wentToPage {
                queue.wentToPage = true
                if let page = await pageNamed(in: question, runID: runID) { return .press(page) }
            }
            guard !doable.isEmpty, let plan = await plan(SpokenSteps.joined(doable), screenIsChanging: queue.screenIsChanging, runID: runID) else { return .stuck }
            queue.plan = plan
            queue.steps = question.map { [$0] } ?? []
        }
        return .stuck
    }

    struct Plan: Sendable {
        let goal: String
        let say: String?
        var ending: Task<OnePlan.Ending, Never>?
        let result: OnePlan.Result?
        var steps: [OnePlan.Step]
        var done: [String] = []
        var doneWhenMade = 0
        var remembered: PlanMemory.Key?
        /// The app in front when it was made.
        var app = ""
        /// What it did, by the names the controls really had. Nil once that includes something Perry shouldn't keep.
        var trail: [OnePlan.Step]? = []
        /// Text from the apps it has already left, such as a sum's answer.
        var seen: [String] = []
        var isGuess = false
        var remakes = 0
    }

    private enum Found: Sendable {
        case chosen(QuickPick.Choice?)
        case planned(Plan?)
    }

    /// Asks for one press and for a whole plan at once. A name the user said wins, then a plan. A picker that only knows single
    /// presses can answer "360 divided by 8" with Equals, so its choice counts only when there is no plan.
    func choose(_ goal: String, mayPlan: Bool, target: ScreenTargetHint, runID: UUID) async -> (QuickPick.Choice?, Plan?) {
        if let launch = await Task.detached(operation: { QuickPick.launch(goal) }).value {
            PerfMark.write("quick.app", runID: runID)
            return (launch, nil)
        }
        if mayPlan, OnePlan.compound(goal) { return (nil, await plan(goal, runID: runID)) }
        let provider = quickProvider(), eyes = quickEyes()
        return await withTaskGroup(of: Found.self, returning: (QuickPick.Choice?, Plan?).self) { group in
            group.addTask {
                let choice = await within(Self.chooseLimit) { await QuickPick.choose(goal, hint: target, runID: runID, provider: provider, eyes: eyes) }
                return .chosen(choice)
            }
            if mayPlan { group.addTask { .planned(await self.plan(goal, runID: runID)) } }
            defer { group.cancelAll() }
            var picked: QuickPick.Choice?
            for await found in group {
                switch found {
                case .chosen(let choice):
                    if let choice, !choice.isPicked { return (choice, nil) }
                    picked = choice
                case .planned(let plan):
                    if let plan { return (picked, plan) }
                }
            }
            return (picked, nil)
        }
    }

    func plan(_ goal: String, already: String = "", screenIsChanging: Bool = false, onlyKnown: Bool = false, runID: UUID) async -> Plan? {
        guard OnePlan.eligible(goal) else { return nil }
        let provider = onlyKnown ? nil : await planner(), memory = planMemory()
        let clock = ContinuousClock(), started = clock.now
        while !Task.isCancelled, let front = await frontWindow(runID: runID) {
            let revision = front.processID.map { WindowRevision(pid: $0) }
            switch await OnePlan.make(goal, already: already, hint: front, runID: runID, provider: provider, memory: memory) {
            case .made(let plan):
                let (steps, say) = plan.asSaid(in: observations.errand(runID: runID).request)
                return Plan(goal: goal, say: say, ending: plan.ending, result: plan.result, steps: steps, remembered: plan.remembered, app: front.bundleID ?? "")
            case .declined: return nil
            case .unreadable: break
            }
            guard screenIsChanging, clock.now - started < Self.settleLimit else { break }
            if let revision { await revision.wait(within: .milliseconds(30)) }
            else { try? await Task.sleep(for: .milliseconds(30)) }
        }
        return nil
    }

    /// As many of the planned steps as can run on the page in front, or word that they are all done. A name that isn't on a
    /// new page means planning the rest again with the names that are.
    private func nextPlanned(in queue: StepQueue, runID: UUID) async -> SpokenStepsProvider.Next {
        while !Task.isCancelled {
            guard let plan = queue.plan else { return .stuck }
            if plan.steps.isEmpty, !plan.isGuess {
                let end = await ending(plan, runID: runID)
                if case .finished(let said) = end, plan.result == nil, !queue.wasHeld,
                   Errand.claimsUntyped(said, done: plan.done) || Errand.missing(from: plan.goal, done: plan.done, say: said) != nil {
                    queue.wasHeld = true
                    PerfMark.write("one.held_open", runID: runID)
                    guard var rest = await self.plan(plan.goal, already: plan.done.joined(separator: " "), screenIsChanging: true, runID: runID) else { return .stuck }
                    (rest.done, rest.doneWhenMade, rest.remakes, rest.seen) = (plan.done, plan.done.count, plan.remakes + 1, plan.seen)
                    (rest.app, rest.trail) = (plan.app, plan.trail)
                    queue.plan = rest
                    continue
                }
                if case .finished(let said) = end, plan.result == nil, Errand.claimsUntyped(said, done: plan.done) { return .stuck }
                remember(plan, end, runID: runID)
                return end
            }
            guard let found = plan.steps.isEmpty ? .stuck : await placePlanned(in: queue, runID: runID) else { continue }
            guard case .stuck = found else {
                if case .press(let choice) = found, choice.call.name != NamedStepsTool.name {
                    queue.plan?.done.append(choice.receipt)
                    observations.did(choice.receipt, runID: runID)
                }
                return found
            }
            if let key = plan.remembered {
                planMemory()?.forget(key)
                PerfMark.write("one.forgotten", runID: runID)
            }
            guard plan.done.count > plan.doneWhenMade || plan.remembered != nil, plan.remakes < Self.maxRemakes, !Task.isCancelled else { return .stuck }
            PerfMark.write("one.again", runID: runID)
            guard var again = await self.plan(plan.goal, already: plan.done.joined(separator: " "), screenIsChanging: plan.isGuess, runID: runID) else { return .stuck }
            (again.done, again.doneWhenMade, again.remakes, again.seen) = (plan.done, plan.done.count, plan.remakes + 1, plan.seen)
            (again.app, again.trail) = (plan.app, plan.trail)
            queue.plan = again
        }
        return .stuck
    }

    /// Every step was checked as it ran, so the same request can skip the model next time.
    private func remember(_ plan: Plan, _ end: SpokenStepsProvider.Next, runID: UUID) {
        guard let memory = planMemory(), plan.result == nil else { return }
        guard case .finished(let said) = end else {
            if let key = plan.remembered { memory.forget(key) }
            return
        }
        // The answer never waits for this.
        Task {
            guard case .controls(let controls, _, _, _) = await VerifiedAXSession.open(EnvironmentProbe.inFront(), runID: UUID(), budget: QuickPick.readLimit) else { return }
            let screen = OnePlan.rows(OnePlan.usable(controls)).hashValue
            if let key = plan.remembered {
                memory.worked(key, screen: screen)
            } else if let trail = plan.trail, !trail.isEmpty, !OnePlan.mayBeKnown(plan.goal) {
                memory.learn(plan.goal, app: plan.app, steps: trail, say: said, screen: screen)
                PerfMark.write("one.learned", runID: runID)
            }
        }
    }

    private static let maxRemakes = 3

    /// A sentence with a number in it is said only once that number is on screen. If it never is, a sum went wrong, and anything
    /// else is told by its steps, each of which was checked as it ran.
    private func ending(_ plan: Plan, runID: UUID) async -> SpokenStepsProvider.Next {
        var say = plan.say
        if let ending = plan.ending {
            guard case .said(let sentence) = await ending.value else { return .stuck }
            say = sentence
        }
        let steps = plan.done.isEmpty ? nil : plan.done.joined(separator: " ")
        guard let say else { return .finished(steps) }
        let clock = ContinuousClock(), started = clock.now
        var isSum = plan.result != nil
        while !Task.isCancelled {
            let view = if let front = await frontWindow(runID: runID) {
                await VerifiedAXSession.open(front, runID: runID, budget: QuickPick.readLimit, mayClick: true)
            } else { VerifiedAXSession.QuickView.unavailable }
            let controls = if case .controls(let items, _, _, _) = view { items } else { [VerifiedControl]() }
            let shown = OnePlan.texts(controls)
            isSum = isSum || OnePlan.isCalculator(controls)
            if let result = plan.result {
                if let number = result.read(from: shown) { return .finished("\(say) \(number).") }
            } else if OnePlan.isBorneOut(say, goal: plan.goal, by: plan.seen + shown) { return .finished(say) }
            guard clock.now - started < Self.nameLimit else { break }
            try? await view.waitForUpdate(runID: runID, within: .milliseconds(20))
        }
        return isSum || steps == nil ? .stuck : .finished(steps)
    }

    private func shown(runID: UUID) async -> [VerifiedControl] {
        guard let front = await frontWindow(runID: runID),
              case .controls(let shown, _, _, _) = await VerifiedAXSession.open(front, runID: runID, budget: QuickPick.readLimit) else { return [] }
        return shown
    }

    /// Nil when a step turned out to be done already.
    private func placePlanned(in queue: StepQueue, runID: UUID) async -> SpokenStepsProvider.Next? {
        guard let plan = queue.plan, let step = plan.steps.first else { return .stuck }
        if case .open(let app) = step {
            guard let launch = QuickPick.launch("open \(app == "browser" ? "my browser" : app)") else { return .stuck }
            if launch.call.name == AppTools.launchName {
                queue.awaitingApp = launch.call.arguments["name"]?.stringValue
            }
            if !plan.done.isEmpty, plan.ending != nil || plan.say?.contains(where: \.isNumber) == true { queue.plan?.seen += OnePlan.texts(await shown(runID: runID)) }
            queue.plan?.steps.removeFirst()
            queue.plan?.trail?.append(step)
            return .press(launch)
        }
        if case .spot(let spot) = step {
            guard spot.action == .scroll else { return .stuck }
            if queue.screenIsChanging { await pageArrives(runID: runID) }
            queue.plan?.steps.removeFirst()
            queue.plan?.trail = nil
            return .press(NamedStepsTool.one(step, told: "Scrolled \(spot.direction ?? "down")."))
        }
        let errand = observations.errand(runID: runID)
        let needsDocument = !errand.hasMadeDocument && (OnePlan.makesNew(plan.goal) || OnePlan.makesNew(errand.request))
        // An app launch can restore a previous document. Wait for the creation receipt before preparing any write.
        let available = needsDocument ? Array(plan.steps.prefix { if case .type = $0 { return false }; return true }) : plan.steps
        guard !available.isEmpty else { return .stuck }
        if available.count == plan.steps.count,
           let run = OnePlan.oneRun(available, for: plan.goal, editsDocuments: MenuCommand.editsDocuments(await frontWindow(runID: runID)?.bundleID),
                                    createdDocument: errand.hasMadeDocument) {
            var say = plan.say
            if let ending = plan.ending {
                guard case .said(let sentence) = await ending.value else { return .stuck }
                say = sentence
            }
            queue.plan?.steps = []
            PerfMark.write("one.run", runID: runID)
            return .press(NamedStepsTool.planned(run, say: say))
        }
        if case .menu(let path) = step {
            guard OnePlan.mayChoose(path, for: plan.goal) else { return .stuck }
            queue.plan?.steps.removeFirst()
            if MenuCommand.namesContent(path) { queue.plan?.trail = nil } else { queue.plan?.trail?.append(step) }
            return .press(NamedStepsTool.one(step, told: MenuCommand.told(path)))
        }
        let clock = ContinuousClock(), started = clock.now
        var readableSince: ContinuousClock.Instant?
        while !Task.isCancelled, let front = await frontWindow(runID: runID) {
            if case .type(let text) = step, CursorText.document(front.processID) != nil {
                guard !NativeDocumentInput.terminals.contains(front.bundleID ?? ""),
                      let choice = NamedStepsTool.documentWrite(text, goal: plan.goal, observations: observations, runID: runID) else { return .stuck }
                queue.plan?.steps.removeFirst()
                queue.plan?.trail = nil
                return .press(choice)
            }
            var isLoading = false
            let view = await SharedLook.open(front, runID: runID)
            if case .controls(let controls, let session, let window, false) = view {
                isLoading = queue.screenIsChanging ? await session.isLoadingPage() : false
                readableSince = isLoading ? nil : readableSince ?? clock.now
                if let batch = OnePlan.batch(available, goal: plan.goal, in: controls) {
                    var values: [String: String] = [:]
                    if !batch.fields.isEmpty {
                        guard let read = try? await session.read(valueLabels: batch.fields, budget: QuickPick.readLimit) else { return .stuck }
                        for control in read where VerifiedPlan.isField(control.role) && batch.fields.contains(control.label) { values[control.label] = control.value ?? "" }
                    }
                    if batch.wire.count == 1, case .array(let fill) = batch.wire[0], fill.count == 3, fill[0].stringValue == "fill",
                       let label = fill[1].stringValue, let shown = values[label], shown == fill[2].stringValue {
                        // The box already says that, so the search has been run.
                        queue.plan?.steps.removeFirst(batch.count)
                        queue.plan?.done.append(batch.receipt)
                        queue.plan?.trail?.append(contentsOf: batch.found)
                        return nil
                    }
                    let call = ToolCall(id: UUID().uuidString, name: VerifiedPlanTool.name, arguments: .object(["steps": .array(batch.wire)]))
                    queue.plan?.steps.removeFirst(batch.count)
                    queue.plan?.isGuess = batch.isGuess
                    if batch.namesContent { queue.plan?.trail = nil } else { queue.plan?.trail?.append(contentsOf: batch.found) }
                    PerfMark.write("one.batch", runID: runID)
                    return .press(ready(.init(call: call, receipt: batch.receipt, preparation: .init(window: window, session: session, callID: call.id, values: values)), runID: runID))
                }
            }
            guard queue.screenIsChanging, clock.now - started < (isLoading ? Self.pageLimit : Self.settleLimit), readableSince.map({ clock.now - $0 < Self.nameLimit }) ?? true else { return .stuck }
            SharedLook.forget()
            try? await view.waitForUpdate(runID: runID)
        }
        return .stuck
    }

    func openPage(for step: String, in queue: StepQueue, runID: UUID) async -> QuickPick.Choice? {
        guard let (page, press) = SpokenSteps.onItsPage(step),
              let choice = await place(page, runID: runID, withModel: false, screenIsChanging: queue.screenIsChanging),
              choice.isHarmless(for: page) else { return nil }
        queue.steps[0] = press
        queue.page = page.replacing(#/^go to /#, with: "")
        return choice
    }

    private func pageNamed(in question: String, runID: UUID) async -> QuickPick.Choice? {
        guard let front = await frontWindow(runID: runID), case .controls(let controls, let session, _, _) = await SharedLook.open(front, runID: runID) else { return nil }
        let tabs = controls.filter { $0.role == "AXRadioButton" && $0.enabled }.map(\.label)
        guard let page = SpokenSteps.pageNamed(in: question, among: tabs),
              let read = try? await session.read(valueLabels: [page], budget: QuickPick.readLimit),
              read.contains(where: { $0.role == "AXRadioButton" && $0.label == page && $0.value == "0" }) else { return nil }
        return await place("switch to \(page.lowercased())", runID: runID, withModel: false, screenIsChanging: false)
    }

    /// Finds the control or app for one spoken step in whatever window is in front now, and readies it to be pressed.
    /// The screen may still be drawing after the step before, so a name gets a moment to appear.
    func place(_ step: String, runID: UUID, withModel: Bool, screenIsChanging: Bool) async -> QuickPick.Choice? {
        let request = SpokenSteps.request(step), clock = ContinuousClock(), started = clock.now
        guard SpokenSteps.isPress(request) else { return nil }
        if let launch = QuickPick.launch(request) { return launch }
        if let scroll = QuickPick.scroll(request) {
            if screenIsChanging { await pageArrives(runID: runID) }
            return scroll
        }
        var readableSince: ContinuousClock.Instant?, isLoading = false
        var session: VerifiedAXSession?
        while !Task.isCancelled {
            guard let front = await frontWindow(runID: runID) else { return nil }
            switch await QuickPick.find(request, hint: front, runID: runID, continuing: session) {
            case .found(let choice): return ready(choice, runID: runID)
            case .missing(let loading, let observed):
                (isLoading, readableSince, session) = (loading, loading ? nil : readableSince ?? clock.now, observed)
            case .unreadable: session = nil
            }
            guard screenIsChanging, clock.now - started < (isLoading ? Self.pageLimit : Self.settleLimit), readableSince.map({ clock.now - $0 < Self.nameLimit }) ?? !WindowEyes.isBlind(front.bundleID) else { break }
            SharedLook.forget()
            if let session { try? await session.waitForUpdate(runID: runID) }
            else if let pid = front.processID { await WindowRevision(pid: pid).wait(within: .milliseconds(30)) }
            else { try? await Task.sleep(for: .milliseconds(30)) }
        }
        guard !Task.isCancelled else { return nil }
        if let launch = QuickPick.launch(request, bySound: true) { return launch }
        guard withModel, !Task.isCancelled, let front = await frontWindow(runID: runID) else { return nil }
        let quick = quickProvider(), eyes = quickEyes()
        return await within(Self.chooseLimit) { await QuickPick.choose(request, hint: front, runID: runID, provider: quick, eyes: eyes) }
            .map { ready($0, runID: runID) }
    }

    /// A page that is still loading has nothing to scroll.
    private func pageArrives(runID: UUID) async {
        let deadline = ContinuousClock.now + Self.pageLimit
        while !Task.isCancelled, ContinuousClock.now < deadline, let front = await frontWindow(runID: runID),
              case .controls(_, let session, _, _) = await VerifiedAXSession.open(front, runID: runID, budget: QuickPick.readLimit, mayClick: true), await session.isLoadingPage() {
            try? await session.waitForUpdate(runID: runID)
        }
    }

    private static let pageLimit: Duration = .seconds(5)
    private static let nameLimit: Duration = .milliseconds(300)
    private static let settleLimit: Duration = .milliseconds(1500)
    private static let chooseLimit: Duration = .seconds(5)

    func frontWindow(runID: UUID) async -> ScreenTargetHint? {
        let front = await EnvironmentProbe.inFront()
        guard !TrustGuard().isWindowBlocked(WindowContext(appBundleID: front.bundleID ?? "", title: front.windowTitle ?? "")) else { return nil }
        observations.setTarget(front, runID: runID)
        return front
    }

    func ready(_ choice: QuickPick.Choice, runID: UUID) -> QuickPick.Choice {
        SharedLook.forget()
        if let preparation = choice.preparation {
            observations.prepare(preparation, runID: runID)
        }
        return choice
    }
}
