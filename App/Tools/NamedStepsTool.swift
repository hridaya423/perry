import AppKit
import Foundation
import os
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

    private static func description(inWords: Bool) -> String {
        let more = "also doubleclick, tripleclick, rightclick, hover, and shift click or cmd click to select more"
        let click = inWords
            ? "click the <what you see and where, as in click the red square at the bottom left> (only for what has no name: Perry looks for it in the window as it is then, so never work out numbers for it; \(more))"
            : "click <x>,<y> <what is there, in a word or two> (a place in the latest picture, only for what has no name; \(more))"
        let drag = inWords
            ? "drag the <what you see> to the <what you see> (or by name as in drag Notes.txt to Archive, or <x>,<y> to <x>,<y> from 0 to 1000 across and down the latest picture where there is nothing to see yet, as on an empty canvas: moves, resizes, draws or selects what is between; also shift drag)"
            : "drag <x>,<y> to <x>,<y> (in the latest picture, or by name as in drag Notes.txt to Archive: moves, resizes, draws or selects what is between; also shift drag)"
        let chase = inWords ? "chase the <what you see> 30 times" : "chase <x>,<y> <what it is>, 30 times"
        return """
        Give one ordered plan across foreground apps and pages. Follow the user's final intent, including corrections. \
        Each step uses the window in front at that point. Use names on future screens and wait for distinctive text where needed. \
        Opening an app can restore existing work. For new work, create a fresh document before writing. \
        Stop before any decision that needs unseen information. Steps:
        open <app, site, web address or path>. For one document named by the user, open <filename> in <app> or open its folder in <app> works in this same call. A name must identify one file.
        press <name of a button, tab, checkbox, link or list row, or of a column to sort by it; for a menu button or pop-up, press it, then press the choice, in the same call; \
        Name #2 is the second one with that name, from the top>
        write <text> (goes where the cursor is, which in a new document, note, sheet or graph is already the right place, so don't click first; it may have several lines. \
        In a spreadsheet click the first cell, then write the whole table at once, formulas too: a tab goes to the next cell, a new line to the next row)
        type <text> into <field name> (replaces what is there; a search or address field also runs it; into a slider, type a number; into a date box, all of it at once, as in 1 January 2027, 10:45)
        keep selected text, then paste kept text (two steps in one call, with other steps between them to focus the destination. For plain text, prefer these to cmd+c and cmd+v. No clipboard change.)
        menu <menu> > <command>
        key <Return, Tab, F3, a shortcut such as cmd+b, or a plain key such as g or numpad 7 where the app takes keys as commands; key down 3 times repeats it, hold w 2 seconds keeps it down>
        \(click)
        \(drag)
        scroll down 5 (also at a place or in a named list)
        wait for <text>, 20 seconds (goes on as soon as that text is in the window; wait 2 just waits)
        find file <words of its name, or its kind> in <folder> (says at once where it is, as in find file budget pdf in Downloads; then open <its path>. Quicker than looking through Finder. Without a folder it looks everywhere, and without words it lists the newest)
        copy file <path> to <path>, move file <path> to <path>, make folder <path>, bin file <path> (at once and exact, so always use these and not Finder. A file in the open Finder window needs no more than its name. Move also renames, * stands for any name as in move file ~/Downloads/*.pdf to ~/Bills, and a folder that isn't there yet is made)
        attach file <path> (puts a picture or file in where the cursor is, in a document, an email or a message. Never drag one there from Finder)
        work out <sum, or dates as in 14 March 1990 + 10000 days or days until 1 May 2027> (exact, where a long sum or a date done in your head goes wrong; written as {=today + 6 weeks} inside any other step, the answer goes there at once)
        \(chase) (clicks that thing, then again at once wherever it turns up next, as in a reaction game)
        press and click take 10 times at the end as well. Before sending, paying or deleting what the user didn't ask for, Perry asks them itself, so give the step. Reject or close a cookie notice; accepting is for the user.
        No steps reads the window. Stops at the first step it can't do and says what is there instead. If the steps finish \
        everything the user asked, put a word or two for them in say ("Done.", "Renamed.", or just the answer) and the task ends: say what is done, never what comes \
        next. say is "" if any part of the request is left, or if they asked something you haven't read yet.
        """
    }

    static let schema = ToolSpec(
        name: Self.name,
        description: description(inWords: false),
        descriptionInWords: description(inWords: true),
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
        /// The model was warned twice that it is getting nowhere.
        var isStuck = false
    }

    private var spots: SpotRunner { SpotRunner(worker: worker, onActuation: onActuation) }

    func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
        if call.id.hasPrefix(Self.documentPrefix) {
            guard !context.unattended, context.draft == nil,
                  let feed = worker.observations.takeDocumentWrite(call, runID: context.runID) else {
                return .text(call.id, "The document write is unavailable.", isError: true)
            }
            return try await run(feed, context: context)
        }
        if let draft = context.draft, !context.unattended { return try await run(StepFeed(call: call, draft: draft), context: context) }
        var steps: [OnePlan.Step] = []
        for text in call.arguments["steps"]?.arrayValue?.compactMap(\.stringValue) ?? [] {
            guard let step = Self.parse(text) else { return .text(call.id, "ui.do: \(Self.unreadable(text)) Nothing was done.", isError: true) }
            steps += step
        }
        if context.unattended {
            steps = steps.map { if case .spot(let spot) = $0 { StepFeed.named(spot) } else { $0 } }
            return try await StepsBehind(worker: worker).run(steps, call: call, context: context)
        }
        return try await run(StepFeed(steps, call: call), context: context)
    }

    func run(_ given: StepFeed, context: ToolContext, screenIsChanging wasChanging: Bool = false) async throws -> ToolResult {
        var feed = given, isAtCursor = false
        feed.looksUp = worker.observations.errand(runID: context.runID).aim != nil
        feed.request = worker.observations.errand(runID: context.runID).request
        if SightProvider.made(given.call) { _ = Leave.objects(SpotRunner.blind, runID: context.runID) }
        let call = given.call, runID = context.runID, wasAsked = feed.isOpen || !feed.steps.isEmpty
        var mayReplace = feed.call.arguments["replaces"]?.boolValue == true, wasOpened = false, last: OnePlan.Step?
        var receipts: [String] = [], isProven = true, screenIsChanging = wasChanging, watch: WindowEyes.Watch?
        let target = EnvironmentProbe.frontmostTarget(), began = target.windowID
        if wasAsked { EnvironmentProbe.raiseFocusedWindow(target) }
        worker.observations.began(with: { WindowList.copy([])?.compactMap { ($0[kCGWindowNumber as String] as? NSNumber)?.int64Value }.max() }, runID: runID)
        var lastWindow = began, place: CursorText.Place?, namesBefore: Set<String>?, isDrawn = false, written: [Written?] = []
        var selection: CursorText.Selection?
        var opened: ScreenTargetHint?
        var emptyArea: CursorText.EmptyArea?
        let readsBack = (feed.isOpen || FinishClaim.sentence(call.arguments) != nil) && !Self.namesPlace(worker.observations.errand(runID: runID).request)
        PerfMark.mark(feed.isOpen ? "do.begin_drafted" : "do.begin", runID: runID)
        defer { PerfMark.write("do.end", runID: runID) }
        do {
            while true {
                try feed.refresh()
                if let destination = opened, feed.writing != nil || !feed.steps.isEmpty {
                    try await context.checkContinuation()
                    let writing = switch feed.steps.first {
                    case .type, .pasteText: true
                    case nil: feed.writing != nil
                    default: false
                    }
                    try await checkDestination(destination, writing: writing, request: feed.request, context: context)
                    switch feed.steps.first {
                    case .wait, nil: break
                    default: opened = nil
                    }
                }
                if feed.steps.isEmpty, feed.isOpen {
                    if feed.writing != nil, let (receipt, isShown) = try await writeAlong(&feed, mayReplace: mayReplace, context: context) {
                        opened = nil
                        receipts.append(receipt)
                        worker.observations.did(receipt, runID: runID)
                        (last, isProven, screenIsChanging) = (.type(""), isShown, true)
                    } else {
                        try await feed.wait()
                    }
                    continue
                }
                if feed.steps.isEmpty, case .type(let text)? = last, let receipt = try await takeOfferedTime(text, context: context) {
                    receipts.append(receipt)
                    worker.observations.did(receipt, runID: runID)
                    last = .press("")
                }
                guard let step = feed.steps.first else { break }
                if receipts.isEmpty, worker.observations.errand(runID: runID).bars([step]) {
                    try await feed.waitForEnd()
                    if worker.observations.errand(runID: runID).bars(feed.steps) {
                        PerfMark.write("do.barred", runID: runID)
                        throw Stopped(reason: "Perry didn't send this again. It was done here several times, and it got the task no further.\(await untried(runID)) If none of what is left can get there, tell the user in one or two sentences, without a tool, what is done and what stopped you.", needsPicture: true, isStuck: true)
                    }
                }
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
                if let window = now.windowID, isOwnDocument(runID) { worker.observations.keep(own: window, runID: runID) }
                if case .type(let text)? = last, let namesBefore, let receipt = try await takeOffered(text, notIn: namesBefore, before: step, context: context) {
                    receipts.append(receipt)
                    worker.observations.did(receipt, runID: runID)
                    last = nil
                    continue
                }
                if case .type(let text)? = last, let receipt = try await takeOfferedTime(text, context: context) {
                    receipts.append(receipt)
                    worker.observations.did(receipt, runID: runID)
                    last = nil
                    continue
                }
                namesBefore = nil
                if Self.types(feed.steps.dropFirst().prefix(1)) {
                    place = CursorText.Place(now.processID)
                    if now.bundleID.map(AppTools.isBrowser) == true, case .controls(let controls, _, _, _) = await SharedLook.open(now, runID: runID) { namesBefore = Set(controls.map { PreparedText.key($0.label) }) }
                }
                if case .spot(let spot) = step, spot.point != nil, let last { try await rest(after: last, in: now) }
                if case .type = step, case .key(let keys)? = last, ["return", "enter"].contains(Keys.parse(keys)?.name), now.bundleID.map(AppTools.isBrowser) != true { try await place?.leavesLine(now.processID) }
                do {
                    switch step {
                    case .keepText:
                        guard let here = await front(runID), let pid = here.processID else { throw Copied.Lost.wrongSource }
                        try mayType(in: here, runID)
                        guard let captured = CursorText.Selection(pid, request: feed.request) else { throw Copied.Lost.wrongSource }
                        selection = captured
                        let source = captured.document.flatMap { url in
                            feed.request.localizedCaseInsensitiveContains(url.lastPathComponent) ? url.lastPathComponent : nil
                        } ?? "the current document"
                        receipts.append("Selected text from \(source) in \(QuickPick.appName(here.bundleID ?? "")).")
                        PerfMark.write("do.selected_text", runID: runID)
                        feed.removeFirst()
                    case .pasteText:
                        guard let kept = selection, let here = await front(runID) else {
                            throw Stopped(reason: "Keep the selection and insert it in the same call.")
                        }
                        guard let window = try await VerifiedAXSession.readyTarget(here) else { throw Copied.Lost.changedSelection }
                        try mayType(in: here, runID)
                        try mayLose(CursorText.selection(window.processID), mayReplace: mayReplace, runID: runID)
                        guard try await kept.insert(into: window, context: context) else {
                            throw Copied.Lost.changedSelection
                        }
                        selection = nil
                        worker.observations.wrote(kept.text, runID: runID)
                        worker.observations.writes(in: here, runID: runID)
                        receipts.append("Pasted the selected text in \(QuickPick.appName(window.bundleID)) and checked it.")
                        isProven = true
                        PerfMark.write("do.inserted_selection", runID: runID)
                        feed.removeFirst()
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
                        if Keys.parse(keys)?.isPlain == true { leaveTable(runID) }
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
                        let errand = worker.observations.errand(runID: runID)
                        opened = errand.writesIn
                        if let opened, errand.seesPictures { WindowFeed.follow(opened) }
                        (isProven, wasOpened, isDrawn) = (true, true, false)
                        feed.removeFirst()
                    case .wait(let seconds, let text):
                        receipts.append(try await wait(seconds, for: text, isLast: feed.steps.count == 1 && !feed.isOpen, context: context))
                        feed.removeFirst()
                    case .sum(let text):
                        guard let answer = Sum.told(text) else { throw Stopped(reason: "Perry can't work out \"\(text)\". Give it a sum such as 17.5% of 3480, or dates such as 14 March 1990 + 10000 days or days until 1 May 2027.") }
                        receipts.append("\(text) is \(answer).")
                        feed.removeFirst()
                    case .find(let text):
                        receipts.append(await FileFinder(text).told())
                        PerfMark.write("do.found_files", runID: runID)
                        feed.removeFirst()
                    case .file(let step):
                        receipts.append(try await step.run(in: now.bundleID == "com.apple.finder" ? now.processID.flatMap(FileStep.open(in:)) : nil, front: now.bundleID == "com.apple.finder" ? nil : now.processID, context: context, asked: worker.observations.errand(runID: runID).request))
                        isProven = step.action != .attach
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
                        // What it describes may show only once the click before it is done.
                        let most = if case .spot(let spot) = step, spot.isDescribed { min(feed.steps.prefix { $0 == step }.count, SpotRunner.most) } else { feed.isLooping ? 4 : SpotRunner.most }
                        let group = feed.steps.prefix(most).prefix { if case .spot(let spot) = $0 { ![.chase, .drag].contains(spot.action) } else { false } }.compactMap { if case .spot(let spot) = $0 { spot } else { nil } }
                        receipts += try await spots.run(group, isFresh: receipts.isEmpty, beforeKeys: Self.isKeys(feed.steps.dropFirst(group.count).first), context: context)
                        feed.removeFirst(group.count)
                        (isProven, isDrawn, isAtCursor) = (false, self.isDrawn(runID), ![.scroll, .hover].contains(group.last?.action))
                    case .type(let text) where feed.isDocumentWrite:
                        guard let receipt = try await write(text, documentOnly: true, context: context) else { throw Stopped(reason: Self.missing(step)) }
                        receipts.append(receipt)
                        feed.removeFirst()
                        continue
                    case .press, .type:
                        let named = feed.steps.prefix { switch $0 { case .press, .type: true; case .open, .menu, .key, .spot, .wait, .hold, .sum, .find, .file, .keepText, .pasteText: false } }
                        if receipts.isEmpty, feed.steps.count == 1, case .type(let text) = step,
                           readsBack, text.utf8.count <= 200, Errand.isPromise(text),
                           !PreparedText.isSensitive(text), !PreparedText.isSecret(text),
                           let expected = worker.observations.target(runID: runID),
                           expected.processID == now.processID, expected.windowID == now.windowID {
                            emptyArea = CursorText.EmptyArea(now)
                        }
                        let (receipt, count, checked, typed) = try await act(Array(named), screenIsChanging: screenIsChanging, isAtCursor: isAtCursor && Self.types(named.prefix(1)), since: pressedIn, from: place, after: last, mayReplace: mayReplace, readsBack: readsBack, context: context)
                        if !checked { emptyArea = nil }
                        // A sheet shows what a formula comes to, never the formula.
                        if case .type(let text) = feed.steps[count - 1], !checked, !text.split(whereSeparator: { "\t\n".contains($0) }).contains(where: { $0.hasPrefix("=") }) { written.append(typed) }
                        receipts.append(receipt)
                        isProven = checked
                        // A cell being typed in says it is a text box, but the sheet around it still says nothing.
                        if case .type = feed.steps[count - 1] { isDrawn = !checked }
                        last = feed.steps[count - 1]
                        feed.removeFirst(count)
                        screenIsChanging = true
                        if case .type(let text)? = last, text.hasPrefix("="), !text.contains(where: { "\t\n".contains($0) }), !checked, let pid = now.processID, try await Keys.opensFormula(pid) {
                            while feed.isOpen, feed.steps.isEmpty { try await feed.wait() }
                            if feed.steps.first.flatMap(Self.key).map({ ["return", "enter", "tab", "escape", "esc"].contains($0.name) }) != true {
                                _ = try await Keys.enter(in: pid)
                                receipts[receipts.count - 1] += " Perry pressed Return too, so the cell below it is selected now."
                            }
                        }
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
        } catch is Clipboard.Unconfirmed {
            SharedLook.forget()
            receipts.append("Perry sent Paste but could not verify the result. Check the destination before continuing.")
            return .unresolved(call.id, receipts.joined(separator: " "))
        } catch let stopped as Stopped {
            receipts += stopped.done
            let done = receipts.isEmpty ? (stopped.hasActed ? "" : "Nothing was done.\n") : "Done: \(receipts.joined(separator: " "))\n"
            let told = "\(done)\(done.isEmpty ? "It" : "Then it") stopped: \(stopped.reason)\n\n", needsPicture = stopped.needsPicture || isAtCursor
            let early = needsPicture && !stopped.isWithoutWindow && worker.observations.errand(runID: runID).seesPictures ? expose(runID) : nil
            let first = previewing(told, early: early, isError: true, call: call, context: context) { _ in needsPicture }
            let view = await WindowLook.look(observations: worker.observations, runID: runID, screenIsChanging: !stopped.isWithoutWindow && (!receipts.isEmpty || stopped.hasActed), first: first)
            var result = await answer(told, view, needsPicture: needsPicture, early: early, isError: true, call: call, context: context)
            if stopped.isStuck { result.isStuck = true }
            return result
        }
        // The plan this step came from already knows what comes next.
        if feed.call.arguments["quiet"]?.boolValue == true || worker.observations.errand(runID: runID).menuAt != nil { return .text(call.id, "Done: \(receipts.joined(separator: " "))") }
        if !isProven, let watch, await watch.sawChange() {
            PerfMark.write("do.seen_change", runID: runID)
            isProven = true
        }
        var objection = ""
        let hasJustOpened = if case .open? = last { true } else { false }
        let isCanvas = isDrawn || !hasJustOpened && worker.observations.target(runID: runID)?.processID.map(Keys.isInCanvas) == true
        // Typing that ends the steps is proven by its words. What a command did to them has been seen above.
        var isRead = !written.isEmpty && (isProven || Self.types([last].compactMap(\.self)[...]))
        if isRead, let pid = worker.observations.target(runID: runID)?.processID { await Keys.awaken(pid) }
        for typed in written where isRead { isRead = await typed?.isShown() == true }
        if isRead { isProven = true }
        if !written.isEmpty { PerfMark.write(isRead ? "do.read_back" : "do.not_read_back", runID: runID) }
        if wasAsked, isProven, isRead || !isCanvas || feed.call.arguments["planned"]?.boolValue != true, let say = FinishClaim.sentence(feed.call.arguments) {
            let shown = !isCanvas && say.contains(where: \.isNumber) ? await WindowLook.look(observations: worker.observations, runID: runID, screenIsChanging: true).shown : []
            if OnePlan.isBorneOut(say, goal: receipts.joined(separator: " "), by: shown) {
                let readBack = receipts.count == 1 ? emptyArea?.readBack() : nil
                guard let open = worker.observations.markFinished(callID: call.id, text: say, afterActing: true, isUnsaved: CursorText.isUnsaved(EnvironmentProbe.frontmostTarget().processID), readBack: readBack, runID: runID) else {
                    return .text(call.id, "Done: \(receipts.joined(separator: " "))")
                }
                objection = open + "\n\n"
            }
        }
        if objection.isEmpty, Self.types([last].compactMap(\.self)[...]), let shortfall = worker.observations.errand(runID: runID).shortfall {
            objection = "The task is still open: \(shortfall)\n\n"
        }
        // The next place would come from a picture of how things were before this click.
        let isByPlace = if case .spot? = last { true } else { false }
        // Taken while the names are being read. It is taken again if they change after it.
        let nowInFront = EnvironmentProbe.frontmostTarget().windowID
        let willShow = wasAsked && nowInFront != nil && worker.observations.errand(runID: runID).seesPictures
        let early = willShow && (isByPlace || isAtCursor || !isProven || isCanvas || nowInFront != began) ? expose(runID) : nil
        let told = (wasAsked ? "Done: \(receipts.joined(separator: " "))\n\n" : "") + objection
        // The names in a new window seldom say enough to go on: its documents, templates and drawings mostly have none.
        let needsPicture: @Sendable (WindowLook.View) -> Bool = { [isUnsure = isAtCursor || !isProven || isByPlace, request = worker.observations.errand(runID: runID).request] view in
            isUnsure || view.hasPanels || wasAsked && (isCanvas || view.window.map { $0.windowID != began } ?? false && !(view.isPage && view.willDo(for: request)))
        }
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
    func isDrawn(_ runID: UUID) -> Bool {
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
        let (vain, isOver) = view.isReadable && view.hasWindow && told.hasPrefix("Done: ") ? worker.observations.vainSearches(runID: context.runID) : ([], false)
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
                seen = await show(shot, besides: view.shown, runID: context.runID)
            }
        }
        // With no picture to be had, the model has to be told why.
        if seen == nil, view.text.isEmpty { view = await WindowLook.look(observations: worker.observations, runID: context.runID, screenIsChanging: false) }
        if goesRound {
            PerfMark.write("do.going_round", runID: context.runID)
            isUnchanged = true
            told += "The window is back to exactly how it was twice before, so these steps undo each other. Do the part that is left another way.\n\n"
        }
        if !vain.isEmpty {
            PerfMark.write("do.vain_search", runID: context.runID)
            isUnchanged = true
            told += "\(vain.count) different searches, for \(vain.suffix(6).map { "“\($0)”" }.joined(separator: ", ")), all led to this same window, so nothing here matches them, and more words won't change that. If you have also looked where it would be listed, what the user means isn't here: tell them so in one or two sentences, without a tool, with what you looked for and where.\n\n"
        }
        let (progress, isStuck) = worker.observations.progress(head, isError: isError, isUnchanged: isUnchanged, runID: context.runID)
        switch progress {
        case .fine: break
        case .stuck:
            PerfMark.write("do.stuck", runID: context.runID)
            told += "This same result has now come back three times, so this part doesn't work this way. Try a quite different one.\(worker.observations.target(runID: context.runID)?.bundleID == "com.apple.finder" ? " If a file or folder is what is missing, the step find file <words of its name> looks through the whole Mac." : "")\n\n"
        case .repeating:
            PerfMark.write("do.repeating", runID: context.runID)
            isError = true
            told += "You have now done this three times in this task, and the window looks as it did before. Some of what the user asked may already be true: check each part against the window. If every part is, tell the user in one or two sentences how their request turned out, without a tool. If one isn't, do only that part, another way.\n\n"
        }
        if let seconds = worker.observations.overlong(runID: context.runID) {
            PerfMark.write("do.overlong", runID: context.runID)
            told += "This task has taken \(seconds) seconds, and the user is waiting. If the last few tries all ended the same way, stop here: tell them what is done and what stands in the way, without a tool. If it is moving forward, go on.\n\n"
        }
        if let bundleID = worker.observations.target(runID: context.runID)?.bundleID, let question = await WindowLook.waitingForUser(QuickPick.appName(bundleID)),
           worker.observations.isNewQuestion(question, runID: context.runID) || isError || progress != .fine { told += question + "\n\n" }
        if isStuck, vain.isEmpty { told += "\(await untried(context.runID).trimmingCharacters(in: .whitespaces))\n\n" }
        if seen != nil { PerfMark.write("do.pictured", runID: context.runID) }
        var result = Self.result(told, view, commands: commands, seen: seen, isError: isError, call: call)
        (result.isStuck, result.isOver) = (isStuck, isOver)
        guard used == nil, let late = await lateView(after: result, view, context: context) else { return result }
        PerfMark.write("do.late_change", runID: context.runID)
        if seen != nil, let shot = await photograph(context.runID) { seen = await show(shot, besides: late.shown, runID: context.runID) }
        result = Self.result(told.replacing(" \(Self.unseen)", with: ""), late, commands: commands, seen: seen, isError: isError, call: call)
        (result.isStuck, result.isOver) = (isStuck, isOver)
        return result
    }

    /// Pressing what was on already turns it off, and the sentence that ends the task is written before anyone has seen that.
    private func state(after batch: OnePlan.Batch, _ index: Int, among controls: [VerifiedControl], session: VerifiedAXSession) async -> String {
        guard batch.wire.indices.contains(index), let wire = batch.wire[index].arrayValue, wire.count == 3, wire[2].stringValue == kAXCheckBoxRole,
              let control = controls.first(where: { $0.role == kAXCheckBoxRole && $0.label == wire[1].stringValue }),
              let value = await session.withValues([control], for: { _ in true }).first?.value, ["0", "1"].contains(value) else { return "" }
        return value == "1" ? " (It is now on.)" : " (It is now off.)"
    }

    /// What is left to try here, for a model that keeps coming back to the same few things.
    private func untried(_ runID: UUID) async -> String {
        let front = EnvironmentProbe.frontmostTarget(), errand = worker.observations.errand(runID: runID)
        var steps: [String] = []
        if case .controls(let controls, let session, _, _) = await SharedLook.open(front, runID: runID) {
            // A browser's other tabs and its menus say nothing about the page in front.
            let page = Set(await session.pageIDs)
            steps = controls.filter { $0.enabled && $0.role != kAXStaticTextRole && (page.isEmpty || page.contains($0.id)) }.map { "press \($0.label.prefix(60))" }
            guard page.isEmpty else { return Self.untold(errand.untried(among: steps)) }
        }
        steps += await MenuCommand.entries(front.processID).filter { $0.isEnabled && $0.isTopLevel }.map { "menu \($0.path)" }
        return Self.untold(errand.untried(among: steps))
    }

    private static func untold(_ left: [String]) -> String {
        left.isEmpty ? "" : " Not tried here yet, among others: \(left.joined(separator: " | "))."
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
                    seen = parts(shot, besides: view.shown, runID: context.runID)
                }
                let commands = wasOpened ? await Self.commands(of: pid) : ""
                PerfMark.write("do.previewed", runID: context.runID)
                preview(Self.result(told, view, commands: commands, seen: seen, isError: isError, call: call))
            }
        }
    }

    /// Apps that let go of a thing again unless the real pointer carries it.
    private static let goByPointer = OSAllocatedUnfairLock(initialState: Set<String>())

    private func drag(_ given: Spot, context: ToolContext) async throws -> (receipt: String, changed: Bool) {
        let observations = worker.observations, runID = context.runID
        if let screen = observations.errand(runID: runID).wholeScreen, given.point != nil, given.end != nil {
            return (try await screen.run(given, worker: worker, onActuation: onActuation, context: context), true)
        }
        await WindowFlight.landed()
        let (spot, placedIn) = try await spots.placed([given], context: context)
        let seen = placedIn == nil ? observations.snapshot(runID: runID) : nil
        guard let start = spot.first?.point, let end = spot.first?.end, let front = await front(runID), let target = placedIn ?? VerifiedAXSession.frontTarget(front),
              seen?.window.map({ $0.windowID == front.windowID }) ?? true, let size = placedIn?.frame.size ?? seen?.imageSize, size.width > 0,
              let watch = await WindowEyes.Watch.begin(target) else {
            throw Stopped(reason: "drag needs two places in a picture of the window in front, or two names in it.", needsPicture: true)
        }
        let window = watch.camera.target
        func onScreen(_ point: CGPoint) -> CGPoint { point.moved(from: CGRect(origin: .zero, size: size), to: window.frame) }
        let hadPiece = FloatingPiece.hangs(over: window), (from, to) = (onScreen(start), onScreen(end))
        let way = CGRect(x: min(from.x, to.x), y: min(from.y, to.y), width: abs(to.x - from.x), height: abs(to.y - from.y)).insetBy(dx: -40, dy: -40)
        guard let held = Keys.flags(given.held) else { throw Stopped(reason: "a drag can't hold \(given.held.joined(separator: "+")).") }
        EnvironmentProbe.raiseFocusedWindow(front)
        await VerifiedAXSession.userLetsGo()
        let wasSent = if Self.goByPointer.withLock({ $0.contains(window.bundleID) }) { false } else { try await worker.withWorker(runID: runID, resources: targetResources(window.bundleID)) { _ in
            try await context.checkContinuation()
            onActuation?(onScreen(start), nil)
            return await Drag.send(from: onScreen(start), to: onScreen(end), in: window, held: held) { onActuation?(onScreen(end), nil) }
        } }
        observations.acted(runID: runID)
        SharedLook.forget()
        PerfMark.write("do.dragged", runID: runID)
        AppActionJournal.shared.record(AppActionEntry(appName: QuickPick.appName(window.bundleID), summary: "dragged something", change: .irreversible), run: runID)
        var changed = false
        if wasSent { changed = await watch.sawLastingChange(along: way, besides: hadPiece) }
        if !changed {
            // Files and other things that macOS itself carries follow only the real pointer.
            try await context.checkContinuation()
            changed = try await worker.withWorker(runID: runID, resources: targetResources(window.bundleID)) { _ in
                try await Drag.sendWithPointer(from: onScreen(start), to: onScreen(end), held: held)
                return await watch.sawLastingChange(along: way, besides: hadPiece, within: .milliseconds(500))
            }
            observations.acted(runID: runID)
            SharedLook.forget()
            PerfMark.write("do.dragged_with_pointer", runID: runID)
            if changed, wasSent { _ = Self.goByPointer.withLock { $0.insert(window.bundleID) } }
        }
        let otherWay = if let name = given.control, let end = given.endControl { " Pressing one and then the other may do it: press \(name), then press \(end)." } else { "" }
        return (changed ? given.receipt : "\(given.receipt.dropLast()), and \(SpotRunner.unchanged).\(otherWay)", changed)
    }

    private func chase(_ given: Spot, context: ToolContext) async throws -> String {
        let observations = worker.observations, runID = context.runID
        var spot = await spots.aimed([given], runID: runID)[0], isInWindow = false
        if let screen = observations.errand(runID: runID).wholeScreen { return try await screen.run(spot, worker: worker, onActuation: onActuation, context: context) }
        if spot.control != nil {
            let (placed, window) = try await spots.placed([spot], context: context)
            (spot, isInWindow) = (placed[0], window != nil)
        }
        let seen = observations.snapshot(runID: runID)
        guard let point = spot.point, let front = await front(runID), let size = isInWindow ? VerifiedAXSession.frontTarget(front)?.frame.size : seen?.isWide == false ? seen?.imageSize : nil, size.width > 0,
              isInWindow || seen?.window.map({ $0.windowID == front.windowID }) ?? true, let (camera, image) = await Self.camera(front, runID: runID) else {
            throw Stopped(reason: "chase needs a place in a picture of the window in front.", needsPicture: true)
        }
        let window = camera.target, picture = CGRect(origin: .zero, size: size), times = min(max(spot.amount ?? 20, 1), Chase.maxClicks)
        EnvironmentProbe.raiseFocusedWindow(front)
        var hits = 0, reason: String?
        if let chase = Chase(at: point.moved(from: picture, to: CGRect(x: 0, y: 0, width: image.width, height: image.height)), in: image) {
            (hits, reason) = try await worker.withWorker(runID: runID, resources: targetResources(window.bundleID)) { _ in
                try await chase.run(in: window, times: times, context: context) { onActuation?($0, nil) }
            }
        }
        if hits == 0 {
            // It can't be told apart from what is around it, so the place is all there is to go by.
            PerfMark.write("chase.in_place", runID: runID)
            let place = point.moved(from: picture, to: window.frame)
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
        // "wait 1" after most clicks is a habit, and "wait 5" means that something is on its way.
        let rest: Duration = .milliseconds(seconds <= 2 ? 250 : 500)
        var turn = 0, text = text, awaited = await emptyList(context.runID), said: (words: [String], since: ContinuousClock.Instant)?, read: Reading?
        // "Energy Impact" over a list with nothing in it is what its column is called, and no sign that it has loaded.
        if awaited != nil, let named = text { if await isShown(named, looksHard: false, read: &read, runID: context.runID) { text = nil } else { awaited = nil } }
        while true {
            try await context.checkContinuation()
            if let list = awaited, turn % 10 == 9, await !list.hasEmptyList() {
                SharedLook.forget()
                if await emptyList(context.runID) == nil { return "The list has rows now." }
                awaited = await emptyList(context.runID)
            }
            if let text, await isShown(text, looksHard: turn % 5 == 0, read: &read, runID: context.runID) { return "“\(text)” came up." }
            guard ContinuousClock.now < deadline else { break }
            if text == nil, awaited == nil, seconds <= 30, start.duration(to: .now) >= rest, hasCome(toRest: rest, since: start, runID: context.runID), await !isComing(context.runID) {
                PerfMark.write("do.waited_enough", runID: context.runID)
                return "Waited until the window had come to rest."
            }
            // A banner that goes round and round draws for ever, and the page says the same all the while.
            if text != nil, seconds <= 30, turn % 5 == 4, let words = await pageWords(context.runID), words != said?.words { said = (words, .now) }
            if let text, seconds <= 30, start.duration(to: .now) >= .seconds(4), await isWholePageHere(context.runID, isUnchanged: said.map { $0.since.duration(to: .now) >= .seconds(3) } == true) {
                PerfMark.write("do.page_is_done", runID: context.runID)
                throw Stopped(reason: "“\(text)” isn't on this page, which has loaded and now stands still.", needsPicture: true)
            }
            let patience = max(4, (min(seconds, 30) * 0.4).rounded())
            if let text, seconds <= 30, turn % 5 == 0, start.duration(to: .now) >= .seconds(patience), hasCome(toRest: .seconds(patience), since: start, runID: context.runID), await pageWords(context.runID) == nil {
                PerfMark.write("do.window_stands_still", runID: context.runID)
                throw Stopped(reason: "“\(text)” isn't in this window, and nothing has changed in it for \(Int(patience)) seconds.", needsPicture: true)
            }
            turn += 1
            try await Task.sleep(for: min(.milliseconds(text == nil ? 50 : 200), ContinuousClock.now.duration(to: deadline)))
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

    private func isComing(_ runID: UUID) async -> Bool {
        SharedLook.forget()
        guard let front = await front(runID), case .controls(_, let session, _, _) = await SharedLook.open(front, runID: runID) else { return false }
        return await session.isComing()
    }

    private func pageWords(_ runID: UUID) async -> [String]? {
        guard let front = await front(runID), case .controls(_, let session, _, _) = await SharedLook.open(front, runID: runID), await session.hasPage else { return nil }
        return await session.pageText(maxBytes: 200_000)
    }

    /// A web page that has loaded, and has shown nothing new for a while.
    private func isWholePageHere(_ runID: UUID, isUnchanged: Bool) async -> Bool {
        guard let front = await front(runID), let pid = front.processID, isUnchanged || WindowFeed.lastDrawn(pid).map({ $0.duration(to: .now) >= .milliseconds(2500) }) ?? true,
              case .controls(_, let session, _, _) = await SharedLook.open(front, runID: runID), await session.hasPage else { return false }
        return await !session.isComing()
    }

    /// A name is waited for. A place always exists, and what the step before it opens isn't there yet.
    private func rest(after last: OnePlan.Step, in front: ScreenTargetHint) async throws {
        switch last {
        case .press, .menu, .open, .key: break
        case .type, .wait, .hold, .spot, .sum, .find, .file, .keepText, .pasteText: return
        }
        let isPage = front.bundleID.map(AppTools.isBrowser) == true, quiet: Duration = .milliseconds(isPage ? 250 : 100)
        let start = ContinuousClock.now, limit = start + (isPage ? .seconds(2) : .milliseconds(600))
        while ContinuousClock.now < limit {
            let drawn = front.processID.flatMap { WindowFeed.lastDrawn($0) }
            if max(drawn ?? start, start).duration(to: .now) >= quiet { return }
            try await Task.sleep(for: .milliseconds(15))
        }
    }

    /// A page that has loaded has nothing more to wait for, unless the user asked for the time itself.
    private func hasCome(toRest quiet: Duration, since start: ContinuousClock.Instant, runID: UUID) -> Bool {
        let errand = worker.observations.errand(runID: runID)
        guard errand.request.firstMatch(of: #/(?i)\b(?:wait\w*|seconds?|secs?|minutes?|mins?|timer|record\w*|play\w*)\b/#) == nil,
              let pid = worker.observations.target(runID: runID)?.processID, let drawn = WindowFeed.lastDrawn(pid), drawn > errand.actedAt ?? start else { return false }
        return drawn.duration(to: .now) >= quiet && Keys.isAnswering(pid)
    }

    private func isShown(_ text: String, looksHard: Bool, read: inout Reading?, runID: UUID) async -> Bool {
        SharedLook.forget()
        guard let front = await front(runID) else { return false }
        let wanted = PreparedText.key(text)
        if PreparedText.key(front.windowTitle ?? "").contains(wanted) { return true }
        if case .controls(let controls, let session, _, _) = await SharedLook.open(front, runID: runID) {
            if controls.contains(where: { PreparedText.key($0.label).contains(wanted) || $0.value.map { PreparedText.key($0).contains(wanted) } == true }) { return true }
            if await session.pageSays(text) { return true }
            if await session.paperText(maxBytes: 60_000).contains(where: { PreparedText.key($0).contains(wanted) }) { return true }
        }
        guard looksHard || WindowEyes.isBlind(front.bundleID), let (camera, image) = await Self.camera(front, runID: runID) else { return false }
        let size = CGSize(width: camera.target.width, height: camera.target.height)
        let last = read
        let reading = await Task.detached { Reading(image, size: size, after: last) }.value
        read = reading
        return reading.text.contains { PreparedText.key($0.text).contains(wanted) }
    }

    /// What a picture of a window says. Reading it takes far longer than telling that it is the very picture read before.
    struct Reading: Sendable {
        let text: [WindowEyes.SeenText]
        private let pixels: Data?
        private let width: Int, height: Int, rowBytes: Int, bitsPerPixel: Int
        private let size: CGSize
        /// The careful reader may be ready only after a wait has begun.
        private let isCareful: Bool

        init(_ image: CGImage, size: CGSize, after last: Reading?) {
            (width, height, rowBytes, bitsPerPixel) = (image.width, image.height, image.bytesPerRow, image.bitsPerPixel)
            (self.size, isCareful) = (size, WindowEyes.isCareful)
            let pixels = image.dataProvider?.data as Data?
            if let last, (last.width, last.height, last.rowBytes, last.bitsPerPixel) == (width, height, rowBytes, bitsPerPixel),
               last.size == size, last.isCareful == isCareful, Self.isSame(last.pixels, pixels, width * bitsPerPixel / 8, height, rowBytes) {
                text = last.text
                self.pixels = last.pixels
            } else {
                let reading = WindowEyes.reading(image, size: size)
                text = reading.text
                self.pixels = reading.complete ? pixels : nil
            }
        }

        /// Row by row, because what pads out a row is not part of the picture.
        private static func isSame(_ old: Data?, _ new: Data?, _ length: Int, _ rows: Int, _ rowBytes: Int) -> Bool {
            guard let old, let new, min(old.count, new.count) >= rows * rowBytes else { return false }
            return old.withUnsafeBytes { old in
                new.withUnsafeBytes { new in (0..<rows).allSatisfy { memcmp(old.baseAddress! + $0 * rowBytes, new.baseAddress! + $0 * rowBytes, length) == 0 } }
            }
        }
    }

    private func checkSendShortcut(_ press: Keys.Press, in front: ScreenTargetHint, context: ToolContext) async throws {
        let flags = CGEventFlags(rawValue: press.flags)
        guard ["return", "enter"].contains(press.name) && !flags.isDisjoint(with: [.maskCommand, .maskControl])
                || front.bundleID == "com.apple.mail" && press.name == "d" && flags.contains([.maskCommand, .maskShift]) else { return }
        let request = worker.observations.errand(runID: context.runID).request
        if request.contains("@") || Leave.withholdsSend(request) {
            try await worker.leave(toPress: "Send", in: front.bundleID, context: context)
        }
    }

    private func hold(_ keys: String, _ seconds: Double, context: ToolContext) async throws -> String {
        guard let front = await front(context.runID, orApp: true), let pid = front.processID, let press = Keys.parse(keys) else { throw Stopped(reason: Self.noWindow) }
        try await worker.leaveToType(keys, in: front.bundleID, context: context)
        try await checkSendShortcut(press, in: front, context: context)
        try await context.checkContinuation()
        guard try await Keys.hold(press, for: seconds, in: pid, mayContinue: { try await context.checkContinuation() }) else { throw Stopped(reason: Self.unpressable(keys, pid)) }
        SharedLook.forget()
        worker.observations.acted(runID: context.runID)
        AppActionJournal.shared.record(AppActionEntry(appName: QuickPick.appName(front.bundleID ?? ""), summary: "held \(keys)", change: .irreversible), run: context.runID)
        return "Held \(keys) for \(seconds.formatted()) \(seconds == 1 ? "second" : "seconds")."
    }

    private func checkDestination(_ destination: ScreenTargetHint, writing: Bool, request: String, context: ToolContext) async throws {
        let front = EnvironmentProbe.frontmostTarget()
        guard front.processID == destination.processID, front.windowID == destination.windowID else {
            throw Stopped(reason: "The window changed after opening. Check the new window before continuing.")
        }
        guard writing, !Errand.asksToChangeText(request) || OnePlan.makesNew(request) else { return }
        guard await Leave.mayUse(front.bundleID ?? "", title: front.windowTitle ?? "", context: context) else {
            throw Stopped(reason: Self.noWindow)
        }
        if let text = CursorText.document(front.processID), !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            throw Stopped(reason: "The app restored a document with text already in it. Nothing was typed. Create the requested document or confirm the intended insertion point first.")
        }
    }

    /// In the browser that is in front, if one is.
    private func open(_ address: URL, in chosen: URL? = nil, context: ToolContext) async throws -> String {
        let runID = context.runID, atHand = await AppTools.browserAtHand()
        guard let browser = chosen ?? atHand, let bundleID = Bundle(url: browser)?.bundleIdentifier else { throw Stopped(reason: "there is no browser to open \(address.absoluteString) in.") }
        try await context.checkContinuation()
        let name = QuickPick.appName(bundleID), title = EnvironmentProbe.frontmostTarget().windowTitle
        try ToolContext.requireDispatch()
        guard let app = try? await NSWorkspace.shared.open([address], withApplicationAt: browser, configuration: .init()) else { throw Stopped(reason: "\(name) didn't open \(address.absoluteString).") }
        worker.observations.acted(runID: runID)
        SharedLook.forget()
        PerfMark.write("do.opened_address", runID: runID)
        let deadline = ContinuousClock.now + .milliseconds(1500)
        while ContinuousClock.now < deadline {
            let now = EnvironmentProbe.frontmostTarget()
            if now.processID == app.processIdentifier, now.windowID != nil, now.windowTitle != title {
                worker.observations.writes(in: now, runID: runID)
                return "Opened \(address.host() ?? address.absoluteString) in \(name).\(unasked(address, runID: runID))"
            }
            try await Task.sleep(for: .milliseconds(20))
        }
        throw Stopped(reason: "The browser hasn't shown a new page yet. Check what opened before continuing.", hasActed: true)
    }

    /// "My board" is somewhere the user goes. A model that isn't told where guesses at a famous one, and ends at its sign-in page.
    private func unasked(_ address: URL, runID: UUID) -> String {
        guard ["", "/"].contains(address.path()), address.query() == nil, let host = AppTools.site(of: address), !AppTools.isSearch(address) else { return "" }
        let request = PreparedText.key(worker.observations.errand(runID: runID).request).filter { $0.isLetter || $0.isNumber }
        guard !request.isEmpty, !host.split(separator: ".").contains(where: { $0.count > 2 && request.contains($0.filter { $0.isLetter || $0.isNumber }) }) else { return "" }
        let sites = worker.observations.sites
        guard !sites.isEmpty, !sites.contains(host) else { return "" }
        PerfMark.write("do.unasked_site", runID: runID)
        return " The user didn't name this site, and hasn't used it with Perry. They have used \(sites.joined(separator: ", ")). If one of those is the likelier one, open it instead."
    }

    /// "Taskboard" is no app but a site the user goes to, and the browser's address bar knows where they have been.
    private func open(siteCalled name: String, context: ToolContext) async throws -> String? {
        guard name.wholeMatch(of: #/[\p{L}\p{N}][\p{L}\p{N}'’&+-]*(?: [\p{L}\p{N}'’&+-]+){0,3}/#) != nil, name.count <= 40, let browser = await AppTools.browserAtHand(), let bundleID = Bundle(url: browser)?.bundleIdentifier else { return nil }
        let runID = context.runID, app = QuickPick.appName(bundleID)
        if let front = await front(runID), case .controls(let controls, _, _, _) = await SharedLook.open(front, runID: runID), case let called = SpotRunner.called(name, in: controls).filter({ $0.role != "AXStaticText" }), !called.isEmpty {
            // What is meant is in the window in front: a folder, a note, a playlist.
            if front.bundleID == "com.apple.finder", called.count == 1, let spot = Spot("doubleclick \(called[0].label)") {
                let receipt = try await spots.run([spot], isFresh: true, context: context).joined(separator: " ")
                return "No app is called \(name), so Perry opened the one in this window. \(receipt)"
            }
            let done = try await act([.press(name)], screenIsChanging: false, mayReplace: false, readsBack: false, context: context)
            return "No app is called \(name), so Perry pressed what has that name here. \(done.receipt)"
        }
        if EnvironmentProbe.frontmostTarget().bundleID != bundleID { _ = try await open(app, context: context) }
        guard let pid = await front(runID, within: WindowLook.settleLimit)?.processID, NSWorkspace.shared.frontmostApplication?.bundleIdentifier == bundleID else { return nil }
        func press(_ keys: String) async throws { _ = try await self.press(keys, mayReplace: true, typesLater: true, isMidRun: true, isInCanvas: false, context: context) }
        func isInBar() async throws -> Bool {
            var limit = ContinuousClock.now + .milliseconds(700)
            let longest = ContinuousClock.now + .seconds(10)
            while !CursorText.isInField(pid) {
                guard ContinuousClock.now < min(limit, longest) else { return false }
                // The keys wait their turn in a browser that is busy with a page.
                if !Keys.isAnswering(pid) { limit = .now + .milliseconds(700) }
                try await Task.sleep(for: .milliseconds(15))
            }
            return true
        }
        try await press("cmd+l")
        guard try await isInBar() else {
            guard !Keys.isAnswering(pid) else { return nil }
            throw Stopped(reason: "no app is called \"\(name)\", so it may be a site, and \(app) is too busy to be asked yet. Send the same step again.")
        }
        // The page that is open stays open.
        if CursorText.inField(pid)?.isEmpty == false {
            try await press("cmd+t")
            try await Task.sleep(for: .milliseconds(100))
            guard try await isInBar() else { return nil }
        }
        let joined = name.filter { !$0.isWhitespace }.lowercased()
        guard try await Keys.type(joined, to: pid, bundleID: bundleID, isInField: true) else { return nil }
        worker.observations.acted(runID: runID)
        let limit = ContinuousClock.now + .milliseconds(500)
        while ContinuousClock.now < limit {
            if let said = CursorText.inField(pid)?.lowercased(), said != joined, said.replacing(#/^(?:https?://)?(?:www\.)?/#, with: "").hasPrefix(joined), said.contains(".") {
                try await press("Return")
                PerfMark.write("do.opened_site_by_name", runID: runID)
                return "No app is called \(name), so Perry opened \(said), a site this user has been to, in \(app)."
            }
            try await Task.sleep(for: .milliseconds(20))
        }
        if joined != name.lowercased() {
            try await press("cmd+a")
            guard try await Keys.type(name, to: pid, bundleID: bundleID, isInField: true) else { return nil }
            try await Task.sleep(for: .milliseconds(500))
        }
        SharedLook.forget()
        PerfMark.write("do.offered_sites", runID: runID)
        throw Stopped(reason: "no app is called \"\(name)\". In case it is a site, Perry typed it in \(app)'s address bar, and what that offers is below. If one is the site meant, open its address. If none is, key Return searches the web for it.", needsPicture: true, hasActed: true)
    }

    /// A file, a folder, or an app by where it is.
    private func open(file: URL, in chosen: URL? = nil, expected: FileFinder.Document? = nil, context: ToolContext) async throws -> String {
        let runID = context.runID, before = EnvironmentProbe.frontmostTarget()
        // A folder kept in a cloud can take forever to say what is in it.
        guard let isThere = await AppTools.isThere(file) else { throw Stopped(reason: "\(file.path) doesn't answer, so its disk or cloud folder may be stuck. Tell the user.") }
        if !isThere, expected == nil, let meant = AppTools.meant(by: file) { return try await open(file: meant, in: chosen, context: context) }
        guard isThere else { throw Stopped(reason: "there is no file or folder at \(file.path). \(await AppTools.likeIt(file))If the user gave that place, tell them it isn't there. Don't search the whole Mac for it.") }
        guard file.pathExtension == "app" || !AppTools.runsWhenOpened(file, in: chosen) else { throw Stopped(reason: "\(file.lastPathComponent) is a program or script, and opening it would run it. Open the folder it is in instead.") }
        try await context.checkContinuation()
        guard expected?.isCurrent != false else { throw Copied.Lost.changedDocument }
        try ToolContext.requireDispatch()
        let opened = if let chosen { try? await NSWorkspace.shared.open([file], withApplicationAt: chosen, configuration: .init()) } else { try? await NSWorkspace.shared.open(file, configuration: .init()) }
        guard let app = opened else { throw Stopped(reason: "\(chosen?.deletingPathExtension().lastPathComponent ?? "no app on this Mac") \(chosen == nil ? "opens" : "doesn't open") \(file.lastPathComponent).") }
        worker.observations.acted(runID: runID)
        SharedLook.forget()
        PerfMark.write("do.opened_file", runID: runID)
        let deadline = ContinuousClock.now + .seconds(3)
        while ContinuousClock.now < deadline {
            let now = EnvironmentProbe.frontmostTarget()
            if now.processID == app.processIdentifier, now.windowID != nil,
               expected != nil ? FileStep.open(in: app.processIdentifier)?.standardizedFileURL.path == file.standardizedFileURL.path
                   : now.windowID != before.windowID || now.windowTitle?.contains(file.deletingPathExtension().lastPathComponent) == true {
                guard expected?.isCurrent != false else { throw Copied.Lost.changedDocument }
                worker.observations.writes(in: now, runID: runID)
                return "Opened \(file.lastPathComponent) in \(app.localizedName ?? "its app")."
            }
            try await Task.sleep(for: .milliseconds(20))
        }
        throw Stopped(reason: "The window for \(file.lastPathComponent) hasn't appeared. Check what opened before continuing.", hasActed: true)
    }

    private func open(_ app: String, context: ToolContext) async throws -> String {
        if let lookup = worker.observations.errand(runID: context.runID).fileLookup {
            let parts = app.wholeMatch(of: #/(?i)(.+?)\s+(?:in|with|using)\s+(?:the )?(.+)/#)
            let token = Self.plain(parts.map { String($0.1) } ?? app)
            let name = token.lowercased()
            let folder = name == "its folder" || lookup.reference.parent.map { name == $0 + " folder" } == true
            if folder || name == lookup.reference.name || lookup.reference.path.map({ AppTools.path(token)?.standardizedFileURL.path == $0.path }) == true {
                let chosen = parts.flatMap { QuickPick.appToLaunch("open " + String($0.2), installed: QuickPick.installedApps()) }
                if parts != nil {
                    guard let chosen, let id = Bundle(url: chosen)?.bundleIdentifier, !TrustGuard().isAppBlocked(id),
                          !NativeDocumentInput.terminals.contains(id) else { throw Stopped(reason: "I couldn’t verify which app may open the document.") }
                }
                guard let file = await lookup.result.value, !lookup.result.isCancelled,
                      worker.observations.errand(runID: context.runID).fileLookup?.result == lookup.result else {
                    throw Stopped(reason: "The name didn’t identify one file. Use find file, then check the exact path before opening.")
                }
                return try await open(file: folder ? file.url.deletingLastPathComponent() : file.url,
                                      in: chosen, expected: file, context: context)
            }
        }
        if let address = AppTools.webAddress(app) { return try await open(address, context: context) }
        if let match = app.wholeMatch(of: #/(\S.*?)\s+(?:in|with|using|on)\s+(?:the\s+)?(\S.*)/#) {
            let chosen = AppTools.app(called: String(match.2)), isBrowser = chosen.flatMap(Bundle.init(url:))?.bundleIdentifier.map(AppTools.isBrowser) == true
            if let address = AppTools.webAddress(String(match.1)) { return try await open(address, in: isBrowser ? chosen : nil, context: context) }
            if let chosen, let file = AppTools.path(String(match.1)), !FileManager.default.fileExists(atPath: AppTools.path(app)?.path ?? "") { return try await open(file: file, in: chosen, context: context) }
        }
        if let file = AppTools.path(app) { return try await open(file: file, context: context) }
        let launch = QuickPick.launch("open \(app)")
        let call = launch?.call ?? ToolCall(id: UUID().uuidString, name: AppTools.launchName, arguments: .object(["name": .string(app)]))
        guard let executor = AppTools(observations: worker.observations).executors.first else { throw Stopped(reason: "apps can't be opened here.") }
        let result = try await executor.run(call, context: context)
        SharedLook.forget()
        if result.isError, Self.text(result).contains(AppTools.isUnknown), let receipt = try await open(siteCalled: app, context: context) { return receipt }
        guard !result.isError else { throw Stopped(reason: Self.text(result).contains(AppTools.quit) ? "\(app) \(AppTools.quit). Opening it again won't help. Tell the user." : Self.text(result).contains(AppTools.isUnknown) ? "no app called \"\(app)\" was found." : "\(app) didn't open. \(Self.text(result))") }
        return launch?.receipt ?? "Opened \(app)."
    }

    /// Menu commands and shortcuts do one known thing. A plain key can do anything, so what it did has to be looked at.
    private static func isCommand(_ step: OnePlan.Step) -> Bool {
        switch step {
        case .menu: true
        case .key(let keys): Keys.parse(keys)?.isPlain == false
        case .open, .press, .type, .spot, .wait, .hold, .sum, .find, .file, .keepText, .pasteText: false
        }
    }

    private static func isStyle(_ step: OnePlan.Step) -> Bool {
        switch step {
        case .menu(let path): !CursorText.styles.isDisjoint(with: MenuCommand.words(path.components(separatedBy: MenuCommand.separator).last ?? path))
        case .key(let keys): Keys.parse(keys)?.style != nil
        case .open, .press, .type, .spot, .wait, .hold, .sum, .find, .file, .keepText, .pasteText: false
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
        guard !mayReplace, !isOwnDocument(runID), let objection = worker.observations.errand(runID: runID).objection(toLosing: text), Leave.objects(objection, runID: runID) else { return }
        PerfMark.write("do.kept_text", runID: runID)
        throw Stopped(reason: objection, losesText: true)
    }

    /// Finder's new window shows files that were there before.
    private func isOwnDocument(_ runID: UUID) -> Bool {
        let front = EnvironmentProbe.frontmostTarget()
        return front.bundleID != "com.apple.finder" && front.bundleID.map(AppTools.isBrowser) != true && worker.observations.errand(runID: runID).isOwn(front.windowID)
    }

    static func removes(_ command: String) -> Bool {
        command.firstMatch(of: #/(?i)^(?:move to (?:the )?(?:bin|trash|wastebasket)|put .*(?:bin|trash)|empty |delete\b|erase\b|remove\b)/#) != nil
    }

    /// A menu that is a button in the window, and not in the menu bar.
    private struct InWindow: Error { let names: [String] }

    private func confirmCopy(since before: Int, runID: UUID) async throws -> String {
        guard let change = await Copied.change(since: before, within: .milliseconds(500)) else {
            try Task.checkCancellation()
            throw Copied.Lost.missing
        }
        worker.observations.copied(change.version, runID: runID)
        return change.note
    }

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
        let action = names.last.map(PreparedText.key)
        let copies = action == "copy" || action == "cut" ? Copied.count : nil
        let paste = action.map({ $0 == "paste" || $0.hasPrefix("paste ") }) == true ? worker.observations.errand(runID: runID) : nil
        try paste?.checkPaste(Copied.count)
        let outcome = await MenuCommand.choose(path, pid: pid, pasteVersion: paste?.copyVersion)
        SharedLook.forget()
        if case .chosen = outcome {
            if let copies { _ = try await confirmCopy(since: copies, runID: runID) }
            if let expected = paste?.copyVersion, expected != Copied.count { throw Clipboard.Unconfirmed() }
        } else {
            try paste?.checkPaste(Copied.count)
        }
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
        guard let window = VerifiedAXSession.frontTarget(front) else { return nil }
        return await WindowEyes.Watch.begin(window, ifReady: true)
    }

    /// Between plain keys there is nothing to look at, so a run of them goes out at typing speed and only the last is checked.
    private func press(_ keys: String, mayReplace: Bool, typesLater: Bool, isMidRun: Bool, isInCanvas: Bool, context: ToolContext) async throws -> (receipt: String, changed: Bool) {
        let runID = context.runID
        guard let front = await front(runID, orApp: true), let pid = front.processID else { throw Stopped(reason: Self.noWindow) }
        try await worker.leaveToType(keys, in: front.bundleID, context: context)
        let parsed = Keys.parse(keys)
        let selected = CursorText.selection(pid)
        if parsed?.erases == true { try mayLose(selected, mayReplace: mayReplace, runID: runID) }
        if parsed?.removes == true, selected == nil, !mayReplace, !typesLater, !isOwnDocument(runID), let objection = worker.observations.errand(runID: runID).objection(toRemovingIn: Keys.cursorRole(pid)), Leave.objects(objection, runID: runID) {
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
        // What a shortcut of macOS itself does, such as a screenshot, is not to be seen in the window in front.
        if screen == nil, let parsed, Keys.isForSystem(parsed), worker.observations.errand(runID: runID).seesPictures {
            PerfMark.write("do.system_key", runID: runID)
            screen = .main
        }
        let isEntering = parsed.map { ["return", "enter", "tab"].contains($0.name) } == true && worker.observations.errand(runID: runID).typed.last?.hasPrefix("=") == true && Keys.isInFormula(pid)
        let copies = Copied.count
        let paste = parsed?.pastes == true ? worker.observations.errand(runID: runID) : nil
        try paste?.checkPaste(copies)
        if let parsed { try await checkSendShortcut(parsed, in: front, context: context) }
        guard let parsed, Keys.send(parsed, to: pid, isAnywhere: screen != nil || Keys.isForSystem(parsed), pasteVersion: paste?.copyVersion) else {
            try paste?.checkPaste(Copied.count)
            throw Stopped(reason: Self.unpressable(keys, pid))
        }
        if isEntering { _ = try await Keys.enter(parsed, in: pid) }
        screen?.isUsed = true
        if let screen { worker.observations.saw(screen, runID: runID) }
        SharedLook.forget()
        PerfMark.write("do.key", runID: runID)
        worker.observations.acted(runID: runID)
        AppActionJournal.shared.record(AppActionEntry(appName: QuickPick.appName(front.bundleID ?? ""), summary: "pressed \(keys)", change: .irreversible), run: runID)
        if parsed.copies { return ("Pressed \(keys).\(try await confirmCopy(since: copies, runID: runID))", true) }
        func confirmedPaste() throws {
            if let expected = paste?.copyVersion, expected != Copied.count { throw Clipboard.Unconfirmed() }
        }
        guard !isMidRun else {
            try await Task.sleep(for: .milliseconds(30))
            try confirmedPaste()
            return ("Pressed \(keys).", true)
        }
        if Keys.isForSystem(parsed) {
            let copied = await Copied.note(since: copies, within: .milliseconds(500))
            return ("Pressed \(keys).\(copied.isEmpty ? " macOS itself answers that one, so what came of it isn't in this app." : copied)", false)
        }
        guard !isCanvas else {
            // A canvas shows what a key did as soon as it is done.
            var isSeen = false
            if let watch { isSeen = await watch.sawChange(within: .milliseconds(60)) } else { try await Task.sleep(for: .milliseconds(60)) }
            try confirmedPaste()
            return ("Pressed \(keys).\(isSeen ? "" : " \(Self.unseen)")", false)
        }
        let change = await changes(front, from: before, watch: watch, within: .milliseconds(250), runID: runID)
        try confirmedPaste()
        return ("Pressed \(keys).\(change == .none ? " \(Self.unseen)" : "")", change == .named)
    }

    /// An app that has just been opened can put the documents of last time in front of the new one, one after another.
    private func newDocument(_ context: ToolContext) async throws {
        let deadline = ContinuousClock.now + .seconds(3)
        while let text = CursorText.document(await front(context.runID)?.processID), text.contains(where: { $0.isLetter || $0.isNumber }) {
            guard ContinuousClock.now >= deadline else {
                try await Task.sleep(for: .milliseconds(40))
                continue
            }
            guard Leave.objects("new document \(text.prefix(60))", runID: context.runID) else { return }
            PerfMark.write("do.not_the_new_one", runID: context.runID)
            throw Stopped(reason: "the document in front isn't the new one. It already says “\(text.prefix(60))”, so nothing was typed. Make one with key cmd+n and then write. If the words do belong in this one, repeat the step.")
        }
    }

    /// Words must not land in a window that nobody has looked at. The answer to this says what is in front, so the next words may go there.
    private func mayType(in front: ScreenTargetHint, _ runID: UUID) throws {
        guard worker.observations.hasStrayed(to: front, runID: runID) else { return }
        PerfMark.write("do.another_window", runID: runID)
        throw Stopped(reason: "another window\(front.windowTitle.flatMap { $0.isEmpty ? nil : ", “\($0.prefix(60))”," } ?? "") came to the front by itself, so nothing was typed. Below is what is in front now. If the words belong there, send the step again. If not, bring the right window to the front first.")
    }

    /// Nil when the cursor isn't in a document.
    func write(_ text: String, documentOnly: Bool = false, mayReplace: Bool = false, isInField: Bool = false, context: ToolContext) async throws -> String? {
        if !isInField, worker.observations.errand(runID: context.runID).awaitsNew { try await newDocument(context) }
        guard let front = await front(context.runID), isInField || CursorText.document(front.processID) != nil, let window = VerifiedAXSession.frontTarget(front) else { return nil }
        try mayType(in: front, context.runID)
        try mayLose(CursorText.selection(front.processID), mayReplace: mayReplace, runID: context.runID)
        guard !documentOnly || !NativeDocumentInput.terminals.contains(front.bundleID ?? "") else { return nil }
        try await context.checkContinuation()
        guard let box = CursorText.Box(window.processID) else { return nil }
        let was = box.text, isUsers = worker.observations.errand(runID: context.runID).objection(toLosing: was) != nil
        defer { if !isUsers, let made = box.now(window.processID)?.text { worker.observations.filled(made, runID: context.runID) } }
        do {
            let isListed = !isInField && text.contains("\n") && (CursorText.isInList(front.processID) || CursorText.startsWithTitle(text, front.processID))
            guard try await isListed ? CursorText.typeLines(text, into: window, runID: context.runID) : CursorText.type(text, into: window, runID: context.runID) else { return nil }
        } catch let error as ScreenError {
            let now = box.now(window.processID)?.text
            guard let now, now != was, now.filter({ !$0.isWhitespace }) == text.filter({ !$0.isWhitespace }) else {
                throw Stopped(reason: "the words may not all have gone in. \(error.localizedDescription)\(now.map { " The box says “\($0.suffix(200))” now." } ?? "")")
            }
            PerfMark.write("do.wrote_in_new_box", runID: context.runID)
        }
        PerfMark.write("do.wrote", runID: context.runID)
        worker.observations.wrote(text, runID: context.runID)
        worker.observations.writes(in: front, runID: context.runID)
        return CursorText.receipt(text)
    }

    /// A form's box for a city or a person wants one of the things it offers chosen, and forgets words that are only typed.
    /// Nil when the box offers nothing, or the next step sees to it.
    private func takeOffered(_ text: String, notIn before: Set<String>, before next: OnePlan.Step, context: ToolContext) async throws -> String? {
        let wanted = PreparedText.key(text), runID = context.runID
        switch next {
        case .press(let name): guard !PreparedText.key(name).contains(wanted) else { return nil }
        case .type: break
        default: return nil
        }
        guard wanted.count > 1, let front = await front(runID), let pid = front.processID, let box = CursorText.choosing(pid) else { return nil }
        let limit = ContinuousClock.now + .milliseconds(450)
        var offers: [VerifiedControl] = []
        while offers.isEmpty, ContinuousClock.now < limit {
            try await Task.sleep(for: .milliseconds(40))
            SharedLook.forget()
            guard case .controls(let controls, _, _, _) = await SharedLook.open(front, runID: runID) else { continue }
            offers = controls.filter {
                let name = PreparedText.key($0.label)
                return name.contains(wanted) && !before.contains(name) && $0.frame.minY >= box.maxY - 4 && $0.frame.minY < box.maxY + 320 && $0.frame.minX < box.maxX && $0.frame.maxX > box.minX
            }
        }
        // Each is there once as a whole, and again as the words in it.
        let rows = offers.sorted { $0.label.count > $1.label.count }.reduce(into: [VerifiedControl]()) { rows, offer in
            if !rows.contains(where: { $0.frame.insetBy(dx: -2, dy: -2).contains(CGPoint(x: offer.frame.midX, y: offer.frame.midY)) }) { rows.append(offer) }
        }.sorted { $0.frame.minY < $1.frame.minY }
        guard !rows.isEmpty else { return nil }
        let begun = rows.filter { PreparedText.key($0.label).hasPrefix(wanted) }
        guard let one = rows.count == 1 ? rows.first : begun.count == 1 ? begun.first : nil else {
            return "That box offers \(rows.prefix(6).map { "“\($0.label.prefix(50))”" }.joined(separator: ", ")), and none is chosen."
        }
        let done = try await act([.press(one.label)], screenIsChanging: false, mayReplace: false, readsBack: false, context: context)
        PerfMark.write("do.took_offered", runID: runID)
        return done.receipt.replacing("Clicked ", with: "Chose ", maxReplacements: 1).replacing(" \(Self.unseen)", with: "")
    }

    private static let offersTimes = OSAllocatedUnfairLock<[String: Bool]>(initialState: [:])

    /// "Feed the cat tomorrow at 9:40" only gets that time in Reminders once the one it offers for those words is chosen.
    private func takeOfferedTime(_ text: String, context: ToolContext) async throws -> String? {
        let runID = context.runID
        guard text.count < 200, !text.contains("\n"), let front = await front(runID), let bundleID = front.bundleID, !AppTools.isBrowser(bundleID), Self.offersTimes.withLock({ $0[bundleID] }) != false,
              CursorText.document(front.processID) == nil, let window = VerifiedAXSession.frontTarget(front),
              let detector = try? NSDataDetector(types: NSTextCheckingResult.CheckingType.date.rawValue), case let whole = NSRange(text.startIndex..., in: text),
              let time = detector.firstMatch(in: text, range: whole), time.range.length < whole.length - 2 else { return nil }
        let limit = ContinuousClock.now + .milliseconds(1300)
        while ContinuousClock.now < limit {
            if let list = FloatingPiece.lists(over: window).first?.frame {
                SharedLook.forget()
                guard case .controls(let controls, let session, _, _) = await SharedLook.open(front, runID: runID), let listed = await session.panels().first(where: \.isPopover)?.controls else { continue }
                let offers = controls.filter { listed.contains($0.id) && $0.label.contains(where: \.isNumber) }
                guard !offers.isEmpty else {
                    try await Task.sleep(for: .milliseconds(40))
                    continue
                }
                guard Set(offers.map(\.label)).count == 1 else { return nil }
                Self.offersTimes.withLock { $0[bundleID] = true }
                for _ in 0..<3 {
                    // It moves along with the line it hangs from, and a click beside it only closes it.
                    var place: CGRect?, still = 0
                    while still < 4, ContinuousClock.now < limit + .seconds(1), let now = FloatingPiece.lists(over: window).first?.frame {
                        still = now == place ? still + 1 : 0
                        place = now
                        try await Task.sleep(for: .milliseconds(40))
                    }
                    guard let now = FloatingPiece.lists(over: window).first?.frame else { break }
                    // Its rows were read before it held still.
                    let row = offers[0].frame.offsetBy(dx: now.minX - list.minX, dy: now.minY - list.minY)
                    try await worker.withWorker(runID: runID, resources: targetResources(bundleID)) { _ in
                        try await context.checkContinuation()
                        try await RealPointer.click(at: CGPoint(x: row.midX, y: row.midY), times: 1)
                    }
                    worker.observations.acted(runID: runID)
                    SharedLook.forget()
                    let settled = ContinuousClock.now + .milliseconds(700)
                    while ContinuousClock.now < settled {
                        try await Task.sleep(for: .milliseconds(25))
                        guard FloatingPiece.lists(over: window).isEmpty, front.processID.flatMap(CursorText.inField) != text else { continue }
                        // While it closes, the app still takes Return for itself.
                        try await Task.sleep(for: .milliseconds(200))
                        PerfMark.write("do.took_offered_time", runID: runID)
                        return "Chose the time it offered for that, \(offers[0].label)."
                    }
                }
                return nil
            }
            try await Task.sleep(for: .milliseconds(40))
        }
        Self.offersTimes.withLock { $0[bundleID] = $0[bundleID] ?? false }
        return nil
    }

    /// Types a long text while the model is still writing it, a few words at a time. Nil when nothing was typed, because the cursor isn't
    /// in a document Perry can read back.
    private func writeAlong(_ feed: inout StepFeed, mayReplace: Bool, context: ToolContext) async throws -> (receipt: String, isShown: Bool)? {
        let runID = context.runID, deadline = ContinuousClock.now + WindowLook.settleLimit
        if worker.observations.errand(runID: runID).awaitsNew { try await newDocument(context) }
        while CursorText.document(await front(runID)?.processID) == nil {
            guard ContinuousClock.now < deadline, feed.isOpen, feed.steps.isEmpty else { return nil }
            try await Task.sleep(for: .milliseconds(30))
            try feed.refresh()
        }
        guard let began = await front(runID), let pid = began.processID else { return nil }
        try mayType(in: began, runID)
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
                guard let front = await front(runID), front.processID == pid, front.windowID == began.windowID,
                      let window = VerifiedAXSession.frontTarget(front), let box = CursorText.Box(pid),
                      try await NativeDocumentInput.insert(first, into: window) else { return nil }
                PerfMark.write("do.wrote_first", runID: runID)
                typed = first
                isWhole = isWhole && first.count == text.count
                guard let found = await CursorText.Cursor(pid, in: box) else { throw ScreenError.targetMismatch }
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
        worker.observations.writes(in: began, runID: runID)
        if isWhole { feed.removeFirst() }
        let isShown = cursor?.shows(typed) != false
        return (CursorText.receipt(typed) + (isShown ? "" : " \(Self.unread) check with screen.observe."), isShown)
    }

    private func leaveTable(_ runID: UUID) {
        guard let rows = worker.observations.errand(runID: runID).pastedRows, let pid = worker.observations.target(runID: runID)?.processID else { return }
        worker.observations.pasted(rows: nil, runID: runID)
        SheetTable.leave(rows, pid)
    }

    /// Some editors draw their own text and never say what it is. The words go in as keys, and the picture has to show the rest.
    private func typeUnchecked(_ text: String, isAtCursor: Bool, insists: Bool = false, context: ToolContext) async throws -> String? {
        guard let front = await front(context.runID), let pid = front.processID, let bundleID = front.bundleID else { return nil }
        try await context.checkContinuation()
        leaveTable(context.runID)
        let isAimed = isAtCursor || (Keys.cursorRole(pid).map(Keys.vague.contains) == true && worker.observations.errand(runID: context.runID).hasPlacedCursor)
        var note = ""
        if SheetTable.takes(bundleID), Keys.isInCanvas(pid), !Keys.isInFormula(pid), let table = SheetTable(text), try await table.paste(into: pid, texts: {
            SharedLook.forget()
            return if case .controls(let controls, _, _, _) = await SharedLook.open(front, runID: context.runID) { OnePlan.texts(controls) } else { [] }
        }) {
            PerfMark.write("do.pasted_table", runID: context.runID)
            worker.observations.pasted(rows: table.rowCount, runID: context.runID)
            note = (table.hasFormulas ? " Its formulas now count from the cell where the table went in, so they are about its own rows." : "") + " \(SheetTable.selected)"
        } else if !(try await Keys.type(text, to: pid, bundleID: bundleID, isAimed: isAimed, isInField: insists)) {
            PerfMark.write("do.no_cursor.\(Keys.cursorRole(pid) ?? "none")", runID: context.runID)
            return nil
        }
        SharedLook.forget()
        PerfMark.write("do.typed_unchecked", runID: context.runID)
        worker.observations.wrote(text, onCanvas: Keys.isInCanvas(pid) ? front.windowID : nil, runID: context.runID)
        worker.observations.writes(in: front, runID: context.runID)
        AppActionJournal.shared.record(AppActionEntry(appName: QuickPick.appName(bundleID), summary: "typed “\(text.prefix(60))”", change: .irreversible), run: context.runID)
        return "\(CursorText.receipt(text))\(note) \(Self.unread) check with screen.observe."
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

    /// Everyone knows what the address bar is. Safari calls it "smart search field" and Chrome "Address and search bar".
    static func addressBar(_ name: String, among controls: [VerifiedControl], in window: ScreenWindowTarget) -> String? {
        guard name.wholeMatch(of: #/(?i)(?:the )?(?:(?:browser'?s? )?(?:address|url|location|web address)(?: and search)?(?: (?:bar|field|box))?|omnibox)/#) != nil,
              SpotRunner.called(name, in: controls).isEmpty, AppTools.isBrowser(window.bundleID) else { return nil }
        return controls.first { VerifiedPlan.isField($0.role) && $0.enabled && $0.frame.minY < window.y + 100 }?.label
    }

    /// "Juniper Lane in Search products", where that is a box in this window, and "The cat in the hat", where it isn't.
    private func fieldNamed(atEndOf text: String, runID: UUID) async -> (words: String, field: String)? {
        guard text.utf8.count <= 300, let match = text.wholeMatch(of: #/(?i)["“]?(.+?)["”]?\s+(?:in|into|in the|into the)\s+["“]?([^"”]{3,60}?)["”]?(?:\s+(?:field|box))?/#),
              let front = await front(runID), case .controls(let controls, _, _, _) = await SharedLook.open(front, runID: runID) else { return nil }
        let fields = controls.filter { VerifiedPlan.isBox($0.role) && $0.enabled && PreparedText.key($0.label) == PreparedText.key(String(match.2)) }
        return fields.count == 1 ? (String(match.1), fields[0].label) : nil
    }

    /// `isAtCursor` when the model has already put the cursor where the words go, so there is no box to look for by name.
    private func act(_ steps: [OnePlan.Step], screenIsChanging: Bool, isAtCursor: Bool = false, since window: Int64? = nil, from place: CursorText.Place? = nil, after last: OnePlan.Step? = nil, mayReplace: Bool, readsBack: Bool, context: ToolContext) async throws -> (receipt: String, count: Int, isChecked: Bool, writing: Written?) {
        if case .type(let text) = steps[0], let named = await fieldNamed(atEndOf: text, runID: context.runID) {
            let (receipt, count, isChecked, writing) = try await act([.press(named.field), .type(named.words)], screenIsChanging: screenIsChanging, since: window, after: last, mayReplace: mayReplace, readsBack: readsBack, context: context)
            guard count == 1 else { return (receipt, 1, isChecked, writing) }
            let typed = try await act([.type(named.words)], screenIsChanging: true, isAtCursor: true, since: window, after: .press(named.field), mayReplace: mayReplace, readsBack: readsBack, context: context)
            return ("\(receipt) \(typed.receipt)", 1, typed.isChecked, typed.writing)
        }
        var steps = steps, goal = Self.goal(steps), isAtCursor = isAtCursor
        let runID = context.runID, pressedIn = window, clock = ContinuousClock(), busyUntil = clock.now + Keys.patience(worker.observations.target(runID: runID)?.processID, WindowLook.busyLimit)
        let began = clock.now
        var started = clock.now, hasRevealed = false, hasTicked = false, writing: Task<WindowEyes.Writing?, Never>?
        // What the last call did can still be on its way when this one begins.
        let mayStillCome = screenIsChanging || worker.observations.errand(runID: runID).actedAt.map { clock.now - $0 < WindowLook.settleLimit } == true
        func isDrawing(_ front: ScreenTargetHint) -> Bool { front.processID.flatMap(WindowFeed.lastDrawn).map { clock.now - $0 < .milliseconds(200) } == true }
        func photograph(_ front: ScreenTargetHint) -> Task<WindowEyes.Writing?, Never>? {
            guard readsBack else { return nil }
            return Task {
                await Self.camera(front, runID: runID).map { WindowEyes.Writing(camera: $0, before: $1) }
            }
        }
        var readableSince: ContinuousClock.Instant?, canvas: (window: Int64?, since: ContinuousClock.Instant)?, isText = false, isDimmed = false, namesakes = 0, alike = "", near: [String] = []
        /// Pressed where it is instead of through its app, as a person would.
        func pressInPlace(_ name: String, called: String? = nil) async throws -> (receipt: String, count: Int, isChecked: Bool, writing: Written?) {
            try await worker.leave(toPress: SpotRunner.numbered(name)?.name ?? name, in: worker.observations.target(runID: runID)?.bundleID, context: context)
            SharedLook.forget()
            if let front = await front(runID), case .controls(let controls, let session, let window, _) = await SharedLook.open(front, runID: runID),
               case let meant = SpotRunner.called(name, in: controls).filter({ $0.enabled && $0.role != "AXStaticText" }), meant.count == 1 {
                let isPressed = try await worker.withWorker(runID: runID, resources: targetResources(window.bundleID)) { _ in
                    try await context.checkContinuation()
                    return await session.pressCovered(meant[0])
                }
                if isPressed == true {
                    worker.observations.acted(runID: runID)
                    SharedLook.forget()
                    return ("Clicked \(called ?? name).", 1, false, nil)
                }
            }
            let done = try await spots.run([Spot(clicking: name)], isFresh: false, context: context)
            PerfMark.write("do.pressed_in_place", runID: runID)
            return ("Clicked \(called ?? name).\(done.last?.contains(SpotRunner.unchanged) == true ? " \(Self.unseen)" : "")", 1, false, nil)
        }
        while true {
            try Task.checkCancellation()
            guard let front = await front(runID, within: WindowLook.settleLimit) else { throw Stopped(reason: Self.noWindow, isWithoutWindow: true) }
            if case .type = steps[0] { try mayType(in: front, runID) }
            // Words without a box named go where the last ones went, and not into the first box of a sidebar.
            if !isAtCursor, case .type = steps[0], front.windowID != nil, front.windowID == worker.observations.errand(runID: runID).canvas, let pid = front.processID, Keys.isInCanvas(pid) { isAtCursor = true }
            if case .type(let text) = steps[0], NativeDocumentInput.terminals.contains(front.bundleID ?? "") {
                try await worker.leaveToType(text, in: front.bundleID, context: context)
                if let receipt = try await typeUnchecked(text, isAtCursor: true, context: context) { return (receipt, 1, false, nil) }
            }
            if case .type(let text) = steps[0], let words = DateWords(text), DateBox.hasCursor(front.processID), case .controls(_, let session, let window, _) = await SharedLook.open(front, runID: runID), let box = await session.dateAtCursor() {
                return try await setDate(box, words, count: 1, session: session, window: window, context: context)
            }
            if case .type(let text) = steps[0], let receipt = try await write(text, mayReplace: mayReplace, context: context) { return (receipt, 1, true, nil) }
            if case .type(let text) = steps[0], text.contains(" "), isAtCursor, let pid = front.processID, Keys.isInList(pid), clock.now - started >= Self.cursorLimit - .milliseconds(120), Leave.objects("list \(text.prefix(40))", runID: runID) {
                PerfMark.write("do.only_a_list", runID: runID)
                throw Stopped(reason: "nothing here took the cursor, so “\(text.prefix(40))” would only have searched the list. Make the new item or open the one to change first, with its button or its menu command.", needsPicture: true)
            }
            if case .type(let text) = steps[0], isAtCursor, let pid = front.processID, Keys.isInList(pid), clock.now - started >= (text.contains(" ") ? Self.cursorLimit : Self.listLimit), let receipt = try await typeUnchecked(text, isAtCursor: true, context: context) { return (receipt, 1, false, nil) }
            if case .type(let text) = steps[0], CursorText.floating(front.processID) != nil, let receipt = try await write(text, isInField: true, context: context) { return (receipt, 1, true, nil) }
            // The last step put the cursor in a box for the words, as Find and Go to Folder do.
            if case .type(let text) = steps[0], screenIsChanging, place?.hasLeft(forBoxIn: front.processID) == true, let receipt = try await write(text, isInField: true, context: context) { return (receipt, 1, true, nil) }
            // A sheet or a page that has just opened with the cursor in it. Reading its names first can take seconds and says nothing about the cursor.
            let isNewCanvas = if !isAtCursor, screenIsChanging, case .type = steps[0], front.windowID != window, let pid = front.processID { Keys.isInCanvas(pid) } else { false }
            let view = isAtCursor || isNewCanvas ? .unavailable : await SharedLook.open(front, runID: runID)
            if case .controls(let controls, let session, let window, _) = view {
                readableSince = readableSince ?? clock.now
                if case .press(let name) = steps[0], let bar = Self.addressBar(name, among: controls, in: window), bar != name { (steps[0], goal) = (.press(bar), Self.goal([.press(bar)] + steps.dropFirst())) }
                if case .press(let name) = steps[0], let slid = try await slide(name, steps.dropFirst().first, among: controls, session: session, window: window, context: context) { return slid }
                // The tick box that turns a date on, with the date's own box of the same name only there once it is.
                if case .press(let name) = steps[0], case .type(let text)? = steps.dropFirst().first, DateWords(text) != nil, case let called = SpotRunner.called(name, in: controls),
                   called.count(where: { $0.role == "AXCheckBox" }) == 1, called.allSatisfy({ ["AXCheckBox", "AXStaticText"].contains($0.role) }), clock.now - started < WindowLook.settleLimit {
                    if !hasTicked, await session.withValues(called, for: { $0.role == "AXCheckBox" }).contains(where: { $0.role == "AXCheckBox" && $0.value == "0" }) {
                        _ = try await act([.press(name)], screenIsChanging: screenIsChanging, since: pressedIn, after: last, mayReplace: mayReplace, readsBack: false, context: context)
                    }
                    if !hasTicked { (hasTicked, started) = (true, clock.now) }
                    SharedLook.forget()
                    try await view.waitForUpdate(runID: runID)
                    continue
                }
                if case .press(let name) = steps[0], let set = try await setDate(name, steps.dropFirst().first, among: controls, session: session, window: window, context: context) { return set }
                let batch = OnePlan.batch(steps, goal: goal, in: controls, isAsked: true)
                if case .press(let name) = steps[0] {
                    let called = SpotRunner.called(name, in: controls)
                    var reachable = called.filter { $0.enabled && $0.role != "AXStaticText" }
                    // A page can leave the last card open under the new one. Only what is on top can be meant.
                    if reachable.count > 1, case let seen = await session.onTop(reachable), !seen.isEmpty, seen.count < reachable.count { reachable = seen }
                    // A page often has the same link twice, on a picture and on the words beside it.
                    if reachable.count > 1, await session.leadToTheSame(reachable) { reachable = [reachable[0]] }
                    // Each row has its own, and the one meant is in the row being written in.
                    if reachable.count > 1, Leave.matter(of: name) == nil, let at = CursorText.fieldFrame(front.processID), !at.isEmpty,
                       case let beside = reachable.filter({ abs($0.frame.midY - at.midY) <= max($0.frame.height, at.height) / 2 }), beside.count == 1 { reachable = beside }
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
                    // An open menu is what is being answered, whatever else on the page has the same name.
                    if case let items = reachable.filter({ $0.role == "AXMenuItem" }), items.count == 1 { reachable = items }
                    // "Starred" in the sidebar, and a star that is on in every row.
                    if reachable.count > 2, Leave.matter(of: name) == nil, case let others = reachable.filter({ !["AXCheckBox", "AXRadioButton"].contains($0.role) }), others.count == 1 { reachable = others }
                    // A form in a PDF answers that it was pressed, and stays as it was.
                    if reachable.count == 1, !VerifiedPlan.isBox(reachable[0].role), await session.isOnPaper(reachable[0]) { return try await pressInPlace(SpotRunner.numbered(name, reachable[0], in: controls), called: name) }
                    namesakes = reachable.count
                    if namesakes > 1 { alike = SpotRunner.told(reachable, among: controls) }
                    near = called.isEmpty ? SpotRunner.near(name, in: controls) : []
                    if batch == nil, reachable.count == 1 {
                        let target = reachable[0]
                        let done = try await pressInPlace(SpotRunner.numbered(name, target, in: controls), called: name)
                        if VerifiedPlan.isBox(target.role), let pid = front.processID, try await !CursorText.arrives(in: target.frame, pid) { await session.placeCursor(in: target) }
                        return done
                    }
                }
                // Only something that has the name within its own is on screen, and the very thing can be further down the page.
                if !hasRevealed, case .press(let name) = steps[0], SpotRunner.numbered(name) == nil, case let wanted = PreparedText.key(name), batch != nil || namesakes > 0, !controls.contains(where: { PreparedText.key($0.label) == wanted || $0.value.map { PreparedText.key($0) == wanted } == true }) {
                    hasRevealed = true
                    if await session.reveal(name, onlyExact: true) == 1 {
                        PerfMark.write("do.revealed_exact", runID: runID)
                        SharedLook.forget()
                        continue
                    }
                }
                if !hasRevealed, batch == nil, case .press(let name) = steps[0], clock.now - started >= (mayStillCome ? Self.revealAfter : .zero), await !session.isComing(), SpotRunner.called(name, in: controls).isEmpty {
                    let count = await session.reveal(name)
                    if count > 1 { throw Stopped(reason: "\(count) things further down or up on this page are called \(name). Say which, counted from the top of the page, as in press \(name) #2.", needsPicture: true) }
                    hasRevealed = true
                    if count == 1 {
                        PerfMark.write("do.revealed", runID: runID)
                        SharedLook.forget()
                        continue
                    }
                }
                if batch == nil, clock.now < busyUntil, clock.now - began < WindowLook.pageLimit, await session.isComing() { (started, readableSince) = (clock.now, clock.now) }
                // The cursor is in another box than the one that would be the best guess, as in the first name of a new contact beside a search box.
                if batch?.isGuess == true, case .type(let text) = steps[0], let guess = batch?.fields.first, let at = CursorText.fieldFrame(front.processID), !at.isEmpty,
                   case let boxes = controls.filter({ VerifiedPlan.isBox($0.role) && $0.frame.contains(CGPoint(x: at.midX, y: at.midY)) }), !boxes.contains(where: { $0.label == guess || VerifiedPlan.isAddressBar($0) }),
                   let receipt = try await write(text, isInField: true, context: context) {
                    PerfMark.write("do.typed_where_cursor_was", runID: runID)
                    return (receipt, 1, true, nil)
                }
                // The new line that was just asked for takes the cursor a moment later, and until then it is still in the search box.
                if batch?.isGuess == true, case .press(let name)? = last, let place, CursorText.isInField(front.processID), !place.hasLeft(forBoxIn: front.processID), clock.now - started < .milliseconds(1500),
                   !SpotRunner.called(name, in: controls).contains(where: { VerifiedPlan.isBox($0.role) }) {
                    SharedLook.forget()
                    try await view.waitForUpdate(runID: runID)
                    continue
                }
                // What was pressed can be opening a window of its own for the words, while the old one still offers its search box.
                if batch?.isGuess == true, case .press(let name)? = last, front.windowID == pressedIn, !CursorText.isInField(front.processID) {
                    if clock.now - started < WindowLook.settleLimit {
                        SharedLook.forget()
                        try await view.waitForUpdate(runID: runID)
                        continue
                    }
                    if Leave.objects("no box after \(name)", runID: runID) {
                        PerfMark.write("do.no_box_yet", runID: runID)
                        throw Stopped(reason: "\(name) has put the cursor in no box, and what it opens may still be on its way. If the words belong in a box that is here already, name it: type <text> into <box>.", needsPicture: true)
                    }
                }
                if let batch {
                    // A panel hasn't the focus, so a Return after the words would land in the window behind it.
                    if let text = batch.typed, let field = batch.fields.first, batch.count == 2, let box = controls.first(where: { $0.label == field && VerifiedPlan.isBox($0.role) }), await session.panels().contains(where: { !$0.isPopover && $0.controls.contains(box.id) }) {
                        guard let typed = try await typeByHand(text, into: box, of: session, pressing: { try await pressInPlace($0) }, context: context) else { throw Stopped(reason: "\(field) took no words.", needsPicture: true) }
                        return (typed, batch.count, false, nil)
                    }
                    guard let values = batch.fields.isEmpty ? [:] : await values(batch.fields, session: session) else {
                        guard clock.now - started < WindowLook.settleLimit else { return try await pressInPlace(steps[0].name) }
                        SharedLook.forget()
                        try await view.waitForUpdate(runID: runID)
                        continue
                    }
                    if let wanted = batch.typed, batch.fields.contains(where: { values[$0] == wanted }) { return (batch.receipt, batch.count, true, nil) }
                    for field in controls where field.role == "AXTextField.AXTextArea" && batch.fields.contains(field.label) { try mayLose(values[field.label], mayReplace: mayReplace, runID: runID) }
                    if let text = batch.typed, let field = batch.fields.first, let box = controls.first(where: { $0.label == field && VerifiedPlan.isBox($0.role) }), case let isOnPaper = await session.isOnPaper(box), isOnPaper || VerifiedPlan.typedRoles.contains(box.role) {
                        guard let typed = try await typeByHand(text, into: box, of: session, pressing: { try await pressInPlace($0) }, context: context) else { throw Stopped(reason: "\(field) took no words.", needsPicture: true) }
                        return (typed, batch.count, true, nil)
                    }
                    let call = ToolCall(id: UUID().uuidString, name: VerifiedPlanTool.name, arguments: .object(["steps": .array(batch.wire)]))
                    let preparation = VerifiedAXSession.LocalPreparation(window: window, session: session, callID: call.id, values: values)
                    SharedLook.forget()
                    worker.observations.prepare(preparation, runID: runID)
                    let result: ToolResult, before = batch.count < steps.count ? await WindowEyes.Watch.begin(window, ifReady: true) : nil
                    do { result = try await VerifiedPlanTool(worker: worker, trustsPicture: batch.count == steps.count).run(call, context: context) } catch let error as VerifiedPlanError {
                        // An app that is opening something can miss a question or move a box about, and nothing was sent.
                        if [.actionFailed, .valueMismatch, .readFailed, .labelMissing].contains(error.reason), error.verified == 0, !error.possibleSideEffect, clock.now - started < WindowLook.settleLimit {
                            PerfMark.write("do.again", runID: runID)
                            SharedLook.forget()
                            try await view.waitForUpdate(runID: runID)
                            continue
                        }
                        if error.reason != .nothingChanged, !error.possibleSideEffect, error.verified > 0, error.verified < batch.count, batch.found.count == batch.count, batch.wire.count == batch.count {
                            return (batch.found.prefix(error.verified).compactMap { if case .press(let name) = $0 { "Clicked \(name)." } else { nil } }.joined(separator: " "), error.verified, true, nil)
                        }
                        if let text = batch.typed, let field = batch.fields.first, error.reason != .nothingChanged, error.verified == 0, !error.possibleSideEffect, let box = controls.first(where: { $0.label == field }),
                           let typed = try await typeByHand(text, into: box, of: session, pressing: { try await pressInPlace($0) }, context: context) { return (typed, batch.count, false, nil) }
                        if error.reason != .nothingChanged, error.verified == 0, !error.possibleSideEffect, case .press(let name) = steps[0] { return try await pressInPlace(name) }
                        guard error.reason == .nothingChanged, let index = error.step, index < batch.count, batch.found.count == batch.wire.count, batch.wire.count == batch.count else {
                            let names = batch.found.compactMap { if case .press(let name) = $0 { name } else { nil } }
                            guard names.count == batch.wire.count, names.indices.contains(error.verified) else { throw Stopped(reason: "\(batch.receipt) \(error.description)", hasActed: true) }
                            throw Stopped(reason: names.prefix(error.verified).map { "Clicked \($0). " }.joined() + "\(names[error.verified]) was pressed, but Perry couldn't tell whether that worked. See in the window whether it did.", hasActed: true)
                        }
                        // A map or a drawing changes without any name changing, and an option can be on already. What does neither may still be on
                        // its way, and the next steps would land in the wrong window.
                        let receipt = batch.found.prefix(index + 1).compactMap { if case .press(let name) = $0 { "Clicked \(name)." } else { nil } }.joined(separator: " ") + " \(Self.unseen)" + (await state(after: batch, index, among: controls, session: session))
                        let isChoice = batch.wire[index].arrayValue?.last?.stringValue.map { ["AXRadioButton", "AXCheckBox", "AXRow", "AXPopUpButton", "AXCell", "AXMenuItem"].contains($0) } == true
                        var goesOn = steps.count == index + 1 || steps[index + 1] == steps[index] || isChoice
                        if !goesOn, case .wait = steps[index + 1] { goesOn = true }
                        // What comes next is in this window already, so nothing had to open for it.
                        let isHere = if !goesOn, case .press(let next) = steps[index + 1] { SpotRunner.called(next, in: controls).contains { $0.enabled && $0.role != kAXStaticTextRole } } else { false }
                        // An app can take a second to begin on it.
                        let limit = isHere ? clock.now + .milliseconds(300) : started + WindowLook.settleLimit
                        while !goesOn, clock.now < limit {
                            goesOn = await before?.hasChanged() == true || EnvironmentProbe.frontmostTarget().windowID != front.windowID
                            if !goesOn { try await view.waitForUpdate(runID: runID) }
                        }
                        guard goesOn || isHere else { throw Stopped(reason: "\(receipt) The steps after that were not done.", needsPicture: true, hasActed: true) }
                        return (receipt, index + 1, false, nil)
                    }
                    guard !result.isError else { throw Stopped(reason: Self.text(result)) }
                    return (batch.receipt + (await state(after: batch, batch.wire.count - 1, among: controls, session: session)), batch.count, true, nil)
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
                if case .type(let text) = steps[0], CursorText.isInField(front.processID) {
                    if let receipt = try await write(text, isInField: true, context: context) { return (receipt, 1, true, nil) }
                    if let receipt = try await typeUnchecked(text, isAtCursor: true, insists: true, context: context) { return (receipt, 1, false, nil) }
                }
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
                if namesakes > 1, case .press(let name) = steps[0] { throw Stopped(reason: "\(namesakes) things here are called \(name). Say which, counted from the top, as in press \(name) #2, or click it in the picture. \(alike)", needsPicture: true) }
                // Some pages and lists say that everything in them is dimmed, and take a click all the same.
                if isDimmed, case .press(let name) = steps[0], let done = try? await pressInPlace(name), !done.receipt.hasSuffix(Self.unseen) {
                    PerfMark.write("do.pressed_dimmed", runID: runID)
                    return done
                }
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
                if case .press(let name) = steps[0], let window = VerifiedAXSession.frontTarget(front) {
                    let count = await SpotRunner.places(of: name, in: window).count
                    if count == 1 { return try await pressInPlace(name) }
                    if count > 1 { throw Stopped(reason: "the picture says \(name) in \(count) places. Say which, counted from the top, as in press \(name) #2, or click it in the picture.", needsPicture: true) }
                }
                if case .type(let text) = steps[0], let pid = front.processID {
                    guard !Keys.isInPassword(pid) else { throw Stopped(reason: Self.unpressable("", pid)) }
                    if isAtCursor || !Leave.objects("no cursor \(front.windowID ?? 0)", runID: runID), let receipt = try await typeUnchecked(text, isAtCursor: true, insists: true, context: context) { return (receipt, 1, false, nil) }
                }
                if case .press(let name) = steps[0], let app = AppTools.app(called: name), PreparedText.key(QuickPick.shownName(app)) == PreparedText.key(name) {
                    PerfMark.write("do.opened_app_by_press", runID: runID)
                    return (try await open(name, context: context), 1, true, nil)
                }
                throw Stopped(reason: readableSince == nil && !isAtCursor ? "Perry can't read this window by name." : Self.missing(steps[0]) + (near.isEmpty ? "" : " Nearest by name: \(near.map { "[\($0)]" }.joined(separator: " "))."), needsPicture: true)
            }
            SharedLook.forget()
            try await view.waitForUpdate(runID: runID)
        }
    }

    /// Some boxes drop what they are given at once, and keep what is typed into them.
    private func typeByHand(_ text: String, into box: VerifiedControl, of session: VerifiedAXSession, pressing press: (String) async throws -> (receipt: String, count: Int, isChecked: Bool, writing: Written?), context: ToolContext) async throws -> String? {
        // A page puts the cursor in a box when asked. Pressing its name can land on the words beside it.
        let isInPage = box.role.hasPrefix("AXTextField."), isOnPaper = await session.isOnPaper(box)
        if isInPage, !isOnPaper { await session.placeCursor(in: box) }
        let isThere = if isInPage, !isOnPaper, let pid = await front(context.runID)?.processID { try await CursorText.arrives(in: box.frame, pid) } else { false }
        if !isThere { _ = try await press(box.label) }
        guard let pid = await front(context.runID)?.processID else { return nil }
        if try await !CursorText.arrives(in: box.frame, pid) { await session.placeCursor(in: box) }
        if try await !CursorText.arrives(in: box.frame, pid) {
            // A panel can answer that it took the click and leave the cursor in the document behind it.
            PerfMark.write("do.real_click_for_cursor", runID: context.runID)
            try await context.checkContinuation()
            try await RealPointer.click(at: CGPoint(x: box.frame.midX, y: box.frame.midY), times: 1)
            guard try await CursorText.arrives(in: box.frame, pid) else { return nil }
        }
        // The box a PDF says has the cursor is replaced by one to write in a moment later.
        if isOnPaper { try await Task.sleep(for: .milliseconds(AppTools.isBrowser(await front(context.runID)?.bundleID ?? "") ? 300 : 100)) }
        var receipt: String?
        for attempt in 0..<3 {
            if let all = Keys.parse("cmd+a") { _ = Keys.send(all, to: pid) }
            // A page can still be selecting what was there when the first letter comes, and that letter is lost.
            if attempt > 0 { try await Task.sleep(for: .milliseconds(80)) }
            receipt = try await typeUnchecked(text, isAtCursor: true, insists: true, context: context)
            // Keys sent on the heels of a click can be lost on the way.
            guard receipt != nil, try await !CursorText.holds(text, pid) else { break }
        }
        guard let receipt else { return nil }
        PerfMark.write("do.typed_by_hand", runID: context.runID)
        if isInPage, CursorText.says(text, pid) { return CursorText.receipt(text) }
        if isInPage, let shown = CursorText.shown(pid), !shown.isEmpty, text.hasSuffix(shown) || text.hasPrefix(shown) { return "Clicked \(box.label). Typed “\(text)”, and the box says only “\(shown)”." }
        return "Clicked \(box.label). \(receipt)"
    }

    /// Nil when the name isn't a date's, or nothing is to be typed into it.
    private func setDate(_ name: String, _ next: OnePlan.Step?, among controls: [VerifiedControl], session: VerifiedAXSession, window: ScreenWindowTarget, context: ToolContext) async throws -> (receipt: String, count: Int, isChecked: Bool, writing: Written?)? {
        guard case .type(let text)? = next else { return nil }
        let called = controls.filter { PreparedText.key($0.label) == PreparedText.key(SpotRunner.numbered(name)?.name ?? name) }, dates = called.filter { $0.role == DateBox.role }
        guard let box = SpotRunner.called(name, in: dates).first, called.allSatisfy({ ["AXStaticText", "AXCheckBox", DateBox.role].contains($0.role) }) else { return nil }
        guard let words = DateWords(text) else { throw Stopped(reason: "\(name) is a date box\(box.value.map { $0.isEmpty ? "" : " that says \($0)" } ?? ""). To change it: type 1 January 2027, 10:45 into \(name), or only the day or only the time.") }
        return try await setDate(box, words, count: 2, session: session, window: window, context: context)
    }

    private func setDate(_ box: VerifiedControl, _ words: DateWords, count: Int, session: VerifiedAXSession, window: ScreenWindowTarget, context: ToolContext) async throws -> (receipt: String, count: Int, isChecked: Bool, writing: Written?) {
        guard box.enabled else { throw Stopped(reason: "\(box.label) is dimmed right now. Something else has to be done or chosen first.", needsPicture: true) }
        let runID = context.runID
        let now = try await worker.withWorker(runID: runID, resources: targetResources(window.bundleID)) { _ in
            try await context.checkContinuation()
            onActuation?(CGPoint(x: box.frame.midX, y: box.frame.midY), box.label)
            return try await session.setDate(box.id, to: words) { worker.observations.acted(runID: runID) }
        }
        SharedLook.forget()
        PerfMark.write("do.set_date", runID: runID)
        guard let now else { throw Stopped(reason: "\(box.label) went away.") }
        AppActionJournal.shared.record(AppActionEntry(appName: QuickPick.appName(window.bundleID), summary: "set \(box.label)", change: .irreversible), run: runID)
        guard now.isRight else { throw Stopped(reason: "\(box.label) didn't take that. It says \(now.told.isEmpty ? "nothing" : now.told).", needsPicture: true, hasActed: true) }
        return ("Set \(box.label) to \(now.told).", count, true, nil)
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

    private static let nameLimit: Duration = .milliseconds(400), revealAfter: Duration = .milliseconds(200), cursorLimit: Duration = .milliseconds(700), listLimit: Duration = .milliseconds(60), canvasLimit: Duration = .milliseconds(150)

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
        return Dictionary(read.filter { VerifiedPlan.isBox($0.role) && labels.contains($0.label) }.map { ($0.label, $0.value ?? "") }) { first, _ in first }
    }
}
