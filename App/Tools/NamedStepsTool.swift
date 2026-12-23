import AppKit
import Foundation
import PerryBrain
import PerryCore
import PerryGuide

/// Steps the model gives by name, found and checked by Perry on this Mac in the time a picture would take to capture.
/// The answer lists what the window holds afterwards, so the model needs no picture to go on.
struct NamedStepsTool: DraftedToolExecutor {
    static let name = "ui.do", draftedList = "steps"
    let worker: ToolWorkerContext
    var onActuation: (@Sendable (CGPoint, String?) -> Void)?

    var spec: ToolSpec { Self.schema }

    static let schema = ToolSpec(
        name: Self.name,
        description: """
        The way to act on this Mac. Give the whole request in one call, with the steps for windows that open on the way: guess the \
        names those usually have, such as Create, Choose or OK. A name that isn't there does no harm. Each step is found and checked as it \
        runs, and the names now in the window come back as text. Steps:
        open <app>
        press <name of a button, tab, checkbox, link or list row, or of a column to sort by it; for a menu button or pop-up, press it, then press the choice, in the same call; \
        Name #2 is the second one with that name, from the top>
        write <text> (goes where the cursor is, which in a new document, note, sheet or graph is already the right place, so don't click first; it may have several lines, and in a spreadsheet each \
        line goes in the next cell down)
        type <text> into <field name> (replaces what is there; a search or address field also runs it; into a slider, type a number)
        menu <menu> > <command>
        key <Return, Tab, F3, a shortcut such as cmd+b, or a plain key such as g or numpad 7 where the app takes keys as commands; key down 3 times repeats it, hold w 2 seconds keeps it down>
        click <x>,<y> (a place in the latest picture, only for what has no name; also doubleclick, tripleclick, rightclick, hover, and shift click or cmd click to select more)
        drag <x>,<y> to <x>,<y> (in the latest picture, or by name as in drag Notes.txt to Archive: moves, resizes, draws or selects what is between; also shift drag)
        scroll down 5 (also at a place or in a named list)
        wait for <text>, 20 seconds (goes on as soon as that text is in the window; wait 2 just waits)
        chase <x>,<y> 30 times (clicks that thing, then again at once wherever it turns up next, as in a reaction game)
        press and click take 10 times at the end as well. Before sending, paying or deleting what the user didn't ask for, Perry asks them itself, so give the step.
        No steps reads the window. Stops at the first step it can't do and says what is there instead. If the steps finish \
        everything the user asked, put one short sentence for them in say and the task ends: say what is done, never what comes \
        next. say is "" if any part of the request is left, or if they asked something you haven't read yet.
        """,
        inputSchema: .object([
            "type": .string("object"),
            "properties": .object([
                "steps": .object(["type": .string("array"), "items": .object(["type": .string("string")])]),
                "say": .object(["type": .string("string"), "description": .string("What to tell the user if these steps finish the whole request, else \"\""), "default": .string("")]),
                "replaces": .object(["type": .string("boolean"), "description": .string("true only if the user asked for words that are already there to be changed or removed")]),
            ]),
            "required": .array([.string("steps"), .string("say")]),
            // Asked for every time, because some models otherwise spend another turn just to say it is done.
            // Models add fields they know from other tools, and none of them changes what these steps do.
            "additionalProperties": .bool(true),
        ]),
        tier: .yellow, surfaces: [.agent], requiredCapabilities: [.tools]
    )

    // MARK: Running them

    struct Stopped: Error {
        let reason: String
        /// Set when the user's own words would go. The call may allow that further on.
        var losesText = false
        /// The control may be there without a name.
        var needsPicture = false
        var hasActed = false
        var isWithoutWindow = false
        /// Set when it stopped within one group of steps, some of which were done.
        var done: [String] = []
    }

    private var spots: SpotRunner { SpotRunner(worker: worker, onActuation: onActuation) }

