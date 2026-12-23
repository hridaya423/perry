import CoreGraphics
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
        press <name of a button, tab, checkbox, link or list row, or of a column to sort by it; for a menu button or pop-up, press it, then press the choice, in the same call>
        write <text> (goes where the cursor is, which in a new document, note, sheet or graph is already the right place, so don't click first; it may have several lines, and in a spreadsheet each \
        line goes in the next cell down)
        type <text> into <field name> (replaces what is there; a search or address field also runs it)
        menu <menu> > <command>
        key <Return, Tab, F3, a shortcut such as cmd+b, or a plain key such as g or numpad 7 where the app takes keys as commands; key down 3 times repeats it>
        click <x>,<y> (a place in the latest picture, only for what has no name; also doubleclick, rightclick, and shift click or cmd click to select more)
        scroll down 5
        chase <x>,<y> 30 times (clicks that thing, then again at once wherever it turns up next, as in a reaction game)
        press and click take 10 times at the end as well.
        No steps reads the window. Stops at the first step it can't do and says what is there instead. If the steps finish \
        everything the user asked, put one short sentence for them in say and the task ends: say what is done, never what comes \
        next. say is "" if any part of the request is left, or if they asked something you haven't read yet.
        """,
        inputSchema: .object([
            "type": .string("object"),
            "properties": .object([
                "steps": .object(["type": .string("array"), "items": .object(["type": .string("string")]), "maxItems": .number(24)]),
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

    // MARK: Reading the steps

    private static let maxTextBytes = 40_000

    static func parse(_ text: String) -> [OnePlan.Step]? {
        let text = text.trimmingCharacters(in: .whitespacesAndNewlines)
        if text.utf8.count <= 300, let spot = Spot(text) { return [.spot(spot)] }
        if let match = text.wholeMatch(of: #/(?i)((?:click|tap|press)\s.{1,200}?),?\s+(\d{1,2})\s+times/#), let count = Int(match.2), (1...50).contains(count), let once = parse(String(match.1)) {
            return Array(repeating: once, count: count).flatMap(\.self)
        }
        guard let match = text.wholeMatch(of: #/(?is)(open|press|click|select|choose|tap|type|write|menu|key|hotkey)\s+(.+)/#) else { return nil }
        let isText = ["type", "write"].contains(match.1.lowercased())
        guard text.utf8.count <= (isText ? maxTextBytes : 2000) else { return nil }
        var rest = String(match.2).trimmingCharacters(in: .whitespaces)
        switch match.1.lowercased() {
        case "open": return [.open(plain(rest))]
        case "type", "write":
            // Some models escape a line break twice. In code, which has quotes of its own, \n can be meant.
            if !rest.contains("\n"), !plain(rest).contains("\"") { rest = rest.replacing("\\n", with: "\n").replacing("\\t", with: "\t") }
            // Or its quotes, though a string within a string keeps its own.
            if let words = unescaped(rest) { return [.type(words)] }
            guard match.1.lowercased() == "type" else { return [.type(plain(rest))] }
            let whole = plain(rest)
            guard whole == rest || whole.contains(where: { "\"“”".contains($0) }) else { return [.type(whole)] }
            // The words can hold "into" as well, so the last one names the field.
            guard let split = rest.range(of: " into ", options: [.backwards, .caseInsensitive]) else { return [.type(plain(rest))] }
            return [.press(plain(String(rest[split.upperBound...]))), .type(plain(String(rest[..<split.lowerBound])))]
        case "menu": return [.menu(plain(rest))]
        case "key", "hotkey": return Keys.presses(plain(rest))?.map { .key($0) }
        default:
            // The number is from the list of controls, and the name says the same thing for longer.
            if let numbered = rest.wholeMatch(of: #/\[?\d{1,5}\]?[:\s]\s*(\p{L}{2}.*)/#), rest.contains(#/^\[?\d+\]?:|^\[/#) { rest = String(numbered.1) }
            return [.press(plain(rest))]
        }
    }

    /// "click 12" means the control numbered 12 in the view the model has just read, unless something there is called 12.
    static func numbered(_ name: String, in seen: AgentObservationStore.Snapshot?, sawLatest: Bool) -> Spot? {
        guard let seen, let live = seen.live, let number = LiveRows.number(name), number.view == nil, !seen.liveNames.values.contains(String(number.row)),
              seen.liveControl(name, sawLatest: sawLatest) != nil else { return nil }
        return Spot("click \(live.id):\(number.row)")
    }

    static func told(_ step: OnePlan.Step) -> String { goal([step]) }

    static func unreadable(_ text: String) -> String {
        "can't read the step \"\(text.prefix(80))\". Start each step with open, press, write, type, menu, key, click, scroll or chase."
    }

    /// Perry's own plan, all in one call. It was made before any of its windows opened, so what it says at the end is told to the
    /// user only where Perry can read the result.
    static func planned(_ steps: [OnePlan.Step], say: String?) -> QuickPick.Choice {
        .init(call: ToolCall(id: UUID().uuidString, name: name, arguments: .object([
            "steps": .array(steps.map { .string(told($0)) }), "say": .string(say ?? ""), "planned": .bool(true),
        ])), receipt: "", preparation: nil)
    }

    private static func unescaped(_ text: String) -> String? {
        guard let match = text.wholeMatch(of: #/(?s)"((?:[^"\\]|\\.)*\\"(?:[^"\\]|\\.)*)"/#) else { return nil }
        return String(match.1).replacing(#/\\(["\\])/#) { $0.1 }
    }

    static func plain(_ text: String) -> String {
        for (open, close) in [("\"", "\""), ("“", "”"), ("<", ">")] where text.count > 2 && text.hasPrefix(open) && text.hasSuffix(close) {
            return String(text.dropFirst().dropLast())
        }
        return text
    }

    // MARK: Running them

    struct Stopped: Error {
        let reason: String
        /// Set when the user's own words would go. The call may allow that further on.
        var losesText = false
        /// The control may be there without a name.
        var needsPicture = false
        var hasActed = false
        var isWithoutWindow = false
    }

    func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
        guard !context.unattended else { return .text(call.id, "ui.do needs the user's own window in front. Use screen.observe.", isError: true) }
        if let draft = context.draft { return try await run(StepFeed(call: call, draft: draft), context: context) }
        var steps: [OnePlan.Step] = []
        for text in call.arguments["steps"]?.arrayValue?.compactMap(\.stringValue) ?? [] {
            guard let step = Self.parse(text) else { return .text(call.id, "ui.do: \(Self.unreadable(text)) Nothing was done.", isError: true) }
            steps += step
        }
        return try await run(StepFeed(steps, call: call), context: context)
    }

    func run(_ given: StepFeed, context: ToolContext, screenIsChanging wasChanging: Bool = false, isAtCursor startsAtCursor: Bool = false, isMidway: Bool = false) async throws -> ToolResult {
        var feed = given, isAtCursor = startsAtCursor
        let call = given.call, runID = context.runID, wasAsked = feed.isOpen || !feed.steps.isEmpty
        var mayReplace = feed.call.arguments["replaces"]?.boolValue == true, wasOpened = false, last: OnePlan.Step?
        var receipts: [String] = [], isProven = true, screenIsChanging = wasChanging, watch: WindowEyes.Watch?
        let target = await EnvironmentProbe.frontmostTarget(), began = target.windowID
        if wasAsked { await EnvironmentProbe.raiseFocusedWindow(target) }
        var lastWindow = began, isDrawn = false, written: [Written?] = []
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
                if feed.isOpen {
                    // On a fast host the rest is a few milliseconds away, and steps that go together are quicker done together.
                    if feed.steps.count == 1, last == nil { try await Task.sleep(for: .milliseconds(15)); try feed.refresh() }
                    // Whether a style is for what was written or for what comes next depends on what comes next.
                    if Self.isStyle(step) { try await feed.waitForEnd() }
                }
                try await context.checkContinuation()
                let count = receipts.count
                if count == 0, case .press(let name) = step, let spot = Self.numbered(name, in: worker.observations.snapshot(runID: runID), sawLatest: context.sawLatestResult) {
                    feed.replaceFirst(with: .spot(spot))
                    continue
                }
                if feed.steps.count == 1, feed.isOpen || FinishClaim.sentence(feed.call.arguments) != nil, Self.isCommand(step), let window = await front(runID).flatMap({ VerifiedAXSession.frontTarget($0) }) {
                    watch = await WindowEyes.Watch.begin(window)
                }
                defer { if receipts.count > count { worker.observations.did(receipts[count], runID: runID) } }
                let pressedIn = lastWindow
                lastWindow = await EnvironmentProbe.frontmostTarget().windowID
                do {
                    switch step {
                    case .menu(let path):
                        let (receipt, changed) = try await choose(path, mayReplace: mayReplace, typesLater: Self.types(feed.steps.dropFirst()), runID: runID)
                        receipts.append(receipt)
                        isProven = changed
                        feed.removeFirst()
                    case .key(let keys):
                        let next: OnePlan.Step? = feed.steps.dropFirst().first
                        // In a document the next words wait their turn behind the key.
                        let isMidRun = switch next {
                        case .key(let following): following == keys || Keys.parse(keys)?.isPlain == true
                        case .type: Keys.parse(keys)?.isPlain == true && CursorText.document(worker.observations.target(runID: runID)?.processID) != nil
                        default: false
                        }
                        let (receipt, changed) = try await press(keys, mayReplace: mayReplace, typesLater: Self.types(feed.steps.dropFirst()), isMidRun: isMidRun, isInCanvas: isDrawn, runID: runID)
                        receipts.append(receipt)
                        isProven = changed
                        feed.removeFirst()
                    case .open(let app):
                        receipts.append(try await open(app, context: context))
                        (isProven, wasOpened) = (true, true)
                        feed.removeFirst()
                    case .spot(let spot) where spot.action == .chase:
                        receipts.append(try await chase(spot, context: context))
                        (isProven, isDrawn) = (false, self.isDrawn(runID))
                        feed.removeFirst()
                    case .spot:
                        let spots = feed.steps.prefix(UIStepsExecutor.maxSpots).prefix { if case .spot(let spot) = $0 { spot.action != .chase } else { false } }.compactMap { if case .spot(let spot) = $0 { spot } else { nil } }
                        let result = try await UIStepsExecutor(worker: worker, onActuation: onActuation).run(spots, isFresh: receipts.isEmpty, beforeKeys: Self.isKeys(feed.steps.dropFirst(spots.count).first), callID: call.id, context: context)
                        let hasView = result.content.contains { if case .image = $0 { true } else { false } }
                        feed.removeFirst(spots.count)
                        try feed.refresh()
                        // It came with the window as it is now, so there is nothing left to look at.
                        if result.isError || (hasView && feed.steps.isEmpty && !feed.isOpen) {
                            let before = receipts.isEmpty ? [] : [ModelContentPart.text("Done: \(receipts.joined(separator: " "))")]
                            receipts += spots.map(\.receipt)
                            return ToolResult(callID: call.id, content: before + result.content, isError: result.isError)
                        }
                        receipts.append(hasView ? spots.map(\.receipt).joined(separator: " ") : Self.text(result))
                        (isProven, isDrawn, isAtCursor) = (false, self.isDrawn(runID), spots.last?.action != .scroll)
                    case .press, .type:
                        let named = feed.steps.prefix { switch $0 { case .press, .type: true; case .open, .menu, .key, .spot: false } }
                        let (receipt, count, checked, typed) = try await act(Array(named), screenIsChanging: screenIsChanging, isAtCursor: isAtCursor && Self.types(named.prefix(1)), since: pressedIn, mayReplace: mayReplace, readsBack: readsBack, context: context)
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
            let done = receipts.isEmpty ? (stopped.hasActed ? "" : "Nothing was done.\n") : "Done: \(receipts.joined(separator: " "))\n"
            let view = await Self.look(observations: worker.observations, runID: runID, screenIsChanging: !stopped.isWithoutWindow && (!receipts.isEmpty || stopped.hasActed))
            return await answer("\(done)\(done.isEmpty ? "It" : "Then it") stopped: \(stopped.reason)\n\n", view, needsPicture: stopped.needsPicture || isAtCursor, isError: true, call: call, context: context)
        }
        // More steps follow, and the last of them brings the window.
        if isMidway { return .text(call.id, receipts.joined(separator: " ")) }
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
            let shown = !isCanvas && say.contains(where: \.isNumber) ? await Self.look(observations: worker.observations, runID: runID, screenIsChanging: true).shown : []
            if OnePlan.isBorneOut(say, goal: receipts.joined(separator: " "), by: shown) {
                guard let open = worker.observations.markFinished(callID: call.id, text: say, afterActing: true, runID: runID) else {
                    return .text(call.id, "Done: \(receipts.joined(separator: " "))")
                }
                objection = open + "\n\n"
            }
        }
        if objection.isEmpty, Self.types([last].compactMap(\.self)[...]), let shortfall = worker.observations.errand(runID: runID).shortfall {
            objection = "The task is still open: \(shortfall)\n\n"
        }
        // The picture comes with a list of the controls, and nothing else in a canvas has a name.
        let view = wasAsked && isCanvas && worker.observations.errand(runID: runID).seesPictures ? View(text: "", isReadable: false)
            : await Self.look(observations: worker.observations, runID: runID, screenIsChanging: wasAsked)
        // The names in a new window seldom say enough to go on: its documents, templates and drawings mostly have none.
        let isNew = wasAsked && (view.window.map { $0.windowID != began } ?? false || isCanvas)
        let commands = wasOpened ? MenuCommand.listing(await MenuCommand.entries(await front(runID)?.processID), maxBytes: 2500) : ""
        return await answer((wasAsked ? "Done: \(receipts.joined(separator: " "))\n\n" : "") + objection, view,
                            commands: commands.isEmpty ? "" : "\nIts menu commands, for menu steps:\n\(commands)", needsPicture: isAtCursor || !isProven || isNew,
                            isError: !wasAsked && !view.isReadable, call: call, context: context)
    }

    /// The window as it is now: its picture, and its names where it has any.
    func show(_ told: String, isError: Bool, wantsNames: Bool = false, call: ToolCall, context: ToolContext) async -> ToolResult {
        let isUnnamed = isDrawn(context.runID) && !(wantsNames && !WindowEyes.isBlind(worker.observations.target(runID: context.runID)?.bundleID))
        let view = isUnnamed ? View(text: "", isReadable: false) : await Self.look(observations: worker.observations, runID: context.runID, screenIsChanging: true)
        return await answer(told, view, needsPicture: true, isError: isError, call: call, context: context)
    }

    /// Everything that matters in such a window is in its picture, and listing its controls can take seconds.
    private func isDrawn(_ runID: UUID) -> Bool {
        let front = worker.observations.target(runID: runID)
        return WindowEyes.isBlind(front?.bundleID) || front?.processID.map(Keys.isInCanvas) == true
    }

    /// Where names won't do, the picture comes along, so the model needn't spend a turn asking for it.
    private func answer(
        _ told: String, _ view: View, commands: String = "", needsPicture: Bool = false, isError: Bool, call: ToolCall, context: ToolContext
    ) async -> ToolResult {
        var seen: [ModelContentPart]?
        if needsPicture || !view.isReadable, view.hasWindow, worker.observations.errand(runID: context.runID).seesPictures {
            seen = await photograph(context.runID, isFrozen: view.isFrozen)
            if seen == nil { seen = try? await observeFront(worker: worker, context: context) }
        }
        if let seen {
            PerfMark.write("do.pictured", runID: context.runID)
            let told = told.replacing("\(Self.unread) check with screen.observe.", with: "\(Self.unread) check it in the picture below.")
            return ToolResult(callID: call.id, content: [.text(told + (view.isReadable || view.isFrozen ? view.text + commands + "\n\nAlso," : "The window now:" + commands))] + seen, isError: isError && !told.isEmpty)
        }
        return .text(call.id, told + view.text + commands, isError: isError)
    }

    /// A window that is still opening moves under the camera.
    static func camera(_ front: ScreenTargetHint, runID: UUID) async -> (WindowCamera, CGImage)? {
        var front = front, isFound = false
        for _ in 0..<8 where !Task.isCancelled {
            let window = VerifiedAXSession.frontTarget(front)
            isFound = window != nil
            if let window, let camera = try? await WindowCamera.open(window, titleMustMatch: false), let shot = await camera.shot() { return (camera, shot) }
            try? await Task.sleep(for: .milliseconds(25))
            front = await EnvironmentProbe.frontmostTarget()
        }
        PerfMark.write(isFound ? "do.no_photograph" : "do.no_window_to_photograph", runID: runID)
        return nil
    }

    /// The driver lists every control along with its picture, which takes a sheet seconds. To see that the work is done, the picture will do.
    private func photograph(_ runID: UUID, isFrozen: Bool = false) async -> [ModelContentPart]? {
        PerfMark.write("do.looked", runID: runID)
        let actedAt = worker.observations.errand(runID: runID).actedAt
        if !isFrozen, let pid = worker.observations.target(runID: runID)?.processID { await Keys.awaken(pid, orDrawnSince: actedAt) }
        PerfMark.write("do.awake", runID: runID)
        guard let front = await front(runID), let (camera, first) = await Self.camera(front, runID: runID) else { return nil }
        // An app needs a moment to show what it was told, and a window that hasn't started to change looks just as still as one that is done.
        if let acted = actedAt { try? await Task.sleep(until: acted + Self.replyTime) }
        PerfMark.write("do.focused", runID: runID)
        let (image, taken) = await camera.stillShot() ?? (first, .now)
        let window = camera.target
        let fitted = ModelImage.limitingLongEdge(image)
        guard let data = ModelImage.jpeg(fitted, quality: 0.85), let sent = ModelImage.jpeg(fitted, quality: ModelImage.sentQuality) else { return nil }
        let observations = worker.observations
        observations.store(AgentObservationStore.Snapshot(
            index: ElementIndex(elements: [], prefix: observations.nextIDPrefix(runID: runID)), window: window, screenshotData: data,
            windowBoundsAX: CGRect(x: window.x, y: window.y, width: window.width, height: window.height),
            imageSize: CGSize(width: fitted.width, height: fitted.height), driverScale: window.width > 0 ? Double(image.width) / window.width : 1
        ), runID: runID)
        PerfMark.write("do.photographed", runID: runID)
        return [.text("this is its picture, taken \(observations.age(at: taken, runID: runID) ?? "just now"). If it shows the work done, answer now without looking again. If not, click takes pixels from it."), .image(data: sent, mimeType: "image/jpeg")]
    }

    private func chase(_ spot: Spot, context: ToolContext) async throws -> String {
        let observations = worker.observations, runID = context.runID
        guard let point = spot.point, let seen = observations.snapshot(runID: runID), let size = seen.imageSize, size.width > 0,
              let front = await front(runID), seen.window.map({ $0.windowID == front.windowID }) ?? true, let (camera, image) = await Self.camera(front, runID: runID) else {
            throw Stopped(reason: "chase needs a place in a picture of the window in front.", needsPicture: true)
        }
        let window = camera.target, scale = Double(image.width) / size.width, times = min(max(spot.amount ?? 20, 1), Chase.maxClicks)
        guard let chase = Chase(at: CGPoint(x: point.x * scale, y: point.y * scale), in: image) else {
            throw Stopped(reason: "there is nothing at \(Int(point.x)),\(Int(point.y)) that stands out from what is around it. Aim at a part of the thing that is all one color.", needsPicture: true)
        }
        await EnvironmentProbe.raiseFocusedWindow(front)
        guard await WindowEyes.Target.isUncovered(CGPoint(x: window.x + point.x / size.width * window.width, y: window.y + point.y / size.width * window.width), in: window) else {
            throw Stopped(reason: "something covers that place, or it is not one to click over and over.", needsPicture: true)
        }
        let (hits, reason) = try await worker.withWorker(runID: runID, resources: targetResources(window.bundleID)) { _ in
            try await chase.run(in: window, times: times, context: context) { onActuation?($0, nil) }
        }
        observations.acted(runID: runID)
        SharedLook.forget()
        guard hits > 0 else { throw Stopped(reason: "nothing like the thing at \(Int(point.x)),\(Int(point.y)) could be told apart from everything else on the window, so nothing was clicked.", needsPicture: true) }
        AppActionJournal.shared.record(AppActionEntry(appName: QuickPick.appName(window.bundleID), summary: "clicked \(hits) times", change: .irreversible), run: runID)
        return "Clicked it \(hits) \(hits == 1 ? "time" : "times"), wherever it was." + (reason.map { " " + $0 } ?? "")
    }

    private func open(_ app: String, context: ToolContext) async throws -> String {
        let launch = QuickPick.launch("open \(app)")
        let call = launch?.call ?? ToolCall(id: UUID().uuidString, name: AppTools.launchName, arguments: .object(["name": .string(app)]))
        guard let executor = AppTools().executors.first else { throw Stopped(reason: "apps can't be opened here.") }
        let result = try await executor.run(call, context: context)
        SharedLook.forget()
        guard !result.isError else { throw Stopped(reason: "no app called \"\(app)\" was found.") }
        return launch?.receipt ?? "Opened \(app)."
    }

    /// Menu commands and shortcuts do one known thing. A plain key can do anything, so what it did has to be looked at.
    private static func isCommand(_ step: OnePlan.Step) -> Bool {
        switch step {
        case .menu: true
        case .key(let keys): Keys.parse(keys)?.isPlain == false
        case .open, .press, .type, .spot: false
        }
    }

    private static func isStyle(_ step: OnePlan.Step) -> Bool {
        switch step {
        case .menu(let path): !CursorText.styles.isDisjoint(with: MenuCommand.words(path.components(separatedBy: MenuCommand.separator).last ?? path))
        case .key(let keys): Keys.parse(keys)?.style != nil
        case .open, .press, .type, .spot: false
        }
    }

    private static func isKeys(_ step: OnePlan.Step?) -> Bool { switch step { case .key, .type: true; default: false } }
    private static func types(_ steps: ArraySlice<OnePlan.Step>) -> Bool { steps.contains { if case .type = $0 { true } else { false } } }

    /// "Write it, then make it bold" means the words just written. With nothing selected, bold would only be for whatever is typed next.
    private func selectWritten(for command: [String], typesLater: Bool, pid: pid_t, runID: UUID) -> Bool {
        guard !typesLater, !CursorText.styles.isDisjoint(with: command), CursorText.select(worker.observations.errand(runID: runID).typed, pid) else { return false }
        PerfMark.write("do.styled_written", runID: runID)
        return true
    }

    /// Typing, pasting and deleting all take away what is selected.
    private func mayLose(_ text: String?, mayReplace: Bool, runID: UUID) throws {
        guard !mayReplace, let objection = worker.observations.errand(runID: runID).objection(toLosing: text) else { return }
        PerfMark.write("do.kept_text", runID: runID)
        throw Stopped(reason: objection, losesText: true)
    }

    func choose(_ path: String, mayReplace: Bool = false, typesLater: Bool = false, runID: UUID) async throws -> (receipt: String, changed: Bool) {
        guard let front = await front(runID, orApp: true), let pid = front.processID else { throw Stopped(reason: "no window Perry may use is in front.") }
        if let last = MenuCommand.words(path.components(separatedBy: MenuCommand.separator).last ?? path).first, ["cut", "paste", "delete", "clear"].contains(last) {
            try mayLose(CursorText.selection(pid), mayReplace: mayReplace, runID: runID)
        }
        let name = path
        let isStyling = selectWritten(for: MenuCommand.words(path.components(separatedBy: MenuCommand.separator).last ?? path), typesLater: typesLater, pid: pid, runID: runID)
        defer { if isStyling { CursorText.deselect(pid) } }
        let before = if case .controls(let controls, _, _, _) = await SharedLook.open(front, runID: runID) { Self.names(controls) } else { [String]() }
        let outcome = await MenuCommand.choose(path, pid: pid)
        SharedLook.forget()
        switch outcome {
        case .chosen(let title):
            PerfMark.write("do.menu", runID: runID)
            AppActionJournal.shared.record(AppActionEntry(appName: QuickPick.appName(front.bundleID ?? ""), summary: "chose “\(title.prefix(60))”", change: .irreversible), run: runID)
            // A new document can take a second to open, and the next step would otherwise land in the old one.
            let opens = ["new", "create", "add", "open"].contains(MenuCommand.words(title).first)
            if await changes(front, from: before, within: .milliseconds(opens ? 1500 : 250), runID: runID) { return ("Chose \(name).", true) }
            return ("Chose \(name). \(Self.unseen)", false)
        case .dimmed: throw Stopped(reason: "\(name) is dimmed right now.")
        case .missing(let titles): throw Stopped(reason: "there is no menu command \(name). There is: \(titles.joined(separator: ", ")).")
        case .busy: throw Stopped(reason: "the app isn't answering, so \(name) wasn't chosen.")
        case .refused: throw Stopped(reason: "\(name) can't be chosen this way.")
        }
    }

    private static let noTerminal = "Perry never types or presses keys in a terminal, however it is asked. Use the app that shows this instead, or tell the user what you couldn't find out."

    private static let unread = "Perry can't read it back here, so"

    /// Only names are compared, so this can't say that nothing happened.
    private static let unseen = "(No name changed, as with colour, style, selection or zoom.)"

    private func changes(_ front: ScreenTargetHint, from before: [String], within limit: Duration, runID: UUID) async -> Bool {
        let deadline = ContinuousClock.now.advanced(by: limit)
        while ContinuousClock.now < deadline, !Task.isCancelled {
            if let now = await self.front(runID), now.windowID != front.windowID || now.windowTitle != front.windowTitle { return true }
            if await names(front, runID: runID) != before { return true }
            try? await Task.sleep(for: .milliseconds(15))
        }
        return false
    }

    /// Between plain keys there is nothing to look at, so a run of them goes out at typing speed and only the last is checked.
    private func press(_ keys: String, mayReplace: Bool, typesLater: Bool, isMidRun: Bool, isInCanvas: Bool, runID: UUID) async throws -> (receipt: String, changed: Bool) {
        guard let front = await front(runID, orApp: true), let pid = front.processID else { throw Stopped(reason: "no window Perry may use is in front.") }
        guard !NativeDocumentInput.terminals.contains(front.bundleID ?? "") else { throw Stopped(reason: Self.noTerminal) }
        let parsed = Keys.parse(keys)
        let selected = CursorText.selection(pid)
        if parsed?.erases == true { try mayLose(selected, mayReplace: mayReplace, runID: runID) }
        if parsed?.removes == true, selected == nil, !mayReplace, !typesLater, let objection = worker.observations.errand(runID: runID).objection(toRemovingIn: Keys.cursorRole(pid)) {
            PerfMark.write("do.kept_selection", runID: runID)
            throw Stopped(reason: objection)
        }
        let isStyling = selectWritten(for: parsed?.style.map { [$0] } ?? [], typesLater: typesLater, pid: pid, runID: runID)
        defer { if isStyling { CursorText.deselect(pid) } }
        // A drawing or a sheet has no names that a key would change, and an app busy with one can take seconds to give them.
        let isCanvas = isInCanvas || WindowEyes.isBlind(front.bundleID) || Keys.isInCanvas(pid)
        let before = isMidRun || isCanvas ? [] : await names(front, runID: runID)
        guard let parsed, Keys.send(parsed, to: pid) else { throw Stopped(reason: "\(keys) can't be pressed here.") }
        SharedLook.forget()
        PerfMark.write("do.key", runID: runID)
        AppActionJournal.shared.record(AppActionEntry(appName: QuickPick.appName(front.bundleID ?? ""), summary: "pressed \(keys)", change: .irreversible), run: runID)
        guard !isMidRun else {
            try await Task.sleep(for: .milliseconds(30))
            return ("Pressed \(keys).", true)
        }
        guard !isCanvas else {
            try await Task.sleep(for: .milliseconds(60))
            return ("Pressed \(keys). \(Self.unseen)", false)
        }
        let changed = await changes(front, from: before, within: .milliseconds(250), runID: runID)
        return ("Pressed \(keys).\(changed ? "" : " \(Self.unseen)")", changed)
    }

    /// Nil when the cursor isn't in a document.
    func write(_ text: String, mayReplace: Bool = false, isInField: Bool = false, context: ToolContext) async throws -> String? {
        guard let front = await front(context.runID), isInField || CursorText.document(front.processID) != nil, let window = VerifiedAXSession.frontTarget(front) else { return nil }
        try mayLose(CursorText.selection(front.processID), mayReplace: mayReplace, runID: context.runID)
        try await context.checkContinuation()
        do {
            guard try await CursorText.type(text, into: window, runID: context.runID) else { return nil }
        } catch let error as ScreenDriverError {
            throw Stopped(reason: "the words may not all have gone in. \(error.localizedDescription)")
        }
        PerfMark.write("do.wrote", runID: context.runID)
        worker.observations.wrote(text, runID: context.runID)
        return WriteTool.receipt(text)
    }

    /// Types a long text while the model is still writing it, a few words at a time. Nil when nothing was typed, because the cursor isn't
    /// in a document Perry can read back.
    private func writeAlong(_ feed: inout StepFeed, mayReplace: Bool, context: ToolContext) async throws -> (receipt: String, isShown: Bool)? {
        let runID = context.runID, deadline = ContinuousClock.now + Self.settleLimit
        while CursorText.document(await front(runID)?.processID) == nil {
            guard ContinuousClock.now < deadline, feed.isOpen, feed.steps.isEmpty else { return nil }
            try await Task.sleep(for: .milliseconds(30))
            try feed.refresh()
        }
        guard let pid = await front(runID)?.processID else { return nil }
        try mayLose(CursorText.selection(pid), mayReplace: mayReplace, runID: runID)
        let undo = AppUndoCapture([.init(operation: .typeText(text: "", target: nil), point: nil, label: nil)], pid: pid)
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
                let plain = StepFeed.wholeWords(String(text.prefix { !"'\"-.".contains($0) })), first = plain.isEmpty ? text : plain
                guard let front = await front(runID), front.processID == pid, let window = VerifiedAXSession.frontTarget(front),
                      try await NativeDocumentInput.perform(.typeText(text: first, target: nil), target: window, sessionID: runID.uuidString) != nil else { return nil }
                PerfMark.write("do.wrote_first", runID: runID)
                typed = first
                isWhole = isWhole && first.count == text.count
                guard let found = CursorText.Cursor(pid) else { throw ScreenDriverError.targetMismatch }
                cursor = found
            }
        } catch {
            undo.record(runID: runID, succeeded: false)
            SharedLook.forget()
            if !typed.isEmpty { worker.observations.wrote(typed, runID: runID) }
            guard let error = error as? ScreenDriverError else { throw error }
            throw Stopped(reason: "it typed as far as “\(typed.suffix(60))”, and the words after that may not have gone in. \(error.localizedDescription)", hasActed: true)
        }
        undo.record(runID: runID, succeeded: true)
        SharedLook.forget()
        PerfMark.write("do.wrote_along", runID: runID)
        worker.observations.wrote(typed, runID: runID)
        if isWhole { feed.removeFirst() }
        let isShown = cursor?.shows(typed) != false
        return (WriteTool.receipt(typed) + (isShown ? "" : " \(Self.unread) check with screen.observe."), isShown)
    }

    /// Some editors draw their own text and never say what it is. The words go in as keys, and the picture has to show the rest.
    private func typeUnchecked(_ text: String, isAtCursor: Bool, context: ToolContext) async throws -> String? {
        guard let front = await front(context.runID), let pid = front.processID, let bundleID = front.bundleID else { return nil }
        try await context.checkContinuation()
        guard try await Keys.type(text, to: pid, bundleID: bundleID, isAimed: isAtCursor) else {
            PerfMark.write("do.no_cursor.\(Keys.cursorRole(pid) ?? "none")", runID: context.runID)
            return nil
        }
        SharedLook.forget()
        PerfMark.write("do.typed_unchecked", runID: context.runID)
        worker.observations.wrote(text, runID: context.runID)
        AppActionJournal.shared.record(AppActionEntry(appName: QuickPick.appName(bundleID), summary: "typed “\(text.prefix(60))”", change: .irreversible), run: context.runID)
        return "\(WriteTool.receipt(text)) \(Self.unread) check with screen.observe."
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
    private func act(_ steps: [OnePlan.Step], screenIsChanging: Bool, isAtCursor: Bool = false, since window: Int64? = nil, mayReplace: Bool, readsBack: Bool, context: ToolContext) async throws -> (receipt: String, count: Int, isChecked: Bool, writing: Written?) {
        let runID = context.runID, clock = ContinuousClock(), goal = Self.goal(steps), busyUntil = clock.now + Self.busyLimit
        var started = clock.now, writing: Task<WindowEyes.Writing?, Never>?
        func photograph(_ front: ScreenTargetHint) -> Task<WindowEyes.Writing?, Never>? {
            guard readsBack else { return nil }
            return Task {
                await Self.camera(front, runID: runID).map { WindowEyes.Writing(camera: $0, before: $1) }
            }
        }
        var readableSince: ContinuousClock.Instant?, canvas: (window: Int64?, since: ContinuousClock.Instant)?, isRefused = false
        while true {
            try Task.checkCancellation()
            guard let front = await front(runID, within: Self.settleLimit) else { throw Stopped(reason: "no window Perry may use is in front.", isWithoutWindow: true) }
            if case .type = steps[0], NativeDocumentInput.terminals.contains(front.bundleID ?? "") { throw Stopped(reason: Self.noTerminal) }
            if case .type(let text) = steps[0], let receipt = try await write(text, mayReplace: mayReplace, context: context) { return (receipt, 1, true, nil) }
            // A sheet or a page that has just opened with the cursor in it. Reading its names first can take seconds and says nothing about the cursor.
            let isNewCanvas = if !isAtCursor, screenIsChanging, case .type = steps[0], front.windowID != window, let pid = front.processID { Keys.isInCanvas(pid) } else { false }
            if !isAtCursor, !isNewCanvas, case .controls(let controls, let session, let window, _) = await SharedLook.open(front, runID: runID) {
                readableSince = readableSince ?? clock.now
                if case .press(let name) = steps[0], PreparedText.isSensitive(name) || SpokenSteps.isConsequential(name) {
                    isRefused = controls.count { PreparedText.key($0.label) == PreparedText.key(name) } == 1
                }
                if let batch = OnePlan.batch(steps, goal: goal, in: controls) {
                    let values = batch.fields.isEmpty ? [:] : try await values(batch.fields, session: session)
                    if let wanted = batch.typed, batch.fields.contains(where: { values[$0] == wanted }) { return (batch.receipt, batch.count, true, nil) }
                    for field in controls where field.role == "AXTextArea" && batch.fields.contains(field.label) { try mayLose(values[field.label], mayReplace: mayReplace, runID: runID) }
                    let call = ToolCall(id: UUID().uuidString, name: VerifiedPlanTool.name, arguments: .object(["steps": .array(batch.wire)]))
                    let preparation = VerifiedAXSession.LocalPreparation(window: window, session: session, callID: call.id, values: values)
                    SharedLook.forget()
                    worker.observations.store(.init(index: ElementIndex(elements: []), window: window, localPlan: preparation), runID: runID)
                    let result: ToolResult
                    do { result = try await VerifiedPlanTool(worker: worker).run(call, context: context) } catch let error as VerifiedPlanError {
                        // An app that is opening a window can miss a question, and nothing was sent.
                        if error.reason == .actionFailed, error.verified == 0, !error.possibleSideEffect, clock.now - started < Self.settleLimit {
                            PerfMark.write("do.again", runID: runID)
                            SharedLook.forget()
                            try await Task.sleep(for: .milliseconds(30))
                            continue
                        }
                        guard error.reason == .nothingChanged, let index = error.step, index < batch.count, batch.found.count == batch.wire.count, batch.wire.count == batch.count else {
                            throw Stopped(reason: "\(batch.receipt) \(error.description)", hasActed: true)
                        }
                        // A map or a drawing changes without any name changing. The same press again is safe, and anything else waits for a look.
                        let receipt = batch.found.prefix(index + 1).compactMap { if case .press(let name) = $0 { "Clicked \(name)." } else { nil } }.joined(separator: " ") + " \(Self.unseen)"
                        guard steps.count == index + 1 || steps[index + 1] == steps[index] else { throw Stopped(reason: "\(receipt) The steps after that were not done.", needsPicture: true, hasActed: true) }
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
            guard !isCanvasReady, screenIsChanging, clock.now - started < (isAtCursor ? Self.cursorLimit : Self.settleLimit), readableSince.map({ clock.now - $0 < Self.nameLimit }) ?? true else {
                if !isCanvasReady, clock.now < busyUntil, let pid = front.processID, !Keys.isAnswering(pid) {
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
                if isRefused { throw Stopped(reason: "\(Self.goal([steps[0]])) is there, but Perry won't do it by name, because it may send, delete, pay or lose something. If the user asked for it, click its place in the picture.", needsPicture: true) }
                throw Stopped(reason: readableSince == nil && !isAtCursor ? "Perry can't read this window by name." : Self.missing(steps[0]), needsPicture: true)
            }
            SharedLook.forget()
            try await Task.sleep(for: .milliseconds(30))
        }
    }

    private static let nameLimit: Duration = .milliseconds(400), cursorLimit: Duration = .milliseconds(700), canvasLimit: Duration = .milliseconds(150), busyLimit: Duration = .seconds(12)
    private static let replyTime: Duration = .milliseconds(100)
    static let settleLimit: Duration = .milliseconds(1500), listLimit: Duration = .seconds(2)

    static func goal(_ steps: [OnePlan.Step]) -> String {
        steps.map { step in
            switch step {
            case .open(let name): "open \(name)"
            case .press(let name): "press \(name)"
            case .type(let text): "type \(text)"
            case .menu(let path): "menu \(path)"
            case .key(let keys): "key \(keys)"
            case .spot(let spot): spot.told
            }
        }.joined(separator: ", ")
    }

    private static func missing(_ step: OnePlan.Step) -> String {
        switch step {
        case .press(let name): "no single control you can use here is called \"\(name)\"." + (LiveRows.number(name) == nil ? "" : " Numbers only hold for the list they came with, and as the first step. Use its name, or its pixels.")
        case .type: "the cursor isn't in anything Perry can type into. Press a field or document first, or name the field."
        case .open(let name), .menu(let name), .key(let name): "\"\(name)\" was not found."
        case .spot(let spot): "\(spot.told) can't be done here."
        }
    }

    private static func text(_ result: ToolResult) -> String {
        result.content.compactMap { if case .text(let text) = $0 { text } else { nil } }.joined(separator: " ")
    }

    // MARK: Looking

    /// An app with no window open still takes menus and keys.
    private func front(_ runID: UUID, within limit: Duration = .zero, orApp: Bool = false) async -> ScreenTargetHint? {
        await Self.front(worker.observations, runID, within: limit, orApp: orApp)
    }

    /// Between closing one window and opening the next an app can have none at all, so an absent window gets a moment to come,
    /// and longer from an app too busy opening it to answer.
    static func front(_ observations: AgentObservationStore?, _ runID: UUID, within limit: Duration = .zero, orApp: Bool = false) async -> ScreenTargetHint? {
        let deadline = ContinuousClock.now.advanced(by: limit), busyUntil = ContinuousClock.now.advanced(by: limit > .zero ? max(limit, busyLimit) : .zero)
        var front = await EnvironmentProbe.frontmostTarget()
        while front.windowID == nil, !Task.isCancelled,
              ContinuousClock.now < deadline || (ContinuousClock.now < busyUntil && front.processID.map(Keys.isAnswering) == false) {
            try? await Task.sleep(for: .milliseconds(20))
            front = await EnvironmentProbe.frontmostTarget()
        }
        guard front.windowID != nil || (orApp && front.processID != nil), !TrustGuard().isWindowBlocked(WindowContext(appBundleID: front.bundleID ?? "", title: front.windowTitle ?? "")) else { return nil }
        observations?.setTarget(front, runID: runID)
        WindowFeed.follow(front)
        return front
    }

    private func names(_ front: ScreenTargetHint, runID: UUID) async -> [String] {
        guard case .controls(let controls, _, _, _) = await VerifiedAXSession.open(front, runID: runID, budget: QuickPick.readLimit) else { return [] }
        return Self.names(controls)
    }

    private static func names(_ controls: [VerifiedControl]) -> [String] { OnePlan.rows(controls) + OnePlan.texts(controls) }

    private func values(_ labels: Set<String>, session: VerifiedAXSession) async throws -> [String: String] {
        guard let read = try? await session.read(valueLabels: labels, budget: QuickPick.readLimit) else { throw Stopped(reason: "the box could not be read.") }
        return Dictionary(read.filter { VerifiedPlan.isField($0.role) && labels.contains($0.label) }.map { ($0.label, $0.value ?? "") }) { first, _ in first }
    }

    struct View {
        let text: String
        var shown: [String] = []
        var isReadable = true
        /// The app has stopped answering anyone, and waiting for it didn't help.
        var isFrozen = false
        var hasWindow = true
        var window: ScreenWindowTarget?

        /// A picture adds about 200 ms to an answer, so it stays behind when the words on screen will do.
        func willDo(for goal: String) -> Bool {
            isReadable && text.utf8.count >= 300 && goal.firstMatch(of: Self.appearance) == nil
        }

        private static let appearance = #/(?i)\b(?:looks?|looking|see|seeing|pictures?|images?|photos?|colou?rs?|icons?|logos?|shapes?|drawings?|charts?|graphs?|maps?|diagrams?|design|layout|screenshots?|wearing|faces?|visible|video|describe|this|these)\b/#
    }

    /// What the window holds, once it has stopped changing.
    static func look(observations: AgentObservationStore? = nil, runID: UUID = UUID(), screenIsChanging: Bool, waitsForList: Bool = true) async -> View {
        let clock = ContinuousClock(), listDeadline = clock.now + (waitsForList ? listLimit : .zero), busyUntil = clock.now + (screenIsChanging ? busyLimit : .seconds(1))
        var deadline = clock.now.advanced(by: .milliseconds(screenIsChanging ? 900 : 0))
        var last: [String]?, steadySince = clock.now, still = Stillness()
        while true {
            guard let front = await front(observations, runID, within: screenIsChanging ? settleLimit : .zero) else { return await withoutWindow() }
            if let pid = front.processID, !Keys.isAnswering(pid) {
                if clock.now < busyUntil, (try? await Task.sleep(for: .milliseconds(40))) != nil {
                    if screenIsChanging { deadline = clock.now + .milliseconds(900) }
                    continue
                }
                PerfMark.mark("do.frozen")
                return View(text: "In front: \(QuickPick.appName(front.bundleID ?? "")). Perry waited, and it has stopped answering. Pressing or looking again won't wake it. If its picture shows the work done, say so. If not, tell the user it isn't responding.",
                            isReadable: false, isFrozen: true)
            }
            let isLast = clock.now >= deadline || Task.isCancelled
            if isLast { PerfMark.write("do.look.waited_out.\(last == nil ? "unread" : "restless")", runID: runID) }
            let document = CursorText.document(front.processID).map(Self.told)
            let opened = await VerifiedAXSession.open(front, runID: runID, budget: QuickPick.readLimit)
            let isReadable = if case .controls(let controls, _, let window, _) = opened { document != nil || !QuickPick.isBlind(controls, in: window) } else { false }
            let isStill = if isReadable || opened.isUnavailable { false } else { await still.time(at: front) >= .milliseconds(150) }
            if case .controls(let controls, let session, let window, _) = opened, isReadable {
                // Activity Monitor's rows never stop moving, so they don't count as the window changing.
                let rows = ["\(front.windowID ?? 0) \(window.title)"] + OnePlan.rows(OnePlan.usable(controls).filter { $0.role != "AXRow" })
                if rows != last { steadySince = clock.now }
                if isLast || (rows == last && clock.now - steadySince >= steadyFor) {
                    let stateful = Set(controls.filter(hasState).map(\.label))
                    let read = stateful.isEmpty ? controls : (try? await session.read(valueLabels: stateful, budget: QuickPick.readLimit)) ?? controls
                    let hasRows = read.contains { $0.role == "AXRow" }
                    let cells = hasRows ? await session.cells(maxRows: maxRows, budget: .milliseconds(120)) : .init(isEmptyList: await session.hasEmptyList())
                    if cells.isEmptyList, !Task.isCancelled, clock.now < listDeadline {
                        PerfMark.write("do.look.empty_list", runID: runID)
                        try? await Task.sleep(for: .milliseconds(100))
                        continue
                    }
                    return View(text: describe(read, app: QuickPick.appName(front.bundleID ?? ""), title: window.title, cells: cells) + (document.map { "\n" + $0 } ?? ""),
                                shown: OnePlan.texts(read) + cells.rows.values.flatMap(\.self) + [document].compactMap(\.self), window: window)
                }
                last = rows
                WindowEyes.remember(window.bundleID, isBlind: false)
            } else if isLast || WindowEyes.isBlind(front.bundleID) || isStill {
                if isLast, !opened.isUnavailable, screenIsChanging, let bundleID = front.bundleID { WindowEyes.remember(bundleID, isBlind: true) }
                return View(text: "In front: \(QuickPick.appName(front.bundleID ?? "")). It can't be read by name. Use screen.observe, then click takes pixels from its picture.", isReadable: false)
            }
            try? await Task.sleep(for: .milliseconds(30))
        }
    }

    /// A window with no names to read can still be seen to have finished changing.
    private struct Stillness {
        var last: (window: Int64, pixels: WindowEyes.Pixels, since: ContinuousClock.Instant)?

        mutating func time(at front: ScreenTargetHint) async -> Duration {
            guard let window = VerifiedAXSession.frontTarget(front), let camera = try? await WindowCamera.open(window, titleMustMatch: false),
                  let pixels = await camera.shot().flatMap(WindowEyes.Pixels.init) else { last = nil; return .zero }
            if let last, last.window == window.windowID, !WindowEyes.Watch.isChange(from: last.pixels, to: pixels, width: window.width, height: window.height) {
                return last.since.duration(to: .now)
            }
            last = (window.windowID, pixels, .now)
            return .zero
        }
    }

    /// There is nothing to photograph, and only the menus or another app lead anywhere from here.
    private static func withoutWindow() async -> View {
        let front = await EnvironmentProbe.frontmostTarget()
        guard front.windowID == nil, let pid = front.processID, let bundleID = front.bundleID,
              !TrustGuard().isWindowBlocked(WindowContext(appBundleID: bundleID, title: "")) else { return View(text: "No window Perry may read is in front.", isReadable: false) }
        PerfMark.mark("do.no_window")
        let commands = MenuCommand.listing(await MenuCommand.entries(pid), maxBytes: 2500)
        return View(text: "In front: \(QuickPick.appName(bundleID)), with no window open\(Keys.isAnswering(pid) ? "" : " yet, because it is busy. Look once more").\(commands.isEmpty ? "" : "\nIts menu commands, for menu steps:\n\(commands)")", hasWindow: false)
    }

    /// A closing panel and the window that replaces it can each hold still for a frame or two.
    private static let steadyFor: Duration = .milliseconds(90)

    static func told(_ document: String) -> String {
        if document.allSatisfy(\.isWhitespace) { return "The cursor is in an empty document. type \"<text>\" writes in it." }
        guard document.firstMatch(of: #/(?i)passw|passcode|credential|secret|token/#) == nil else { return "The cursor is in a document." }
        let start = String(decoding: document.utf8.prefix(CursorText.maxShownBytes), as: UTF8.self)
        return "The cursor is in a document that says\(start.utf8.count < document.utf8.count ? " (the start of it)" : ""):\n\(start)"
    }

    private static func hasState(_ control: VerifiedControl) -> Bool {
        (VerifiedPlan.isField(control.role) || ["AXCheckBox", "AXRadioButton", "AXPopUpButton"].contains(control.role)) && !PreparedText.isSensitive(control.label)
    }

    private static let maxControls = 120, maxTexts = 60, maxShownBytes = 4000, maxRows = 30, maxCellBytes = 3000

    static func describe(
        _ everything: [VerifiedControl], app: String, title: String, cells: VerifiedAXSession.Cells = .init()
    ) -> String {
        var usable = OnePlan.usable(everything), table: [String] = [], tableBytes = 0
        let rows = Set(cells.rows.filter { $0.value.count > 1 }.keys)
        for control in usable where rows.contains(control.id) {
            let line = (cells.rows[control.id] ?? []).map { String($0.prefix(100)) }.joined(separator: " | ") + (cells.selected.contains(control.id) ? " (selected)" : "")
            tableBytes += line.utf8.count
            guard tableBytes <= maxCellBytes else { break }
            table.append(line)
        }
        let inTable = Set(cells.rows.filter { rows.contains($0.key) }.values.flatMap(\.self))
        usable.removeAll { rows.contains($0.id) }
        var groups: [(kind: String, names: [String])] = []
        for control in usable.prefix(maxControls) {
            let kind = QuickPick.kind(control.role)
            let name = String(control.label.prefix(100)) + (hasState(control) ? state(control) : cells.selected.contains(control.id) ? " (selected)" : "")
            if let index = groups.firstIndex(where: { $0.kind == kind }) { groups[index].names.append(name) } else { groups.append((kind, [name])) }
        }
        var texts: [String] = [], bytes = 0
        for text in OnePlan.texts(everything) where !text.isEmpty && texts.count < maxTexts && !texts.contains(text) && !inTable.contains(text) {
            bytes += text.utf8.count
            guard bytes <= maxShownBytes else { break }
            texts.append(text)
        }
        return "In front: \(app)\(title.isEmpty || title == app ? "" : ", “\(title)”")\n"
            + groups.map { "\($0.kind): \($0.names.joined(separator: " | "))" }.joined(separator: "\n")
            + (usable.count > maxControls ? "\n(\(usable.count - maxControls) more controls not listed)" : "")
            + (table.isEmpty ? "" : "\nlist rows\(cells.columns.contains { !$0.isEmpty } ? " (\(cells.columns.joined(separator: " | ")))" : "")\(extent(of: table.count, cells)):\n" + table.joined(separator: "\n"))
            + (texts.isEmpty ? "" : "\ntext: \(texts.joined(separator: " | "))")
            + (cells.isEmptyList ? "\nPerry waited, and the list in this window still has no rows. Clicking, searching or looking again won't fill it. Tell the user it hasn't loaded yet, or is empty." : "")
    }

    /// A few rows of a long list answer nothing about the rest, so the model has to know that it sees a few.
    private static func extent(of shown: Int, _ cells: VerifiedAXSession.Cells) -> String {
        guard cells.total > shown else { return cells.order.map { ", sorted by \($0)" } ?? "" }
        return ", only \(shown) of \(cells.total)" + (cells.order.map { ", sorted by \($0). To find the most or least of another column, press that column's name first" }
            ?? ". The rest are not listed here")
    }

    private static func state(_ control: VerifiedControl) -> String {
        guard let value = control.value, !value.isEmpty else { return "" }
        if ["AXCheckBox", "AXRadioButton"].contains(control.role) { return value == "1" ? " (on)" : value == "0" ? " (off)" : "" }
        return " = \(value.prefix(80))"
    }
}
