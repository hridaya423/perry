import Foundation
import PerryBrain
import PerryCore
import PerryGuide

/// Steps the model gives by name, found and checked by Perry on this Mac in the time a picture would take to capture.
/// The answer lists what the window holds afterwards, so the model needs no picture to go on.
struct NamedStepsTool: ToolExecutor {
    static let name = "ui.do"
    let worker: ToolWorkerContext

    var spec: ToolSpec { Self.schema }

    private static let schema = ToolSpec(
        name: Self.name,
        description: """
        The fastest way to act: do steps by name in the front window, each found and checked as it runs, then get back the \
        names now in the window as text. Use it before anything else, and give every step you already know in one call. Steps:
        open <app>
        press <name of a button, tab, checkbox, link or list row>
        type <text> into <field name> (replaces what is there; a search or address field also runs it)
        menu <menu> > <command>
        No steps reads the window. Stops at the first step it can't do and says what is there instead. If the steps finish \
        everything the user asked, put one short sentence for them in say and the task ends. Leave say out if anything is \
        left to do or read back. If a control has no name, or the app can't be read, use screen.observe and ui.steps.
        """,
        inputSchema: .object([
            "type": .string("object"),
            "properties": .object([
                "steps": .object(["type": .string("array"), "items": .object(["type": .string("string")]), "maxItems": .number(24)]),
                "say": .object(["type": .string("string")]),
            ]),
            "required": .array([.string("steps")]),
        ]),
        tier: .yellow, surfaces: [.agent], requiredCapabilities: [.tools]
    )

    // MARK: Reading the steps