    func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
        if let draft = context.draft, !context.unattended { return try await run(StepFeed(call: call, draft: draft), context: context) }
        var steps: [OnePlan.Step] = []
        for text in call.arguments["steps"]?.arrayValue?.compactMap(\.stringValue) ?? [] {
            guard let step = Self.parse(text) else { return .text(call.id, "ui.do: \(Self.unreadable(text)) Nothing was done.", isError: true) }
            steps += step
        }
        if context.unattended { return try await StepsBehind(worker: worker).run(steps, call: call, context: context) }
        return try await run(StepFeed(steps, call: call), context: context)
    }

    func run(_ given: StepFeed, context: ToolContext, screenIsChanging wasChanging: Bool = false) async throws -> ToolResult {
        var feed = given, isAtCursor = false
        let call = given.call, runID = context.runID, wasAsked = feed.isOpen || !feed.steps.isEmpty
        var mayReplace = feed.call.arguments["replaces"]?.boolValue == true, wasOpened = false, last: OnePlan.Step?
        var receipts: [String] = [], isProven = true, screenIsChanging = wasChanging, watch: WindowEyes.Watch?
        let target = EnvironmentProbe.frontmostTarget(), began = target.windowID
        if wasAsked { EnvironmentProbe.raiseFocusedWindow(target) }
        var lastWindow = began, place: CursorText.Place?, isDrawn = false, written: [Written?] = []
        let readsBack = (feed.isOpen || FinishClaim.sentence(call.arguments) != nil) && !Self.namesPlace(worker.observations.errand(runID: runID).request)
        PerfMark.write(feed.isOpen ? "do.begin_drafted" : "do.begin", runID: runID)
        defer { PerfMark.write("do.end", runID: runID) }
        do {
            while true {
                try feed.refresh()
                if feed.steps.isEmpty, feed.isOpen {
                    if feed.writing != nil, let (receipt, isShown) = try await writeAlong(&feed, mayReplace: mayReplace, context: context) {
                        receipts.append(receipt)
                        worker.observations.did(receipt, runID: runID)
                        (last, isProven, screenIsChanging) = (.type(""), isShown, true)
                    } else {
                        try await feed.wait()
                    }
                    continue
                }
                guard let step = feed.steps.first else { break }
                if feed.isRunaway, !receipts.isEmpty {
                    PerfMark.write("do.runaway", runID: runID)
                    let count = receipts.count
                    throw Stopped(reason: "you wrote the same step over and over without an end. \(count == 1 ? "One of them was" : "The first \(count) were") done, and the rest were not sent. If the user wants it done many times, write it once, as in press Next 40 times. If not, that step isn't getting you there: do it another way.", needsPicture: true)
                }
                if feed.isLooping, receipts.count >= 8, receipts.suffix(8).allSatisfy({ $0.contains(SpotRunner.unchanged) }) {
                    PerfMark.write("do.looping", runID: runID)
                    while receipts.count > 1, receipts.last == receipts.dropLast().last { receipts.removeLast() }
                    throw Stopped(reason: "you wrote the same step over and over, and it changes nothing here. The rest were not sent. Do it another way.", needsPicture: true)
                }
                if feed.isOpen {
                    // On a fast host the rest is a few milliseconds away, and steps that go together are quicker done together.
                    if feed.steps.count == 1, last == nil { try await Task.sleep(for: .milliseconds(15)); try feed.refresh() }
                    // Whether a style is for what was written or for what comes next depends on what comes next.
                    if Self.isStyle(step) { try await feed.waitForEnd() }
                }
                try await context.checkContinuation()
                let count = receipts.count
                if worker.observations.errand(runID: runID).done.last?.hasPrefix("Pressed cmd+a.") == true { try await CursorText.keepAllSelected(EnvironmentProbe.frontmostTarget().processID) }
                if case .press(let name) = step, let receipt = try await spots.choose(name, context: context) {
                    receipts.append(receipt)
                    worker.observations.did(receipt, runID: runID)
                    feed.removeFirst()
                    (last, isProven, screenIsChanging) = (step, false, true)
                    continue
                }
                if Self.isKeys(step), Self.key(step).map({ $0.isPlain && $0.name.count > 1 }) != true { await spots.closeMenu(runID: runID) }
                if count == 0, !isAtCursor, case .type = step { isAtCursor = worker.observations.errand(runID: runID).hasJustClicked }
                if feed.steps.count == 1, feed.isOpen || FinishClaim.sentence(feed.call.arguments) != nil, Self.isCommand(step), let window = await front(runID).flatMap({ VerifiedAXSession.frontTarget($0) }) {
                    watch = await WindowEyes.Watch.begin(window)
                }
                defer { if receipts.count > count { worker.observations.did(receipts[count], runID: runID) } }
                let pressedIn = lastWindow, now = EnvironmentProbe.frontmostTarget()
                lastWindow = now.windowID
                if Self.types(feed.steps.dropFirst().prefix(1)) { place = CursorText.Place(now.processID) }
                do {
                    switch step {
                    case .menu(let path):
                        let receipt: String, changed: Bool
                        do { (receipt, changed) = try await choose(path, mayReplace: mayReplace, typesLater: Self.types(feed.steps.dropFirst()), context: context) } catch let button as InWindow {
                            PerfMark.write("do.menu_in_window", runID: runID)
                            feed.replaceFirst(with: button.names.map { .press($0) })
                            continue
                        }
                        receipts.append(receipt)
                        isProven = changed
                        feed.removeFirst()
                    case .key(let keys):
                        let next: OnePlan.Step? = feed.steps.dropFirst().first
                        // In a document the next words wait their turn behind the key.
                        let isMidRun = switch next {
                        case .key(let following): following == keys || Keys.parse(keys)?.isPlain == true || Keys.parse(keys)?.staysPut == true
                        case .type: (Keys.parse(keys)?.isPlain == true || Keys.parse(keys)?.staysPut == true) && CursorText.document(worker.observations.target(runID: runID)?.processID) != nil
                        default: false
                        }
                        let (receipt, changed) = try await press(keys, mayReplace: mayReplace, typesLater: Self.types(feed.steps.dropFirst()), isMidRun: isMidRun, isInCanvas: isDrawn, context: context)
                        receipts.append(receipt)
                        isProven = changed
                        if !isAtCursor, Keys.parse(keys)?.isPlain == true, Self.isKeys(next), let pid = worker.observations.target(runID: runID)?.processID { isAtCursor = Keys.isInList(pid) }
                        feed.removeFirst()
                    case .open(let app):
                        receipts.append(try await open(app, context: context))
                        (isProven, wasOpened) = (true, true)
                        feed.removeFirst()
                    case .wait(let seconds, let text):
                        receipts.append(try await wait(seconds, for: text, isLast: feed.steps.count == 1 && !feed.isOpen, context: context))
                        feed.removeFirst()
                    case .hold(let keys, let seconds):
                        receipts.append(try await hold(keys, seconds, context: context))
                        isProven = false
                        feed.removeFirst()
                    case .spot(let spot) where spot.action == .chase:
                        receipts.append(try await chase(spot, context: context))
                        (isProven, isDrawn) = (false, self.isDrawn(runID))
                        feed.removeFirst()
                    case .spot(let spot) where spot.action == .drag:
                        let (receipt, changed) = try await drag(spot, context: context)
                        receipts.append(receipt)
                        (isProven, isDrawn, isAtCursor) = (false, self.isDrawn(runID), changed)
                        feed.removeFirst()
                    case .spot:
                        let group = feed.steps.prefix(feed.isLooping ? 4 : SpotRunner.most).prefix { if case .spot(let spot) = $0 { ![.chase, .drag].contains(spot.action) } else { false } }.compactMap { if case .spot(let spot) = $0 { spot } else { nil } }
                        receipts += try await spots.run(group, isFresh: receipts.isEmpty, beforeKeys: Self.isKeys(feed.steps.dropFirst(group.count).first), context: context)
                        feed.removeFirst(group.count)
                        (isProven, isDrawn, isAtCursor) = (false, self.isDrawn(runID), ![.scroll, .hover].contains(group.last?.action))
                    case .press, .type:
                        let named = feed.steps.prefix { switch $0 { case .press, .type: true; case .open, .menu, .key, .spot, .wait, .hold: false } }
                        let (receipt, count, checked, typed) = try await act(Array(named), screenIsChanging: screenIsChanging, isAtCursor: isAtCursor && Self.types(named.prefix(1)), since: pressedIn, from: place, after: last, mayReplace: mayReplace, readsBack: readsBack, context: context)
                        if case .type = feed.steps[count - 1], !checked { written.append(typed) }
                        receipts.append(receipt)
                        isProven = checked
                        // A cell being typed in says it is a text box, but the sheet around it still says nothing.
                        if case .type = feed.steps[count - 1] { isDrawn = !checked }
                        last = feed.steps[count - 1]
                        feed.removeFirst(count)
                        screenIsChanging = true
                        continue
                    }
                } catch let stopped as Stopped where stopped.losesText && !mayReplace && feed.isOpen {
                    try await feed.waitForEnd()
                    mayReplace = feed.call.arguments["replaces"]?.boolValue == true
                    guard mayReplace else { throw stopped }
                    continue
                }
                last = step
                screenIsChanging = true
            }
            if feed.isCut { return .text(call.id, "Done: \(receipts.joined(separator: " ")) The rest of these steps never arrived, so they were not done.", isError: true) }
        } catch let stopped as Stopped {
            receipts += stopped.done
            let done = receipts.isEmpty ? (stopped.hasActed ? "" : "Nothing was done.\n") : "Done: \(receipts.joined(separator: " "))\n"
            let told = "\(done)\(done.isEmpty ? "It" : "Then it") stopped: \(stopped.reason)\n\n", needsPicture = stopped.needsPicture || isAtCursor
            let early = needsPicture && !stopped.isWithoutWindow && worker.observations.errand(runID: runID).seesPictures ? expose(runID) : nil
            let first = previewing(told, early: early, isError: true, call: call, context: context) { _ in needsPicture }
            let view = await WindowLook.look(observations: worker.observations, runID: runID, screenIsChanging: !stopped.isWithoutWindow && (!receipts.isEmpty || stopped.hasActed), first: first)
            return await answer(told, view, needsPicture: needsPicture, early: early, isError: true, call: call, context: context)
        }
        // The plan this step came from already knows what comes next.
        if feed.call.arguments["quiet"]?.boolValue == true || worker.observations.errand(runID: runID).menuAt != nil { return .text(call.id, "Done: \(receipts.joined(separator: " "))") }
        if !isProven, let watch, await watch.sawChange() {
            PerfMark.write("do.seen_change", runID: runID)
            isProven = true
        }
        var objection = ""
        let isCanvas = isDrawn || worker.observations.target(runID: runID)?.processID.map(Keys.isInCanvas) == true
        // Typing that ends the steps is proven by its words. What a command did to them has been seen above.
        var isRead = !written.isEmpty && (isProven || Self.types([last].compactMap(\.self)[...]))
        if isRead, let pid = worker.observations.target(runID: runID)?.processID { await Keys.awaken(pid) }
        for typed in written where isRead { isRead = await typed?.isShown() == true }
        if isRead { isProven = true }
        if !written.isEmpty { PerfMark.write(isRead ? "do.read_back" : "do.not_read_back", runID: runID) }
        if wasAsked, isProven, isRead || !isCanvas || feed.call.arguments["planned"]?.boolValue != true, let say = FinishClaim.sentence(feed.call.arguments) {
            let shown = !isCanvas && say.contains(where: \.isNumber) ? await WindowLook.look(observations: worker.observations, runID: runID, screenIsChanging: true).shown : []
            if OnePlan.isBorneOut(say, goal: receipts.joined(separator: " "), by: shown) {
                guard let open = worker.observations.markFinished(callID: call.id, text: say, afterActing: true, isUnsaved: CursorText.isUnsaved(EnvironmentProbe.frontmostTarget().processID), runID: runID) else {
                    return .text(call.id, "Done: \(receipts.joined(separator: " "))")
                }
                objection = open + "\n\n"
            }
        }
        if objection.isEmpty, Self.types([last].compactMap(\.self)[...]), let shortfall = worker.observations.errand(runID: runID).shortfall {
            objection = "The task is still open: \(shortfall)\n\n"
        }
        // Taken while the names are being read. It is taken again if they change after it.
        let nowInFront = EnvironmentProbe.frontmostTarget().windowID
        let willShow = wasAsked && nowInFront != nil && worker.observations.errand(runID: runID).seesPictures
        let early = willShow && (isAtCursor || !isProven || isCanvas || nowInFront != began) ? expose(runID) : nil
        let told = (wasAsked ? "Done: \(receipts.joined(separator: " "))\n\n" : "") + objection
        // The names in a new window seldom say enough to go on: its documents, templates and drawings mostly have none.
        let needsPicture: @Sendable (WindowLook.View) -> Bool = { [isUnsure = isAtCursor || !isProven] view in isUnsure || view.hasPanels || wasAsked && (view.window.map { $0.windowID != began } ?? false || isCanvas) }
        let first = wasAsked ? previewing(told, wasOpened: wasOpened, early: early, isError: false, call: call, context: context, needsPicture: needsPicture) : nil
        let view: WindowLook.View
        if wasAsked, isCanvas, nowInFront != nil, worker.observations.errand(runID: runID).seesPictures {
            // Whether it has finished drawing is seen in its picture. What is around the canvas mostly has names.
            view = WindowEyes.isBlind(worker.observations.target(runID: runID)?.bundleID) ? .undescribed(nil)
                : await WindowLook.look(observations: worker.observations, runID: runID, screenIsChanging: false)
            first?(view)
        } else {
            view = await WindowLook.look(observations: worker.observations, runID: runID, screenIsChanging: wasAsked, first: first)
        }
        return await answer(told, view, commands: wasOpened ? await Self.commands(of: await front(runID)?.processID) : "", needsPicture: needsPicture(view), early: early,
                            isError: !wasAsked && !view.isReadable, call: call, context: context)
    }

    /// The window as it is now: its picture, and its names where it has any.
    func show(isError: Bool = false, call: ToolCall, context: ToolContext) async -> ToolResult {
        let runID = context.runID, isUnnamed = isDrawn(runID) && WindowEyes.isBlind(worker.observations.target(runID: runID)?.bundleID)
        let early = !isUnnamed && worker.observations.errand(runID: runID).seesPictures ? expose(runID) : nil
        let first = previewing("", early: early, isError: isError, call: call, context: context) { _ in true }
        let view = isUnnamed ? .undescribed(first) : await WindowLook.look(observations: worker.observations, runID: runID, screenIsChanging: false, isThorough: true, first: first)
        return await answer("", view, needsPicture: true, early: early, isError: isError, call: call, context: context)
    }

    /// Everything that matters in such a window is in its picture, and listing its controls can take seconds.
    private func isDrawn(_ runID: UUID) -> Bool {
        let front = worker.observations.target(runID: runID)
        return WindowEyes.isBlind(front?.bundleID) || front?.processID.map(Keys.isInCanvas) == true
    }

    /// Where names won't do, the picture comes along, so the model needn't spend a turn asking for it.
    private func answer(
        _ told: String, _ view: WindowLook.View, commands: String = "", needsPicture: Bool = false, early: Exposure? = nil, isError: Bool, call: ToolCall, context: ToolContext
    ) async -> ToolResult {
        defer { early?.shot.cancel() }
        var told = told, view = view, seen: [ModelContentPart]?, isUnchanged = false, isError = isError
        let head = told
        var goesRound = view.isReadable && view.hasWindow && told.hasPrefix("Done: ") && worker.observations.isGoingRound(view.text, runID: context.runID)
        let used = worker.observations.errand(runID: context.runID).wholeScreen.flatMap { $0.isUsed || isError ? $0 : nil }
        if let used {
            seen = await WholeScreen.outcome(of: used, observations: worker.observations, runID: context.runID)
        } else if needsPicture || !view.isReadable, view.hasWindow, worker.observations.errand(runID: context.runID).seesPictures {
            var shot = await early?.shot.value
            // Taken while the window was still changing, or of the one before it.
            let front = EnvironmentProbe.frontmostTarget().windowID
            if let taken = shot, taken.taken < view.steadySince || taken.snapshot.window?.windowID != front {
                PerfMark.write("do.photographed_again", runID: context.runID)
                shot = nil
            }
            if shot == nil { shot = await photograph(context.runID, isFrozen: view.isFrozen) }
            if let shot {
                // Two shapes drawn look like one to the names around them.
                if view.isReadable, told.hasPrefix("Done: "), let pixels = shot.pixels, let window = shot.snapshot.window, worker.observations.isNewPicture(pixels, in: window, runID: context.runID) { goesRound = false }
                if !view.isReadable, told.hasPrefix("Done: "), let pixels = shot.pixels, let window = shot.snapshot.window, worker.observations.isGoingRound(pixels, in: window, runID: context.runID) {
                    PerfMark.write("do.going_round_picture", runID: context.runID)
                    isUnchanged = true
                    told += "The window looks exactly as it did after two earlier tries, so these steps are doing nothing here. Try something quite different.\n\n"
                }
                seen = await show(shot, runID: context.runID)
            }
        }
        // With no picture to be had, the model has to be told why.
        if seen == nil, view.text.isEmpty { view = await WindowLook.look(observations: worker.observations, runID: context.runID, screenIsChanging: false) }
        if goesRound {
            PerfMark.write("do.going_round", runID: context.runID)
            isUnchanged = true
            told += "The window is back to exactly how it was twice before, so these steps undo each other. Do the part that is left another way.\n\n"
        }
        switch worker.observations.progress(head, isError: isError, isUnchanged: isUnchanged, runID: context.runID) {
        case .fine: break
        case .stuck:
            PerfMark.write("do.stuck", runID: context.runID)
            told += "This same result has now come back three times, so this part doesn't work this way. Try a quite different one.\n\n"
        case .repeating:
            PerfMark.write("do.repeating", runID: context.runID)
            isError = true
            told += "You have now done this three times in this task, and the window looks as it did before. Some of what the user asked may already be true: check each part against the window. If every part is, tell the user it's done, without a tool. If one isn't, do only that part, another way.\n\n"
        }
        if seen != nil { PerfMark.write("do.pictured", runID: context.runID) }
        let result = Self.result(told, view, commands: commands, seen: seen, isError: isError, call: call)
        guard used == nil, let late = await lateView(after: result, view, context: context) else { return result }
        PerfMark.write("do.late_change", runID: context.runID)
        if seen != nil, let shot = await photograph(context.runID) { seen = await show(shot, runID: context.runID) }
        return Self.result(told.replacing(" \(Self.unseen)", with: ""), late, commands: commands, seen: seen, isError: isError, call: call)
    }

    /// The model takes longer to begin its answer than most windows take to finish changing. What comes up late is seen while it thinks.
    private func lateView(after result: ToolResult, _ view: WindowLook.View, context: ToolContext) async -> WindowLook.View? {
        guard let isPondering = context.isPondering, view.hasWindow, !view.isFrozen, await isPondering(result),
              let front = await front(context.runID), let watch = await Self.watch(front) else { return nil }
        while await isPondering(result), !Task.isCancelled {
            try? await Task.sleep(for: .milliseconds(15))
            guard await watch.hasChanged(least: view.isReadable ? 600 : 20_000) else { continue }
            guard view.isReadable else { return view }
            let now = await WindowLook.look(observations: worker.observations, runID: context.runID, screenIsChanging: true)
            // A clock, a meter or a progress count is always changing, and says nothing new.
            guard now.isReadable, now.text.filter({ !$0.isNumber }) != view.text.filter({ !$0.isNumber }) else { return nil }
            return now
        }
        return nil
    }

    private static func result(_ told: String, _ view: WindowLook.View, commands: String, seen: [ModelContentPart]?, isError: Bool, call: ToolCall) -> ToolResult {
        guard let seen else { return .text(call.id, told + view.text + commands, isError: isError) }
        let told = told.replacing("\(unread) check with screen.observe.", with: "\(unread) check it in the picture below.")
        return ToolResult(callID: call.id, content: [.text(told + (view.isReadable || view.isFrozen ? view.text + commands + "\n\nAlso," : "The window now:" + commands))] + seen, isError: isError && !told.isEmpty)
    }

    private static func commands(of pid: pid_t?) async -> String {
        let commands = MenuCommand.listing(await MenuCommand.entries(pid), maxBytes: 2500)
        return commands.isEmpty ? "" : "\nIts menu commands, for menu steps:\n\(commands)"
    }

    /// Passes on the answer as it stands when the window is first seen, so the model can think while Perry makes sure of it.
    private func previewing(_ told: String, wasOpened: Bool = false, early: Exposure?, isError: Bool, call: ToolCall, context: ToolContext, needsPicture: @escaping @Sendable (WindowLook.View) -> Bool) -> (@Sendable (WindowLook.View) -> Void)? {
        guard let preview = context.preview else { return nil }
        let seesPictures = worker.observations.errand(runID: context.runID).seesPictures, pid = worker.observations.target(runID: context.runID)?.processID
        return { view in
            Task {
                var seen: [ModelContentPart]?
                if seesPictures, view.hasWindow, needsPicture(view) || !view.isReadable {
                    guard let shot = await early?.first.first(where: { _ in true }) else { return }
                    seen = parts(shot, runID: context.runID)
                }
                let commands = wasOpened ? await Self.commands(of: pid) : ""
                PerfMark.write("do.previewed", runID: context.runID)
                preview(Self.result(told, view, commands: commands, seen: seen, isError: isError, call: call))
            }
        }
    }

    private func drag(_ given: Spot, context: ToolContext) async throws -> (receipt: String, changed: Bool) {
        let observations = worker.observations, runID = context.runID
        if let screen = observations.errand(runID: runID).wholeScreen, given.point != nil, given.end != nil {
            return (try await screen.run(given, worker: worker, onActuation: onActuation, context: context), true)
        }
        let (spot, placedIn) = try await spots.placed([given], context: context)
        let seen = placedIn == nil ? observations.snapshot(runID: runID) : nil
        guard let start = spot.first?.point, let end = spot.first?.end, let front = await front(runID), let target = placedIn ?? VerifiedAXSession.frontTarget(front),
              seen?.window.map({ $0.windowID == front.windowID }) ?? true, let width = placedIn?.width ?? seen?.imageSize.map({ Double($0.width) }), width > 0,
              let watch = await WindowEyes.Watch.begin(target) else {
            throw Stopped(reason: "drag needs two places in a picture of the window in front, or two names in it.", needsPicture: true)
        }
        let window = watch.camera.target
        func onScreen(_ point: CGPoint) -> CGPoint { CGPoint(x: window.x + point.x / width * window.width, y: window.y + point.y / width * window.width) }
        guard let held = Keys.flags(given.held) else { throw Stopped(reason: "a drag can't hold \(given.held.joined(separator: "+")).") }
        EnvironmentProbe.raiseFocusedWindow(front)
        await VerifiedAXSession.userLetsGo()
        let wasSent = try await worker.withWorker(runID: runID, resources: targetResources(window.bundleID)) { _ in
            try await context.checkContinuation()
            onActuation?(onScreen(start), nil)
            return await Drag.send(from: onScreen(start), to: onScreen(end), in: window, held: held) { onActuation?(onScreen(end), nil) }
        }
        observations.acted(runID: runID)
        SharedLook.forget()
        PerfMark.write("do.dragged", runID: runID)
        AppActionJournal.shared.record(AppActionEntry(appName: QuickPick.appName(window.bundleID), summary: "dragged something", change: .irreversible), run: runID)
        var changed = false
        if wasSent { changed = await watch.sawChange() }
        if !changed {
            // Files and other things that macOS itself carries follow only the real pointer.
            try await context.checkContinuation()
            changed = try await worker.withWorker(runID: runID, resources: targetResources(window.bundleID)) { _ in
                try await Drag.sendWithPointer(from: onScreen(start), to: onScreen(end), held: held)
                return await watch.sawChange(within: .milliseconds(500))
            }
            observations.acted(runID: runID)
            SharedLook.forget()
            PerfMark.write("do.dragged_with_pointer", runID: runID)
        }
        return (changed ? given.receipt : "\(given.receipt.dropLast()), and \(SpotRunner.unchanged).", changed)
    }

    private func chase(_ spot: Spot, context: ToolContext) async throws -> String {
        let observations = worker.observations, runID = context.runID
        if let screen = observations.errand(runID: runID).wholeScreen { return try await screen.run(spot, worker: worker, onActuation: onActuation, context: context) }
        guard let point = spot.point, let seen = observations.snapshot(runID: runID), !seen.isWide, let size = seen.imageSize, size.width > 0,
              let front = await front(runID), seen.window.map({ $0.windowID == front.windowID }) ?? true, let (camera, image) = await Self.camera(front, runID: runID) else {
            throw Stopped(reason: "chase needs a place in a picture of the window in front.", needsPicture: true)
        }
        let window = camera.target, scale = Double(image.width) / size.width, times = min(max(spot.amount ?? 20, 1), Chase.maxClicks)
        EnvironmentProbe.raiseFocusedWindow(front)
        var hits = 0, reason: String?
        if let chase = Chase(at: CGPoint(x: point.x * scale, y: point.y * scale), in: image) {
            (hits, reason) = try await worker.withWorker(runID: runID, resources: targetResources(window.bundleID)) { _ in
                try await chase.run(in: window, times: times, context: context) { onActuation?($0, nil) }
            }
        }
        if hits == 0 {
            // It can't be told apart from what is around it, so the place is all there is to go by.
            PerfMark.write("chase.in_place", runID: runID)
            let place = CGPoint(x: window.x + point.x / size.width * window.width, y: window.y + point.y / size.width * window.width)
            hits = try await worker.withWorker(runID: runID, resources: targetResources(window.bundleID)) { _ in
                try await spots.click(place, in: window, times: times, context: context)
            }
            reason = "It couldn't be followed, so every click went to that place."
        }
        observations.acted(runID: runID)
        SharedLook.forget()
        guard hits > 0 else { throw Stopped(reason: "this window takes no clicks right now.", needsPicture: true) }
        AppActionJournal.shared.record(AppActionEntry(appName: QuickPick.appName(window.bundleID), summary: "clicked \(hits) times", change: .irreversible), run: runID)
        return "Clicked it \(hits) \(hits == 1 ? "time" : "times")\(reason == nil ? ", wherever it was" : "")." + (reason.map { " " + $0 } ?? "")
    }

    /// Goes on as soon as the words are there.
    private func wait(_ seconds: Double, for text: String?, isLast: Bool, context: ToolContext) async throws -> String {
        let start = ContinuousClock.now, deadline = start + .seconds(min(seconds, 900)), told = Int(seconds.rounded(.up))
        var turn = 0, text = text, awaited = await emptyList(context.runID)
        // "Energy Impact" over a list with nothing in it is what its column is called, and no sign that it has loaded.
        if awaited != nil, let named = text { if await isShown(named, looksHard: false, runID: context.runID) { text = nil } else { awaited = nil } }
        while true {
            try await context.checkContinuation()
            if let list = awaited, turn % 5 == 4, await !list.hasEmptyList() {
                SharedLook.forget()
                if await emptyList(context.runID) == nil { return "The list has rows now." }
                awaited = await emptyList(context.runID)
            }
            if let text, await isShown(text, looksHard: turn % 5 == 0, runID: context.runID) { return "“\(text)” came up." }
            guard ContinuousClock.now < deadline else { break }
            if isLast, text == nil, awaited == nil, seconds >= 5, start.duration(to: .now) >= .seconds(3), hasCome(toRest: .seconds(2), since: start, runID: context.runID) {
                PerfMark.write("do.waited_enough", runID: context.runID)
                return "Waited \(Int(start.duration(to: .now) / .seconds(1))) seconds, until the window had come to rest."
            }
            turn += 1
            try await Task.sleep(for: min(.milliseconds(text == nil ? 100 : 200), ContinuousClock.now.duration(to: deadline)))
        }
        guard let text else { return "Waited \(told) \(told == 1 ? "second" : "seconds")." }
        throw Stopped(reason: "“\(text)” hasn't come up after \(told) seconds.", needsPicture: true)
    }

    /// What reads the window in front, when all it has is a list with nothing in it yet.
    private func emptyList(_ runID: UUID) async -> VerifiedAXSession? {
        guard let front = await front(runID), case .controls(let controls, let session, _, _) = await SharedLook.open(front, runID: runID),
              !controls.contains(where: { $0.role == "AXRow" }), await session.hasEmptyList() else { return nil }
        return session
    }

    /// A page that has loaded has nothing more to wait for, unless the user asked for the time itself.
    private func hasCome(toRest quiet: Duration, since start: ContinuousClock.Instant, runID: UUID) -> Bool {
        let errand = worker.observations.errand(runID: runID)
        guard errand.request.firstMatch(of: #/(?i)\b(?:wait\w*|seconds?|secs?|minutes?|mins?|timer|record\w*|play\w*)\b/#) == nil,
              let pid = worker.observations.target(runID: runID)?.processID, let drawn = WindowFeed.lastDrawn(pid), drawn > errand.actedAt ?? start else { return false }
        return drawn.duration(to: .now) >= quiet && Keys.isAnswering(pid)
    }

    private func isShown(_ text: String, looksHard: Bool, runID: UUID) async -> Bool {
        SharedLook.forget()
        guard let front = await front(runID) else { return false }
        let wanted = PreparedText.key(text)
        if PreparedText.key(front.windowTitle ?? "").contains(wanted) { return true }
        if case .controls(let controls, _, _, _) = await SharedLook.open(front, runID: runID),
           controls.contains(where: { PreparedText.key($0.label).contains(wanted) || $0.value.map { PreparedText.key($0).contains(wanted) } == true }) { return true }
        guard looksHard || WindowEyes.isBlind(front.bundleID), let (camera, image) = await Self.camera(front, runID: runID) else { return false }
        let size = CGSize(width: camera.target.width, height: camera.target.height)
        return await Task.detached { WindowEyes.readText(image, size: size).contains { PreparedText.key($0.text).contains(wanted) } }.value
    }

    private func hold(_ keys: String, _ seconds: Double, context: ToolContext) async throws -> String {
        guard let front = await front(context.runID, orApp: true), let pid = front.processID, let press = Keys.parse(keys) else { throw Stopped(reason: Self.noWindow) }
        try await worker.leaveToType(keys, in: front.bundleID, context: context)
        try await context.checkContinuation()
        guard try await Keys.hold(press, for: seconds, in: pid, mayContinue: { try await context.checkContinuation() }) else { throw Stopped(reason: Self.unpressable(keys, pid)) }
        SharedLook.forget()
        worker.observations.acted(runID: context.runID)
        AppActionJournal.shared.record(AppActionEntry(appName: QuickPick.appName(front.bundleID ?? ""), summary: "held \(keys)", change: .irreversible), run: context.runID)
        return "Held \(keys) for \(seconds.formatted()) \(seconds == 1 ? "second" : "seconds")."
    }

    private func open(_ app: String, context: ToolContext) async throws -> String {
        let launch = QuickPick.launch("open \(app)")
        let call = launch?.call ?? ToolCall(id: UUID().uuidString, name: AppTools.launchName, arguments: .object(["name": .string(app)]))
        guard let executor = AppTools().executors.first else { throw Stopped(reason: "apps can't be opened here.") }
        let result = try await executor.run(call, context: context)
        SharedLook.forget()
        guard !result.isError else { throw Stopped(reason: Self.text(result).contains(AppTools.quit) ? "\(app) \(AppTools.quit). Opening it again won't help. Tell the user." : Self.text(result).contains(AppTools.isUnknown) ? "no app called \"\(app)\" was found." : "\(app) didn't open. \(Self.text(result))") }
        return (launch?.receipt ?? "Opened \(app).") + (Self.text(result).contains(AppTools.isLate) ? " It \(AppTools.isLate)." : "")
    }

    /// Menu commands and shortcuts do one known thing. A plain key can do anything, so what it did has to be looked at.
    private static func isCommand(_ step: OnePlan.Step) -> Bool {
        switch step {
        case .menu: true
        case .key(let keys): Keys.parse(keys)?.isPlain == false
        case .open, .press, .type, .spot, .wait, .hold: false
        }
    }

    private static func isStyle(_ step: OnePlan.Step) -> Bool {
        switch step {
        case .menu(let path): !CursorText.styles.isDisjoint(with: MenuCommand.words(path.components(separatedBy: MenuCommand.separator).last ?? path))
        case .key(let keys): Keys.parse(keys)?.style != nil
        case .open, .press, .type, .spot, .wait, .hold: false
        }
    }

    private static func key(_ step: OnePlan.Step) -> Keys.Press? { if case .key(let keys) = step { Keys.parse(keys) } else { nil } }
    private static func isKeys(_ step: OnePlan.Step?) -> Bool { switch step { case .key, .type, .hold: true; default: false } }
    private static func types(_ steps: ArraySlice<OnePlan.Step>) -> Bool { steps.contains { if case .type = $0 { true } else { false } } }

    /// "Write it, then make it bold" means the words just written. With nothing selected, bold would only be for whatever is typed next.
    private func selectWritten(for command: [String], typesLater: Bool, pid: pid_t, runID: UUID) -> Bool {
        guard !typesLater, !CursorText.styles.isDisjoint(with: command), CursorText.select(worker.observations.errand(runID: runID).typed, pid) else { return false }
        PerfMark.write("do.styled_written", runID: runID)
        return true
    }

    /// Typing, pasting and deleting all take away what is selected.
    private func mayLose(_ text: String?, mayReplace: Bool, runID: UUID) throws {
        guard !mayReplace, let objection = worker.observations.errand(runID: runID).objection(toLosing: text), Leave.objects(objection, runID: runID) else { return }
        PerfMark.write("do.kept_text", runID: runID)
        throw Stopped(reason: objection, losesText: true)
    }

    static func removes(_ command: String) -> Bool {
        command.firstMatch(of: #/(?i)^(?:move to (?:the )?(?:bin|trash|wastebasket)|put .*(?:bin|trash)|empty |delete\b|erase\b|remove\b)/#) != nil
    }

    /// A menu that is a button in the window, and not in the menu bar.
    private struct InWindow: Error { let names: [String] }

    func choose(_ path: String, mayReplace: Bool = false, typesLater: Bool = false, context: ToolContext) async throws -> (receipt: String, changed: Bool) {
        let runID = context.runID, title = path.components(separatedBy: MenuCommand.separator).last ?? path
        guard let front = await front(runID, orApp: true), let pid = front.processID else { throw Stopped(reason: Self.noWindow) }
        if let last = MenuCommand.words(path.components(separatedBy: MenuCommand.separator).last ?? path).first, ["cut", "paste", "delete", "clear"].contains(last) {
            try mayLose(CursorText.selection(pid), mayReplace: mayReplace, runID: runID)
        }
        // In words, Delete only takes out letters.
        if !Self.removes(title) || CursorText.selection(pid) == nil && !mayReplace && !Errand.texts.contains(Keys.cursorRole(pid) ?? "") { try await worker.leave(toPress: title, in: front.bundleID, context: context) }
        let name = path
        let isStyling = selectWritten(for: MenuCommand.words(path.components(separatedBy: MenuCommand.separator).last ?? path), typesLater: typesLater, pid: pid, runID: runID)
        defer { if isStyling { CursorText.deselect(pid) } }
        let controls = if case .controls(let controls, _, _, _) = await SharedLook.open(front, runID: runID) { controls } else { [VerifiedControl]() }
        let before = WindowLook.names(controls), names = MenuCommand.parts(path)
        let watch = await Self.watch(front)
        let outcome = await MenuCommand.choose(path, pid: pid)
        SharedLook.forget()
        switch outcome {
        case .chosen(let title):
            PerfMark.write("do.menu", runID: runID)
            worker.observations.acted(runID: runID)
            AppActionJournal.shared.record(AppActionEntry(appName: QuickPick.appName(front.bundleID ?? ""), summary: "chose “\(title.prefix(60))”", change: .irreversible), run: runID)
            // A new document can take a second to open, and the next step would otherwise land in the old one.
            let opens = ["new", "create", "add", "open"].contains(MenuCommand.words(title).first)
            let change = await changes(front, from: before, watch: opens ? nil : watch, within: .milliseconds(opens ? 1500 : 250), runID: runID)
            return ("Chose \(name).\(change == .none ? " \(Self.unseen)" : "")", change == .named)
        case .dimmed: throw Stopped(reason: "\(name) is dimmed right now.")
        case .missing(let titles):
            if let first = names.first, SpotRunner.called(first, in: controls).contains(where: { $0.enabled && $0.role != "AXStaticText" }) { throw InWindow(names: names) }
            throw Stopped(reason: "there is no menu command \(name). There is: \(titles.joined(separator: ", ")).")
        case .busy: throw Stopped(reason: "the app isn't answering, so \(name) wasn't chosen.")
        case .refused: throw Stopped(reason: "the app didn't take \(name). Its menu bar may be out of reach while it shows a dialog.", needsPicture: true)
        }
    }

    /// Why there is nothing to work in. Only a password manager and macOS's own questions are out of reach for good.
    static var noWindow: String {
        let front = EnvironmentProbe.frontmostTarget(), app = QuickPick.appName(front.bundleID ?? "")
        if let bundleID = front.bundleID, TrustGuard().isAppBlocked(bundleID) { return "\(app) is in front, and only the user may use it. Open another app, or tell them what they have to do there." }
        guard front.windowID != nil else { return "no window is open in front." }
        return "the user was asked, and didn't want Perry to look at this \(app) window. Work in another one, or tell them what is left."
    }

    private static func unpressable(_ keys: String, _ pid: pid_t) -> String {
        if Keys.isInPassword(pid) { return "the cursor is in a password box, and only the user may type there. Ask them to, or go on elsewhere." }
        return NSWorkspace.shared.frontmostApplication?.processIdentifier == pid ? "there is no key called \(keys)." : "another app came in front before \(keys) was pressed."
    }

    private static let unread = "Perry can't read it back here, so"

    /// Only names are compared, so this can't say that nothing happened.
    private static let unseen = "(No name changed, as with colour, style, selection or zoom.)"

    private enum Change { case named, seen, none }

    /// `watch` ends the waiting as soon as the window looks different, but only a changed name counts as proof.
    private func changes(_ front: ScreenTargetHint, from before: [String], watch: WindowEyes.Watch?, within limit: Duration, runID: UUID) async -> Change {
        let deadline = ContinuousClock.now.advanced(by: limit)
        while ContinuousClock.now < deadline, !Task.isCancelled {
            let isSeen = await watch?.hasChanged() == true
            if let now = await self.front(runID), now.windowID != front.windowID || now.windowTitle != front.windowTitle { return .named }
            if await names(front, runID: runID) != before { return .named }
            if isSeen {
                PerfMark.write("do.seen", runID: runID)
                return .seen
            }
            try? await Task.sleep(for: .milliseconds(15))
        }
        return .none
    }

    /// Only while a feed runs. Taking pictures one by one would cost more than it saves.
    private static func watch(_ front: ScreenTargetHint) async -> WindowEyes.Watch? {
        guard let window = VerifiedAXSession.frontTarget(front), WindowFeed.live(for: window) != nil else { return nil }
        return await WindowEyes.Watch.begin(window)
    }

    /// Between plain keys there is nothing to look at, so a run of them goes out at typing speed and only the last is checked.
    private func press(_ keys: String, mayReplace: Bool, typesLater: Bool, isMidRun: Bool, isInCanvas: Bool, context: ToolContext) async throws -> (receipt: String, changed: Bool) {
        let runID = context.runID
        guard let front = await front(runID, orApp: true), let pid = front.processID else { throw Stopped(reason: Self.noWindow) }
        try await worker.leaveToType(keys, in: front.bundleID, context: context)
        let parsed = Keys.parse(keys)
        let selected = CursorText.selection(pid)
        if parsed?.erases == true { try mayLose(selected, mayReplace: mayReplace, runID: runID) }
        if parsed?.removes == true, selected == nil, !mayReplace, !typesLater, let objection = worker.observations.errand(runID: runID).objection(toRemovingIn: Keys.cursorRole(pid)), Leave.objects(objection, runID: runID) {
            PerfMark.write("do.kept_selection", runID: runID)
            throw Stopped(reason: objection)
        }
        let isStyling = selectWritten(for: parsed?.style.map { [$0] } ?? [], typesLater: typesLater, pid: pid, runID: runID)
        defer { if isStyling { CursorText.deselect(pid) } }
        // A drawing or a sheet has no names that a key would change, and an app busy with one can take seconds to give them.
        let isCanvas = isInCanvas || WindowEyes.isBlind(front.bundleID) || Keys.isInCanvas(pid)
        let before = isMidRun || isCanvas ? [] : await names(front, runID: runID)
        let watch = isMidRun ? nil : await Self.watch(front)
        // The Dock, its menus and the overview of all windows have the keys without being the app in front.
        var screen = worker.observations.errand(runID: runID).wholeScreen
        guard let parsed, Keys.send(parsed, to: pid, isAnywhere: screen != nil) else { throw Stopped(reason: Self.unpressable(keys, pid)) }
        screen?.isUsed = true
        if let screen { worker.observations.saw(screen, runID: runID) }
        SharedLook.forget()
        PerfMark.write("do.key", runID: runID)
        worker.observations.acted(runID: runID)
        AppActionJournal.shared.record(AppActionEntry(appName: QuickPick.appName(front.bundleID ?? ""), summary: "pressed \(keys)", change: .irreversible), run: runID)
        guard !isMidRun else {
            try await Task.sleep(for: .milliseconds(30))
            return ("Pressed \(keys).", true)
        }
        guard !isCanvas else {
            // A canvas shows what a key did as soon as it is done.
            var isSeen = false
            if let watch { isSeen = await watch.sawChange(within: .milliseconds(60)) } else { try await Task.sleep(for: .milliseconds(60)) }
            return ("Pressed \(keys).\(isSeen ? "" : " \(Self.unseen)")", false)
        }
        let change = await changes(front, from: before, watch: watch, within: .milliseconds(250), runID: runID)
        return ("Pressed \(keys).\(change == .none ? " \(Self.unseen)" : "")", change == .named)
    }

    /// Nil when the cursor isn't in a document.
    func write(_ text: String, mayReplace: Bool = false, isInField: Bool = false, context: ToolContext) async throws -> String? {
        guard let front = await front(context.runID), isInField || CursorText.document(front.processID) != nil, let window = VerifiedAXSession.frontTarget(front) else { return nil }
        try mayLose(CursorText.selection(front.processID), mayReplace: mayReplace, runID: context.runID)
        try await context.checkContinuation()
        do {
            let isListed = !isInField && text.contains("\n") && CursorText.isInList(front.processID)
            guard try await isListed ? CursorText.typeLines(text, into: window, runID: context.runID) : CursorText.type(text, into: window, runID: context.runID) else { return nil }
        } catch let error as ScreenError {
            throw Stopped(reason: "the words may not all have gone in. \(error.localizedDescription)")
        }
        PerfMark.write("do.wrote", runID: context.runID)
        worker.observations.wrote(text, runID: context.runID)
        return CursorText.receipt(text)
    }

    /// Types a long text while the model is still writing it, a few words at a time. Nil when nothing was typed, because the cursor isn't
    /// in a document Perry can read back.
    private func writeAlong(_ feed: inout StepFeed, mayReplace: Bool, context: ToolContext) async throws -> (receipt: String, isShown: Bool)? {
        let runID = context.runID, deadline = ContinuousClock.now + WindowLook.settleLimit
        while CursorText.document(await front(runID)?.processID) == nil {
            guard ContinuousClock.now < deadline, feed.isOpen, feed.steps.isEmpty else { return nil }
            try await Task.sleep(for: .milliseconds(30))
            try feed.refresh()
        }
        guard let pid = await front(runID)?.processID else { return nil }
        try mayLose(CursorText.selection(pid), mayReplace: mayReplace, runID: runID)
        let undo = AppUndoCapture([.init(action: .type("", into: nil))], pid: pid)
        var typed = "", isWhole = false, cursor: CursorText.Cursor?
        do {
            while !isWhole {
                try feed.refresh()
                var text = feed.writing.map(StepFeed.wholeWords)
                if case .type(let whole)? = feed.steps.first { (text, isWhole) = (whole, true) }
                guard let text, text.count > typed.count else {
                    guard feed.isOpen, !isWhole else { break }
                    try await feed.wait()
                    continue
                }
                guard text.hasPrefix(typed) else { throw Stopped(reason: "the words may not all have gone in.", hasActed: true) }
                try await context.checkContinuation()
                if let cursor {
                    try await cursor.write(String(text.dropFirst(typed.count)))
                    typed = text
                    continue
                }
                // The first words prove that this is a place that takes them. Editors swap quotes and dashes for better ones, which would look like a failure.
                let plain = StepFeed.wholeWords(String(text.prefix { !"'\"-.\n".contains($0) })), first = plain.isEmpty ? text : plain
                guard let front = await front(runID), front.processID == pid, let window = VerifiedAXSession.frontTarget(front),
                      try await NativeDocumentInput.insert(first, into: window) else { return nil }
                PerfMark.write("do.wrote_first", runID: runID)
                typed = first
                isWhole = isWhole && first.count == text.count
                guard let found = CursorText.Cursor(pid) else { throw ScreenError.targetMismatch }
                cursor = found
            }
        } catch {
            undo.record(runID: runID, succeeded: false)
            SharedLook.forget()
            if !typed.isEmpty { worker.observations.wrote(typed, runID: runID) }
            guard let error = error as? ScreenError else { throw error }
            throw Stopped(reason: "it typed as far as “\(typed.suffix(60))”, and the words after that may not have gone in. \(error.localizedDescription)", hasActed: true)
        }
        undo.record(runID: runID, succeeded: true)
        SharedLook.forget()
        PerfMark.write("do.wrote_along", runID: runID)
        worker.observations.wrote(typed, runID: runID)
        if isWhole { feed.removeFirst() }
        let isShown = cursor?.shows(typed) != false
        return (CursorText.receipt(typed) + (isShown ? "" : " \(Self.unread) check with screen.observe."), isShown)
    }

    /// Some editors draw their own text and never say what it is. The words go in as keys, and the picture has to show the rest.
    private func typeUnchecked(_ text: String, isAtCursor: Bool, insists: Bool = false, context: ToolContext) async throws -> String? {
        guard let front = await front(context.runID), let pid = front.processID, let bundleID = front.bundleID else { return nil }
        try await context.checkContinuation()
        let isAimed = isAtCursor || (Keys.cursorRole(pid).map(Keys.vague.contains) == true && worker.observations.errand(runID: context.runID).hasPlacedCursor)
        guard try await Keys.type(text, to: pid, bundleID: bundleID, isAimed: isAimed, isInField: insists) else {
            PerfMark.write("do.no_cursor.\(Keys.cursorRole(pid) ?? "none")", runID: context.runID)
            return nil
        }
        SharedLook.forget()
        PerfMark.write("do.typed_unchecked", runID: context.runID)
        worker.observations.wrote(text, runID: context.runID)
        AppActionJournal.shared.record(AppActionEntry(appName: QuickPick.appName(bundleID), summary: "typed “\(text.prefix(60))”", change: .irreversible), run: context.runID)
        return "\(CursorText.receipt(text)) \(Self.unread) check with screen.observe."
    }

    /// Words Perry can only check by reading them off the window.
    private struct Written {
        let text: String
        let writing: WindowEyes.Writing

        init(text: String, in writing: WindowEyes.Writing) { (self.text, self.writing) = (text, writing) }

        func isShown() async -> Bool { await writing.shows(text) }
    }

    /// Being on the page isn't enough when the user said where on it.
    static func namesPlace(_ request: String) -> Bool {
        request.firstMatch(of: #/(?i)\b(?:cells?|columns?|rows?|corner|bottom|below|under|beside|next to|after the|before the|[a-z]\d{1,3})\b/#) != nil
    }

    /// `isAtCursor` when the model has already put the cursor where the words go, so there is no box to look for by name.
    private func act(_ steps: [OnePlan.Step], screenIsChanging: Bool, isAtCursor: Bool = false, since window: Int64? = nil, from place: CursorText.Place? = nil, after last: OnePlan.Step? = nil, mayReplace: Bool, readsBack: Bool, context: ToolContext) async throws -> (receipt: String, count: Int, isChecked: Bool, writing: Written?) {
        let runID = context.runID, pressedIn = window, clock = ContinuousClock(), goal = Self.goal(steps), busyUntil = clock.now + Keys.patience(worker.observations.target(runID: runID)?.processID, WindowLook.busyLimit)
        var started = clock.now, writing: Task<WindowEyes.Writing?, Never>?
        // What the last call did can still be on its way when this one begins.
        let mayStillCome = screenIsChanging || worker.observations.errand(runID: runID).actedAt.map { clock.now - $0 < WindowLook.settleLimit } == true
        func isDrawing(_ front: ScreenTargetHint) -> Bool { front.processID.flatMap(WindowFeed.lastDrawn).map { clock.now - $0 < .milliseconds(200) } == true }
        func photograph(_ front: ScreenTargetHint) -> Task<WindowEyes.Writing?, Never>? {
            guard readsBack else { return nil }
            return Task {
                await Self.camera(front, runID: runID).map { WindowEyes.Writing(camera: $0, before: $1) }
            }
        }
        var readableSince: ContinuousClock.Instant?, canvas: (window: Int64?, since: ContinuousClock.Instant)?, isText = false, isDimmed = false, namesakes = 0
        /// Pressed where it is instead of through its app, as a person would.
        func pressInPlace(_ name: String) async throws -> (receipt: String, count: Int, isChecked: Bool, writing: Written?) {
            try await worker.leave(toPress: SpotRunner.numbered(name)?.name ?? name, in: worker.observations.target(runID: runID)?.bundleID, context: context)
            SharedLook.forget()
            let done = try await spots.run([Spot(clicking: name)], isFresh: false, context: context)
            PerfMark.write("do.pressed_in_place", runID: runID)
            return ("Clicked \(name).\(done.last?.contains(SpotRunner.unchanged) == true ? " \(Self.unseen)" : "")", 1, false, nil)
        }
        while true {
            try Task.checkCancellation()
            guard let front = await front(runID, within: WindowLook.settleLimit) else { throw Stopped(reason: Self.noWindow, isWithoutWindow: true) }
            if case .type(let text) = steps[0], NativeDocumentInput.terminals.contains(front.bundleID ?? "") {
                try await worker.leaveToType(text, in: front.bundleID, context: context)
                if let receipt = try await typeUnchecked(text, isAtCursor: true, context: context) { return (receipt, 1, false, nil) }
            }
            if case .type(let text) = steps[0], let receipt = try await write(text, mayReplace: mayReplace, context: context) { return (receipt, 1, true, nil) }
            if case .type(let text) = steps[0], isAtCursor, let pid = front.processID, Keys.isInList(pid), let receipt = try await typeUnchecked(text, isAtCursor: true, context: context) { return (receipt, 1, false, nil) }
            if case .type(let text) = steps[0], CursorText.floating(front.processID) != nil, let receipt = try await write(text, isInField: true, context: context) { return (receipt, 1, true, nil) }
            // The last step put the cursor in a box for the words, as Find and Go to Folder do.
            if case .type(let text) = steps[0], screenIsChanging, place?.hasLeft(forBoxIn: front.processID) == true, let receipt = try await write(text, isInField: true, context: context) { return (receipt, 1, true, nil) }
            // A sheet or a page that has just opened with the cursor in it. Reading its names first can take seconds and says nothing about the cursor.
            let isNewCanvas = if !isAtCursor, screenIsChanging, case .type = steps[0], front.windowID != window, let pid = front.processID { Keys.isInCanvas(pid) } else { false }
            if !isAtCursor, !isNewCanvas, case .controls(let controls, let session, let window, _) = await SharedLook.open(front, runID: runID) {
                readableSince = readableSince ?? clock.now
                if case .press(let name) = steps[0], let slid = try await slide(name, steps.dropFirst().first, among: controls, session: session, window: window, context: context) { return slid }
                let batch = OnePlan.batch(steps, goal: goal, in: controls)
                if case .press(let name) = steps[0] {
                    let called = SpotRunner.called(name, in: controls), reachable = called.filter { $0.enabled && $0.role != "AXStaticText" }
                    namesakes = reachable.count
                    isText = called.count == 1 && called[0].role == "AXStaticText"
                    isDimmed = reachable.isEmpty && called.contains { !$0.enabled }
                    // Pressing its button again would close it. A pop-up goes by what is chosen in it, so one of its choices has the same name.
                    let choices = controls.filter { $0.role == "AXMenuItem" }, buttons = reachable.filter { ["AXPopUpButton", "AXMenuButton"].contains($0.role) }
                    if !choices.isEmpty, buttons.count == 1, worker.observations.errand(runID: runID).done.last == "Clicked \(buttons[0].label).", reachable.allSatisfy({ $0.role == "AXMenuItem" || $0.id == buttons[0].id }) {
                        let next: String? = if case .press(let name)? = steps.dropFirst().first { name } else { nil }
                        if reachable.count == 1 || next.map({ !SpotRunner.called($0, in: choices).isEmpty }) == true {
                            PerfMark.write("do.menu_is_open", runID: runID)
                            return ("The \(name) menu is open.", 1, true, nil)
                        }
                    }
                    if batch == nil, reachable.count == 1 { return try await pressInPlace(name) }
                }
                // What was pressed can be opening a window of its own for the words, while the old one still offers its search box.
                if batch?.isGuess == true, case .press(let name)? = last, front.windowID == pressedIn, !CursorText.isInField(front.processID) {
                    if clock.now - started < WindowLook.settleLimit {
                        SharedLook.forget()
                        try await Task.sleep(for: .milliseconds(30))
                        continue
                    }
                    if Leave.objects("no box after \(name)", runID: runID) {
                        PerfMark.write("do.no_box_yet", runID: runID)
                        throw Stopped(reason: "\(name) has put the cursor in no box, and what it opens may still be on its way. If the words belong in a box that is here already, name it: type <text> into <box>.", needsPicture: true)
                    }
                }
                if let batch {
                    // A panel hasn't the focus, so a Return after the words would land in the window behind it.
                    if let text = batch.typed, let field = batch.fields.first, batch.count == 2, let box = controls.first(where: { $0.label == field && VerifiedPlan.isField($0.role) }), await session.panels().contains(where: { $0.controls.contains(box.id) }) {
                        guard let typed = try await typeByHand(text, into: field, at: box.frame, pressing: pressInPlace, context: context) else { throw Stopped(reason: "\(field) took no words.", needsPicture: true) }
                        return (typed, batch.count, false, nil)
                    }
                    guard let values = batch.fields.isEmpty ? [:] : await values(batch.fields, session: session) else {
                        guard clock.now - started < WindowLook.settleLimit else { return try await pressInPlace(steps[0].name) }
                        SharedLook.forget()
                        try await Task.sleep(for: .milliseconds(30))
                        continue
                    }
                    if let wanted = batch.typed, batch.fields.contains(where: { values[$0] == wanted }) { return (batch.receipt, batch.count, true, nil) }
                    for field in controls where field.role == "AXTextArea" && batch.fields.contains(field.label) { try mayLose(values[field.label], mayReplace: mayReplace, runID: runID) }
                    let call = ToolCall(id: UUID().uuidString, name: VerifiedPlanTool.name, arguments: .object(["steps": .array(batch.wire)]))
                    let preparation = VerifiedAXSession.LocalPreparation(window: window, session: session, callID: call.id, values: values)
                    SharedLook.forget()
                    worker.observations.prepare(preparation, runID: runID)
                    let result: ToolResult, before = batch.count < steps.count ? await WindowEyes.Watch.begin(window) : nil
                    do { result = try await VerifiedPlanTool(worker: worker, trustsPicture: batch.count == steps.count).run(call, context: context) } catch let error as VerifiedPlanError {
                        // An app that is opening something can miss a question or move a box about, and nothing was sent.
                        if [.actionFailed, .valueMismatch, .readFailed, .labelMissing].contains(error.reason), error.verified == 0, !error.possibleSideEffect, clock.now - started < WindowLook.settleLimit {
                            PerfMark.write("do.again", runID: runID)
                            SharedLook.forget()
                            try await Task.sleep(for: .milliseconds(30))
                            continue
                        }
                        if error.reason != .nothingChanged, !error.possibleSideEffect, error.verified > 0, error.verified < batch.count, batch.found.count == batch.count, batch.wire.count == batch.count {
                            return (batch.found.prefix(error.verified).compactMap { if case .press(let name) = $0 { "Clicked \(name)." } else { nil } }.joined(separator: " "), error.verified, true, nil)
                        }
                        if let text = batch.typed, let field = batch.fields.first, error.reason != .nothingChanged, error.verified == 0, let box = controls.first(where: { $0.label == field }),
                           let typed = try await typeByHand(text, into: field, at: box.frame, pressing: pressInPlace, context: context) { return (typed, batch.count, false, nil) }
                        if error.reason != .nothingChanged, error.verified == 0, !error.possibleSideEffect, case .press(let name) = steps[0] { return try await pressInPlace(name) }
                        guard error.reason == .nothingChanged, let index = error.step, index < batch.count, batch.found.count == batch.wire.count, batch.wire.count == batch.count else {
                            throw Stopped(reason: "\(batch.receipt) \(error.description)", hasActed: true)
                        }
                        // A map or a drawing changes without any name changing, and an option can be on already. What does neither may still be on
                        // its way, and the next steps would land in the wrong window.
                        let receipt = batch.found.prefix(index + 1).compactMap { if case .press(let name) = $0 { "Clicked \(name)." } else { nil } }.joined(separator: " ") + " \(Self.unseen)"
                        let isChoice = batch.wire[index].arrayValue?.last?.stringValue.map { ["AXRadioButton", "AXCheckBox", "AXRow", "AXPopUpButton", "AXCell", "AXMenuItem"].contains($0) } == true
                        var goesOn = steps.count == index + 1 || steps[index + 1] == steps[index] || isChoice
                        if !goesOn, case .wait = steps[index + 1] { goesOn = true }
                        // What comes next is in this window already, so nothing had to open for it.
                        let isHere = if !goesOn, case .press(let next) = steps[index + 1] { SpotRunner.called(next, in: controls).contains { $0.enabled && $0.role != kAXStaticTextRole } } else { false }
                        // An app can take a second to begin on it.
                        let limit = isHere ? clock.now + .milliseconds(300) : started + WindowLook.settleLimit
                        while !goesOn, clock.now < limit {
                            goesOn = await before?.hasChanged() == true || EnvironmentProbe.frontmostTarget().windowID != front.windowID
                            if !goesOn { try await Task.sleep(for: .milliseconds(30)) }
                        }
                        guard goesOn || isHere else { throw Stopped(reason: "\(receipt) The steps after that were not done.", needsPicture: true, hasActed: true) }
                        return (receipt, index + 1, false, nil)
                    }
                    guard !result.isError else { throw Stopped(reason: Self.text(result)) }
                    return (batch.receipt, batch.count, true, nil)
                }
            }
            // The click before this one has been seen to land, and the keys queue up behind anything it started.
            var isCanvasReady = false
            if isAtCursor || isNewCanvas, case .type = steps[0], let pid = front.processID, Keys.isInCanvas(pid) || WindowEyes.isBlind(front.bundleID) {
                if canvas?.window != front.windowID || canvas == nil { (canvas, writing) = ((front.windowID, clock.now), photograph(front)) }
                isCanvasReady = front.windowID == window || canvas.map { clock.now - $0.since >= Self.canvasLimit } ?? false
            } else { canvas = nil }
            guard !isCanvasReady, mayStillCome, clock.now - started < (isAtCursor ? Self.cursorLimit : WindowLook.settleLimit), readableSince.map({ clock.now - $0 < Self.nameLimit || isDrawing(front) }) ?? true else {
                if !isCanvasReady, clock.now < busyUntil, let pid = front.processID, !Keys.isAnswering(pid), !Keys.worksInSilence(pid, since: worker.observations.errand(runID: runID).actedAt, in: front.bundleID) {
                    PerfMark.write("do.app_busy", runID: runID)
                    (started, readableSince) = (clock.now, nil)
                    try await Task.sleep(for: .milliseconds(50))
                    continue
                }
                if case .type(let text) = steps[0], CursorText.isInField(front.processID), let receipt = try await write(text, isInField: true, context: context) { return (receipt, 1, true, nil) }
                if case .type(let text) = steps[0] {
                    var before = await (writing ?? photograph(front))?.value
                    // Taken while the window was still growing.
                    if let taken = before, !taken.camera.isCurrent { before = await photograph(front)?.value }
                    if let receipt = try await typeUnchecked(text, isAtCursor: isAtCursor, context: context) { return (receipt, 1, false, before.map { Written(text: text, in: $0) }) }
                }
                // Many sidebars and pages say that what can be clicked in them is plain text.
                if isText, case .press(let name) = steps[0] {
                    return try await pressInPlace(name)
                }
                if namesakes > 1, case .press(let name) = steps[0] { throw Stopped(reason: "\(namesakes) things here are called \(name). Say which, counted from the top, as in press \(name) #2, or click it in the picture.", needsPicture: true) }
                if isDimmed { throw Stopped(reason: "\(Self.goal([steps[0]]).dropFirst(6)) is there, and dimmed right now. Something else has to be done or chosen first.", needsPicture: true) }
                if case .press(let name) = steps[0], let path = MenuCommand.called(name, in: await MenuCommand.entries(front.processID)) {
                    let (receipt, changed) = try await choose(path, mayReplace: mayReplace, context: context)
                    PerfMark.write("do.pressed_in_menu_bar", runID: runID)
                    return (receipt, 1, changed, nil)
                }
                if case .press(let name) = steps[0], name.count > 1, Keys.parse(name) != nil {
                    let (receipt, changed) = try await press(name, mayReplace: mayReplace, typesLater: Self.types(steps.dropFirst()), isMidRun: false, isInCanvas: false, context: context)
                    return (receipt, 1, changed, nil)
                }
                if case .press(let name) = steps[0], let window = VerifiedAXSession.frontTarget(front), await SpotRunner.written(name, in: window) != nil { return try await pressInPlace(name) }
                if case .type(let text) = steps[0], let pid = front.processID {
                    guard !Keys.isInPassword(pid) else { throw Stopped(reason: Self.unpressable("", pid)) }
                    if isAtCursor || !Leave.objects("no cursor \(front.windowID ?? 0)", runID: runID), let receipt = try await typeUnchecked(text, isAtCursor: true, insists: true, context: context) { return (receipt, 1, false, nil) }
                }
                throw Stopped(reason: readableSince == nil && !isAtCursor ? "Perry can't read this window by name." : Self.missing(steps[0]), needsPicture: true)
            }
            SharedLook.forget()
            try await Task.sleep(for: .milliseconds(30))
        }
    }

    /// Some boxes drop what they are given at once, and keep what is typed into them.
    private func typeByHand(_ text: String, into field: String, at box: CGRect, pressing press: (String) async throws -> (receipt: String, count: Int, isChecked: Bool, writing: Written?), context: ToolContext) async throws -> String? {
        _ = try await press(field)
        guard let pid = await front(context.runID)?.processID else { return nil }
        if try await !CursorText.arrives(in: box, pid) {
            // A panel can answer that it took the click and leave the cursor in the document behind it.
            PerfMark.write("do.real_click_for_cursor", runID: context.runID)
            try await context.checkContinuation()
            try await RealPointer.click(at: CGPoint(x: box.midX, y: box.midY), times: 1)
            guard try await CursorText.arrives(in: box, pid) else { return nil }
        }
        if let all = Keys.parse("cmd+a") { _ = Keys.send(all, to: pid) }
        guard let receipt = try await typeUnchecked(text, isAtCursor: true, insists: true, context: context) else { return nil }
        PerfMark.write("do.typed_by_hand", runID: context.runID)
        return "Clicked \(field). \(receipt)"
    }

    /// Nil when the name isn't a slider's.
    private func slide(_ name: String, _ next: OnePlan.Step?, among controls: [VerifiedControl], session: VerifiedAXSession, window: ScreenWindowTarget, context: ToolContext) async throws -> (receipt: String, count: Int, isChecked: Bool, writing: Written?)? {
        let called = controls.filter { PreparedText.key($0.label) == PreparedText.key(name) }, sliders = called.filter { VerifiedAXSession.sliderRoles.contains($0.role) }
        guard let slider = sliders.first, called.allSatisfy({ $0.role == "AXStaticText" || $0.id == slider.id }), let range = await session.range(of: slider.id) else { return nil }
        guard case .type(let text)? = next, let wanted = Double(text.trimmingCharacters(in: .whitespaces.union(["%"]))) else {
            throw Stopped(reason: "\(name) is a slider at \(range). To move it: type <number> into \(name).")
        }
        guard slider.enabled else { throw Stopped(reason: "\(name) can't be moved right now.") }
        guard wanted >= range.least ?? wanted, wanted <= range.most ?? wanted else { throw Stopped(reason: "\(name) is at \(range), so \(text) is out of its reach.") }
        let runID = context.runID
        let now = try await worker.withWorker(runID: runID, resources: targetResources(window.bundleID)) { _ in
            try await context.checkContinuation()
            onActuation?(CGPoint(x: slider.frame.midX, y: slider.frame.midY), slider.label)
            return try await session.slide(slider.id, to: wanted) { worker.observations.acted(runID: runID) }
        }
        SharedLook.forget()
        PerfMark.write("do.slid", runID: runID)
        guard let now else { throw Stopped(reason: "\(name) went away.") }
        AppActionJournal.shared.record(AppActionEntry(appName: QuickPick.appName(window.bundleID), summary: "set \(slider.label)", change: .irreversible), run: runID)
        guard now.value != range.value || now.value == wanted else { throw Stopped(reason: "\(name) did not move. It is still at \(range).", needsPicture: true, hasActed: true) }
        return ("Set \(name) to \(VerifiedAXSession.Range.told(now.value))\(now.value == wanted ? "" : ", the nearest it takes").", 2, true, nil)
    }

    private static let nameLimit: Duration = .milliseconds(400), cursorLimit: Duration = .milliseconds(700), canvasLimit: Duration = .milliseconds(150)

    private static func text(_ result: ToolResult) -> String {
        result.content.compactMap { if case .text(let text) = $0 { text } else { nil } }.joined(separator: " ")
    }

    // MARK: Looking

    /// An app with no window open still takes menus and keys.
    private func front(_ runID: UUID, within limit: Duration = .zero, orApp: Bool = false) async -> ScreenTargetHint? {
        await WindowLook.front(worker.observations, runID, within: limit, orApp: orApp)
    }

    private func names(_ front: ScreenTargetHint, runID: UUID) async -> [String] {
        guard case .controls(let controls, _, _, _) = await VerifiedAXSession.open(front, runID: runID, budget: QuickPick.readLimit) else { return [] }
        return WindowLook.names(controls)
    }

    private func values(_ labels: Set<String>, session: VerifiedAXSession) async -> [String: String]? {
        guard let read = try? await session.read(valueLabels: labels, budget: QuickPick.readLimit) else { return nil }
        return Dictionary(read.filter { VerifiedPlan.isField($0.role) && labels.contains($0.label) }.map { ($0.label, $0.value ?? "") }) { first, _ in first }
    }
}