    static func parse(_ text: String) -> [OnePlan.Step]? {
        let text = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard text.utf8.count <= 2000, let match = text.wholeMatch(of: #/(?is)(open|press|click|select|choose|tap|type|menu)\s+(.+)/#) else { return nil }
        let rest = String(match.2).trimmingCharacters(in: .whitespaces)
        switch match.1.lowercased() {
        case "open": return [.open(plain(rest))]
        case "type":
            // The words can hold "into" as well, so the last one names the field.
            guard let split = rest.range(of: " into ", options: [.backwards, .caseInsensitive]) else { return [.type(plain(rest))] }
            return [.press(plain(String(rest[split.upperBound...]))), .type(plain(String(rest[..<split.lowerBound])))]
        case "menu": return [.menu(plain(rest))]
        default: return [.press(plain(rest))]
        }
    }

    private static func plain(_ text: String) -> String {
        for (open, close) in [("\"", "\""), ("“", "”"), ("<", ">")] where text.count > 2 && text.hasPrefix(open) && text.hasSuffix(close) {
            return String(text.dropFirst().dropLast())
        }
        return text
    }

    // MARK: Running them

    struct Stopped: Error {
        let reason: String
    }

    func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
        guard !context.unattended else { return .text(call.id, "ui.do needs the user's own window in front. Use screen.observe.", isError: true) }
        var steps: [OnePlan.Step] = []
        for text in call.arguments["steps"]?.arrayValue?.compactMap(\.stringValue) ?? [] {
            guard let step = Self.parse(text) else {
                return .text(call.id, "ui.do: can't read the step \"\(text.prefix(80))\". Nothing was done. Start each step with open, press, type or menu.", isError: true)
            }
            steps += step
        }
        let runID = context.runID, wasAsked = !steps.isEmpty
        var receipts: [String] = [], isProven = true, screenIsChanging = false
        PerfMark.write("do.begin", runID: runID)
        defer { PerfMark.write("do.end", runID: runID) }
        do {
            while let step = steps.first {
                try await context.checkContinuation()
                switch step {
                case .menu(let path):
                    let (receipt, changed) = try await choose(path, runID: runID)
                    receipts.append(receipt)
                    isProven = changed
                    steps.removeFirst()
                case .open(let app):
                    receipts.append(try await open(app, context: context))
                    isProven = true
                    steps.removeFirst()
                case .press, .type:
                    let named = steps.prefix { switch $0 { case .press, .type: true; case .open, .menu: false } }
                    let (receipt, count) = try await act(Array(named), screenIsChanging: screenIsChanging, context: context)
                    receipts.append(receipt)
                    isProven = true
                    steps.removeFirst(count)
                }
                screenIsChanging = true
            }
        } catch let stopped as Stopped {
            let done = receipts.isEmpty ? "Nothing was done." : "Done: \(receipts.joined(separator: " "))"
            let view = await Self.look(observations: worker.observations, runID: runID, screenIsChanging: !receipts.isEmpty)
            return .text(call.id, "\(done)\nThen it stopped: \(stopped.reason)\n\n\(view.text)", isError: true)
        }
        if wasAsked, isProven, let say = FinishClaim.sentence(call.arguments) {
            let shown = say.contains(where: \.isNumber) ? await Self.look(observations: worker.observations, runID: runID, screenIsChanging: true).shown : []
            if OnePlan.isBorneOut(say, goal: receipts.joined(separator: " "), by: shown) {
                worker.observations.markFinished(callID: call.id, text: say, runID: runID)
                return .text(call.id, "Done: \(receipts.joined(separator: " "))")
            }
        }
        let view = await Self.look(observations: worker.observations, runID: runID, screenIsChanging: wasAsked)
        return .text(call.id, (wasAsked ? "Done: \(receipts.joined(separator: " "))\n\n" : "") + view.text, isError: !wasAsked && !view.isReadable)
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

    func choose(_ path: String, runID: UUID) async throws -> (receipt: String, changed: Bool) {
        guard let front = await front(runID), let pid = front.processID else { throw Stopped(reason: "no window Perry may use is in front.") }
        let name = path
        let before = if case .controls(let controls, _, _, _) = await SharedLook.open(front, runID: runID) { Self.names(controls) } else { [String]() }
        let outcome = await MenuCommand.choose(path, pid: pid)
        SharedLook.forget()
        switch outcome {
        case .chosen(let title):
            PerfMark.write("do.menu", runID: runID)
            AppActionJournal.shared.record(AppActionEntry(appName: QuickPick.appName(front.bundleID ?? ""), summary: "chose “\(title.prefix(60))”", change: .irreversible), run: runID)
            let deadline = ContinuousClock.now.advanced(by: .milliseconds(250))
            while ContinuousClock.now < deadline, !Task.isCancelled {
                if let now = await self.front(runID), now.windowID != front.windowID || now.windowTitle != front.windowTitle { return ("Chose \(name).", true) }
                if await names(front, runID: runID) != before { return ("Chose \(name).", true) }
                try? await Task.sleep(for: .milliseconds(15))
            }
            return ("Chose \(name), though nothing in the window looks different.", false)
        case .dimmed: throw Stopped(reason: "\(name) is dimmed right now.")
        case .missing(let titles): throw Stopped(reason: "there is no menu command \(name). That menu has: \(titles.joined(separator: ", ")).")
        case .refused: throw Stopped(reason: "\(name) can't be chosen this way.")
        }
    }

    private func act(_ steps: [OnePlan.Step], screenIsChanging: Bool, context: ToolContext) async throws -> (receipt: String, count: Int) {
        let runID = context.runID, clock = ContinuousClock(), started = clock.now, goal = Self.goal(steps)
        var readableSince: ContinuousClock.Instant?
        while true {
            try Task.checkCancellation()
            guard let front = await front(runID) else { throw Stopped(reason: "no window Perry may use is in front.") }
            if case .controls(let controls, let session, let window, _) = await SharedLook.open(front, runID: runID) {
                readableSince = readableSince ?? clock.now
                if let batch = OnePlan.batch(steps, goal: goal, in: controls) {
                    let values = batch.fields.isEmpty ? [:] : try await values(batch.fields, session: session)
                    if let wanted = batch.typed, batch.fields.contains(where: { values[$0] == wanted }) { return (batch.receipt, batch.count) }
                    let call = ToolCall(id: UUID().uuidString, name: VerifiedPlanTool.name, arguments: .object(["steps": .array(batch.wire)]))
                    let preparation = VerifiedAXSession.LocalPreparation(window: window, session: session, callID: call.id, values: values)
                    SharedLook.forget()
                    worker.observations.store(.init(index: ElementIndex(elements: []), window: window, localPlan: preparation), runID: runID)
                    let result: ToolResult
                    do { result = try await VerifiedPlanTool(worker: worker).run(call, context: context) } catch let error as VerifiedPlanError {
                        throw Stopped(reason: "\(batch.receipt) \(error.description)")
                    }
                    guard !result.isError else { throw Stopped(reason: Self.text(result)) }
                    return (batch.receipt, batch.count)
                }
            }
            guard screenIsChanging, clock.now - started < Self.settleLimit, readableSince.map({ clock.now - $0 < Self.nameLimit }) ?? true else {
                throw Stopped(reason: readableSince == nil ? "Perry can't read this window by name." : Self.missing(steps[0]))
            }
            SharedLook.forget()
            try await Task.sleep(for: .milliseconds(30))
        }
    }

    private static let nameLimit: Duration = .milliseconds(400)
    private static let settleLimit: Duration = .milliseconds(1500)

    static func goal(_ steps: [OnePlan.Step]) -> String {
        steps.map { step in
            switch step {
            case .open(let name): "open \(name)"
            case .press(let name): "press \(name)"
            case .type(let text): "type \(text)"
            case .menu(let path): "menu \(path)"
            }
        }.joined(separator: ", ")
    }

    private static func missing(_ step: OnePlan.Step) -> String {
        switch step {
        case .press(let name): "no single control you can use here is called \"\(name)\"."
        case .type: "there is no single box to type into. Name one."
        case .open(let name), .menu(let name): "\"\(name)\" was not found."
        }
    }

    private static func text(_ result: ToolResult) -> String {
        result.content.compactMap { if case .text(let text) = $0 { text } else { nil } }.joined(separator: " ")
    }

    // MARK: Looking

    private func front(_ runID: UUID) async -> ScreenTargetHint? { await Self.front(worker.observations, runID) }

    private static func front(_ observations: AgentObservationStore?, _ runID: UUID) async -> ScreenTargetHint? {
        let front = await EnvironmentProbe.frontmostTarget()
        guard front.windowID != nil, !TrustGuard().isWindowBlocked(WindowContext(appBundleID: front.bundleID ?? "", title: front.windowTitle ?? "")) else { return nil }
        observations?.setTarget(front, runID: runID)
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
        var window: ScreenWindowTarget?

        /// A picture adds about 200 ms to an answer, so it stays behind when the words on screen will do.
        func willDo(for goal: String) -> Bool {
            isReadable && text.utf8.count >= 300 && goal.firstMatch(of: Self.appearance) == nil
        }

        private static let appearance = #/(?i)\b(?:looks?|looking|see|seeing|pictures?|images?|photos?|colou?rs?|icons?|logos?|shapes?|drawings?|charts?|graphs?|maps?|diagrams?|design|layout|screenshots?|wearing|faces?|visible|video|describe|this|these)\b/#
    }

    /// What the window holds, once it has stopped changing.
    static func look(observations: AgentObservationStore? = nil, runID: UUID = UUID(), screenIsChanging: Bool) async -> View {
        let clock = ContinuousClock(), deadline = clock.now.advanced(by: .milliseconds(screenIsChanging ? 600 : 0))
        var last: [String]?
        while true {
            guard let front = await front(observations, runID) else { return View(text: "No window Perry may read is in front.", isReadable: false) }
            let isLast = clock.now >= deadline || Task.isCancelled
            if case .controls(let controls, let session, let window, _) = await VerifiedAXSession.open(front, runID: runID, budget: QuickPick.readLimit),
               !QuickPick.isBlind(controls, in: window) {
                let rows = OnePlan.rows(OnePlan.usable(controls))
                if isLast || rows == last {
                    let stateful = Set(controls.filter(hasState).map(\.label))
                    let read = stateful.isEmpty ? controls : (try? await session.read(valueLabels: stateful, budget: QuickPick.readLimit)) ?? controls
                    let hasRows = read.contains { $0.role == "AXRow" }
                    let cells = hasRows ? await session.cells(maxRows: maxRows, budget: .milliseconds(120)) : .init()
                    return View(text: describe(read, app: QuickPick.appName(front.bundleID ?? ""), title: window.title, cells: cells),
                                shown: OnePlan.texts(read) + cells.rows.values.flatMap(\.self), window: window)
                }
                last = rows
            } else if isLast {
                return View(text: "In front: \(QuickPick.appName(front.bundleID ?? "")). It can't be read by name. Use screen.observe, then ui.steps.", isReadable: false)
            }
            try? await Task.sleep(for: .milliseconds(30))
        }
    }

    private static func hasState(_ control: VerifiedControl) -> Bool {
        (VerifiedPlan.isField(control.role) || ["AXCheckBox", "AXRadioButton", "AXPopUpButton"].contains(control.role)) && !PreparedText.isSensitive(control.label)
    }

    private static let maxControls = 120, maxTexts = 60, maxTextBytes = 4000, maxRows = 30, maxCellBytes = 3000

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
            guard bytes <= maxTextBytes else { break }
            texts.append(text)
        }
        return "In front: \(app)\(title.isEmpty || title == app ? "" : ", “\(title)”")\n"
            + groups.map { "\($0.kind): \($0.names.joined(separator: " | "))" }.joined(separator: "\n")
            + (usable.count > maxControls ? "\n(\(usable.count - maxControls) more controls not listed)" : "")
            + (table.isEmpty ? "" : "\nlist rows\(cells.columns.contains { !$0.isEmpty } ? " (\(cells.columns.joined(separator: " | ")))" : ""):\n" + table.joined(separator: "\n"))
            + (texts.isEmpty ? "" : "\ntext: \(texts.joined(separator: " | "))")
    }

    private static func state(_ control: VerifiedControl) -> String {
        guard let value = control.value, !value.isEmpty else { return "" }
        if ["AXCheckBox", "AXRadioButton"].contains(control.role) { return value == "1" ? " (on)" : value == "0" ? " (off)" : "" }
        return " = \(value.prefix(80))"
    }
}
