import CoreGraphics
import Foundation
import PerryBrain
import PerryCore
import PerryGuide

/// What the window in front holds, in words a model can act on, once it has stopped changing.
enum WindowLook {
    static let settleLimit: Duration = .milliseconds(1500), busyLimit: Duration = .seconds(12)
    private static let silenceLimit: Duration = .seconds(3)
    private static let noWindowLimit: Duration = .milliseconds(600), listLimit: Duration = .seconds(2)

    /// Between closing one window and opening the next an app can have none at all, so an absent window gets a moment to come,
    /// and longer from an app too busy opening it to answer.
    static func front(_ observations: AgentObservationStore?, _ runID: UUID, within limit: Duration = .zero, orApp: Bool = false) async -> ScreenTargetHint? {
        var front = EnvironmentProbe.frontmostTarget()
        // An app that is about to open another window is too busy with it to answer.
        let deadline = ContinuousClock.now + min(limit, noWindowLimit), busyUntil = ContinuousClock.now + max(limit, Keys.patience(front.processID, busyLimit))
        while front.windowID == nil, !Task.isCancelled {
            if ContinuousClock.now >= deadline {
                guard limit > .zero, let pid = front.processID, !Keys.isAnswering(pid) else { break }
                guard ContinuousClock.now < busyUntil else { Keys.gaveUp(on: pid); break }
            }
            try? await Task.sleep(for: .milliseconds(20))
            front = EnvironmentProbe.frontmostTarget()
        }
        guard front.windowID != nil || (orApp && front.processID != nil), await Leave.mayUse(front.bundleID ?? "", title: front.windowTitle ?? "") else { return nil }
        observations?.setTarget(front, runID: runID)
        WindowFeed.follow(front)
        return front
    }

    static func names(_ controls: [VerifiedControl]) -> [String] { OnePlan.rows(controls) + OnePlan.texts(controls) }

    struct View {
        let text: String
        var shown: [String] = []
        var isReadable = true
        /// The app has stopped answering anyone, and waiting for it didn't help.
        var isFrozen = false
        var hasWindow = true
        /// Panels say little of what is in them, so their picture has to.
        var hasPanels = false
        var window: ScreenWindowTarget?
        /// When what the window says last changed.
        var steadySince = ContinuousClock.now - .seconds(3600)

        /// For a window that is only looked at.
        static func undescribed(_ first: (@Sendable (View) -> Void)?) -> View {
            let view = View(text: "", isReadable: false)
            first?(view)
            return view
        }

        /// A picture adds about 200 ms to an answer, so it stays behind when the words on screen will do.
        func willDo(for goal: String) -> Bool {
            isReadable && text.utf8.count >= 300 && goal.firstMatch(of: Self.appearance) == nil
        }

        private static let appearance = #/(?i)\b(?:looks?|looking|see|seeing|pictures?|images?|photos?|colou?rs?|icons?|logos?|shapes?|drawings?|charts?|graphs?|maps?|diagrams?|design|layout|screenshots?|wearing|faces?|visible|video|describe|this|these)\b/#
    }

    /// What the window holds, once it has stopped changing. `first` is told what it held to begin with.
    static func look(observations: AgentObservationStore? = nil, runID: UUID = UUID(), screenIsChanging: Bool, waitsForList: Bool = true, isThorough: Bool = false, first: (@Sendable (View) -> Void)? = nil) async -> View {
        let clock = ContinuousClock(), began = clock.now, listDeadline = clock.now + (waitsForList ? listLimit : .zero), busyUntil = clock.now + (screenIsChanging ? Keys.patience(observations?.target(runID: runID)?.processID, busyLimit) : .milliseconds(300))
        var deadline = clock.now.advanced(by: .milliseconds(screenIsChanging ? 900 : 0))
        var last: [String]?, steadySince = clock.now, still = Stillness(), first = first
        while true {
            if screenIsChanging, let tell = first, case let hint = EnvironmentProbe.frontmostTarget(), hint.windowID == nil, let pid = hint.processID, Keys.isAnswering(pid) {
                first = nil
                tell(await withoutWindow())
            }
            guard let front = await front(observations, runID, within: screenIsChanging ? settleLimit : .zero) else { return await withoutWindow() }
            if let pid = front.processID, !Keys.isAnswering(pid) {
                if screenIsChanging, clock.now - began >= silenceLimit, Keys.worksInSilence(pid, since: observations?.errand(runID: runID).actedAt, in: front.bundleID) {
                    PerfMark.mark("do.silent")
                    return View(text: "In front: \(QuickPick.appName(front.bundleID ?? "")). It is still busy, so its names can't be read yet. The picture is how it looks now, and what the last step did may still be on its way. Clicks and keys wait their turn.", isReadable: false, isFrozen: true)
                }
                if clock.now < busyUntil, (try? await Task.sleep(for: .milliseconds(40))) != nil {
                    if screenIsChanging { deadline = clock.now + .milliseconds(900) }
                    continue
                }
                guard screenIsChanging else {
                    PerfMark.mark("do.busy_at_first")
                    return View(text: "In front: \(QuickPick.appName(front.bundleID ?? "")). It is busy for the moment, so what it holds can't be read yet. Steps wait for it.",
                                isReadable: false, isFrozen: true)
                }
                PerfMark.mark("do.frozen")
                Keys.gaveUp(on: pid)
                return View(text: "In front: \(QuickPick.appName(front.bundleID ?? "")). Perry waited, and it has stopped answering. Pressing or looking again won't wake it. If its picture shows the work done, say so. If not, tell the user it isn't responding.",
                            isReadable: false, isFrozen: true)
            }
            let isLast = clock.now >= deadline || Task.isCancelled
            if isLast { PerfMark.write("do.look.waited_out.\(last == nil ? "unread" : "restless")", runID: runID) }
            let document = CursorText.document(front.processID).map { Self.told($0, isThorough: isThorough) } ?? CursorText.floating(front.processID).map { "The cursor is in a name being edited: “\($0)”. type \"<text>\" replaces it, then key Return keeps it." }
            let opened = await VerifiedAXSession.open(front, runID: runID, budget: QuickPick.readLimit)
            let isReadable = if case .controls(let controls, _, let window, _) = opened { document != nil || !QuickPick.isBlind(controls, in: window) } else { false }
            let isStill = if isReadable || opened.isUnavailable { false } else { await still.time(at: front) >= .milliseconds(150) }
            if case .controls(let controls, let session, let window, _) = opened, isReadable {
                // Activity Monitor's rows never stop moving, so they don't count as the window changing.
                let rows = ["\(front.windowID ?? 0) \(window.title)"] + OnePlan.rows(OnePlan.usable(controls).filter { $0.role != "AXRow" })
                if rows != last { steadySince = clock.now }
                func view() async -> (View, isEmptyList: Bool) {
                    let read = await session.withValues(controls, for: hasState)
                    let hasRows = read.contains { $0.role == "AXRow" }
                    let cells = hasRows ? await session.cells(maxRows: isThorough ? 200 : maxRows, budget: .milliseconds(isThorough ? 600 : 120)) : .init(isEmptyList: await session.hasEmptyList())
                    let panels = await session.panels(), inPanels = panels.reduce(into: Set<String>()) { $0.formUnion($1.controls) }, app = QuickPick.appName(front.bundleID ?? "")
                    let beside = panels.map { panel in
                        "\nIts panel\(panel.title.isEmpty ? "" : " “\(panel.title)”") is open too. In it:\n"
                            + describe(read.filter { panel.controls.contains($0.id) }, app: app, title: "", isThorough: isThorough).split(separator: "\n").dropFirst().joined(separator: "\n")
                    }.joined()
                    return (View(text: describe(read.filter { !inPanels.contains($0.id) }, app: app, title: window.title, cells: cells, isThorough: isThorough) + beside + (await session.isPartial ? "\n(the window holds more than Perry read: its picture shows the rest)" : "") + (document.map { "\n" + $0 } ?? ""),
                                 shown: OnePlan.texts(read) + cells.rows.values.flatMap(\.self) + [document].compactMap(\.self), hasPanels: !panels.isEmpty, window: window, steadySince: steadySince), cells.isEmptyList)
                }
                if isLast || (rows == last && (clock.now - steadySince >= steadyFor || hasSettled(window, since: observations?.errand(runID: runID).actedAt))) {
                    let (view, isEmptyList) = await view()
                    if isEmptyList, !Task.isCancelled, clock.now < listDeadline {
                        PerfMark.write("do.look.empty_list", runID: runID)
                        try? await Task.sleep(for: .milliseconds(100))
                        continue
                    }
                    return view
                }
                if let tell = first {
                    first = nil
                    let (view, isEmptyList) = await view()
                    if !isEmptyList { tell(view) }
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
            guard let window = VerifiedAXSession.frontTarget(front), let camera = try? await WindowCamera.open(window),
                  let pixels = await camera.pixels() else { last = nil; return .zero }
            if let last, last.window == window.windowID, !WindowEyes.Watch.isChange(from: last.pixels, to: pixels, width: window.width, height: window.height) {
                return last.since.duration(to: .now)
            }
            last = (window.windowID, pixels, .now)
            return .zero
        }
    }

    /// There is nothing to photograph, and only the menus or another app lead anywhere from here.
    private static func withoutWindow() async -> View {
        let front = EnvironmentProbe.frontmostTarget()
        if let bundleID = front.bundleID, TrustGuard.systemPromptBundleIDs.contains(bundleID.lowercased()) {
            PerfMark.mark("do.system_prompt")
            return View(text: "macOS is asking the user something, and \(GivingUp.onlyTheUser). If it is in the way of this task, tell them so, without a tool. If not, go on: open the app again.", isReadable: false, hasWindow: false)
        }
        guard front.windowID == nil, let pid = front.processID, let bundleID = front.bundleID,
              !TrustGuard().isAppBlocked(bundleID) else { return View(text: NamedStepsTool.noWindow.prefix(1).uppercased() + NamedStepsTool.noWindow.dropFirst(), isReadable: false) }
        PerfMark.mark("do.no_window")
        let commands = MenuCommand.listing(await MenuCommand.entries(pid), maxBytes: 2500)
        return View(text: "In front: \(QuickPick.appName(bundleID)), with no window open\(Keys.isAnswering(pid) ? ". If the user means something they have open, like “this page”, it isn't: ask which one instead of searching for it" : " yet, because it is busy. Look once more").\(commands.isEmpty ? "" : "\nIts menu commands, for menu steps:\n\(commands)")", hasWindow: false)
    }

    /// macOS sends a frame whenever a window draws anything, so none for a while after the last step means that it is done.
    private static func hasSettled(_ window: ScreenWindowTarget, since acted: ContinuousClock.Instant?) -> Bool {
        guard let acted, acted.duration(to: .now) >= .milliseconds(120), let drawn = WindowFeed.live(for: window)?.lastDrawn, drawn > acted else { return false }
        return drawn.duration(to: .now) >= .milliseconds(50)
    }

    /// A closing panel and the window that replaces it can each hold still for a frame or two.
    private static let steadyFor: Duration = .milliseconds(90)

    static func told(_ document: String, isThorough: Bool = false) -> String {
        if document.allSatisfy(\.isWhitespace) { return "The cursor is in an empty document. type \"<text>\" writes in it." }
        // Line by line: one pattern for the whole line takes seconds on a long paragraph.
        let secret = #/(?i)passw|passcode|(?:api|secret|access|private)[ _-]?key|credentials?\s*[:=]|secret\s*[:=]|token\s*[:=]/#
        let document = document.split(separator: "\n", omittingEmptySubsequences: false).map { $0.firstMatch(of: secret) == nil ? $0 : "(a line about a password or a key, which Perry doesn't pass on)" }.joined(separator: "\n")
        let start = String(decoding: document.utf8.prefix(isThorough ? 60_000 : CursorText.maxShownBytes), as: UTF8.self)
        return "The cursor is in a document that says\(start.utf8.count < document.utf8.count ? " (the start of it\(isThorough ? "" : ", screen.observe reads more"))" : ""):\n\(start)"
    }

    private static func hasState(_ control: VerifiedControl) -> Bool {
        (VerifiedPlan.isField(control.role) || ["AXCheckBox", "AXRadioButton", "AXPopUpButton"].contains(control.role) || VerifiedAXSession.sliderRoles.contains(control.role)) && !PreparedText.isSecret(control.label)
    }

    private static let maxControls = 120, maxTexts = 60, maxShownBytes = 4000, maxRows = 30, maxCellBytes = 3000

    static func describe(
        _ everything: [VerifiedControl], app: String, title: String, cells: VerifiedAXSession.Cells = .init(), isThorough: Bool = false
    ) -> String {
        // Asking to look means that the usual list was not enough.
        let maxControls = isThorough ? 600 : maxControls, maxTexts = isThorough ? 600 : maxTexts, maxShownBytes = isThorough ? 40_000 : maxShownBytes, maxCellBytes = isThorough ? 20_000 : maxCellBytes, maxName = isThorough ? 400 : 100
        var usable = OnePlan.usable(everything), table: [String] = [], tableBytes = 0
        let rows = Set(cells.rows.filter { $0.value.count > 1 }.keys)
        for control in usable where rows.contains(control.id) {
            let line = (cells.rows[control.id] ?? []).map { Self.cut($0, maxName) }.joined(separator: " | ") + (cells.selected.contains(control.id) ? " (selected)" : "")
            tableBytes += line.utf8.count
            guard tableBytes <= maxCellBytes else { break }
            table.append(line)
        }
        let inTable = Set(cells.rows.filter { rows.contains($0.key) }.values.flatMap(\.self))
        usable.removeAll { rows.contains($0.id) }
        usable += everything.filter { VerifiedPlan.isField($0.role) && $0.enabled && PreparedText.isPassword($0.label) }.map {
            VerifiedControl(id: $0.id, role: $0.role, label: $0.label + " (only the user types here)", value: nil, enabled: true, frame: $0.frame)
        }
        usable += everything.filter { VerifiedAXSession.sliderRoles.contains($0.role) && $0.enabled }
        var groups: [(kind: String, names: [String])] = []
        for control in usable.prefix(maxControls) {
            let kind = QuickPick.kind(control.role)
            let name = cut(control.label, maxName) + (hasState(control) ? state(control, isThorough ? 2000 : 80) : cells.selected.contains(control.id) ? " (selected)" : "")
            if let index = groups.firstIndex(where: { $0.kind == kind }) { groups[index].names.append(name) } else { groups.append((kind, [name])) }
        }
        var texts: [String] = [], bytes = 0, isCut = false
        for text in captioned(everything) where !text.isEmpty && !texts.contains(text) && !inTable.contains(text) {
            bytes += text.utf8.count
            guard bytes <= maxShownBytes, texts.count < maxTexts else { isCut = true; break }
            texts.append(text)
        }
        return "In front: \(app)\(title.isEmpty || title == app ? "" : ", “\(title)”")\n"
            + groups.map { "\($0.kind): \(folded($0.names).joined(separator: " | "))" }.joined(separator: "\n")
            + (usable.count > maxControls ? "\n(\(usable.count - maxControls) more controls\(isThorough ? "" : ": screen.observe lists them"))" : "")
            + (table.isEmpty ? "" : "\nlist rows\(cells.columns.contains { !$0.isEmpty } ? " (\(cells.columns.joined(separator: " | ")))" : "")\(extent(of: table.count, cells)):\n" + table.joined(separator: "\n"))
            + (texts.isEmpty ? "" : "\ntext: \(texts.joined(separator: " | "))\(isCut ? isThorough ? " (and more further down)" : " (and more: screen.observe lists it)" : "")")
            + (cells.isEmptyList ? "\nPerry waited, and the list in this window still has no rows. Clicking or searching won't fill it. Some take most of a minute: wait 45 goes on as soon as it has any. If it has none by then, tell the user it is empty." : "")
    }

    /// "R:" and the 38 beside it are one thing. Apart, a second 38 further down would count as said already.
    private static func captioned(_ everything: [VerifiedControl]) -> [String] {
        var told: [String] = [], caption: CGRect?
        for control in everything where control.role == "AXStaticText" {
            let text = PreparedText.shown(control.value ?? control.label)
            if let beside = caption, !text.isEmpty, !text.hasSuffix(":"), abs(control.frame.midY - beside.midY) < max(beside.height, 8), control.frame.minX >= beside.midX {
                told[told.count - 1] += " " + text
                caption = nil
            } else {
                told.append(text)
                caption = text.hasSuffix(":") ? control.frame : nil
            }
        }
        return told
    }

    /// The same mark beside every file in a list is told once.
    private static func folded(_ names: [String]) -> [String] {
        var counts: [String: Int] = [:]
        for name in names { counts[name, default: 0] += 1 }
        var told = Set<String>()
        return names.compactMap { name in
            guard let count = counts[name], count > 3 else { return name }
            return told.insert(name).inserted ? "\(name) (\(count) of these)" : nil
        }
    }

    /// A few rows of a long list answer nothing about the rest, so the model has to know that it sees a few.
    private static func extent(of shown: Int, _ cells: VerifiedAXSession.Cells) -> String {
        guard cells.total > shown else { return cells.order.map { ", sorted by \($0)" } ?? "" }
        return ", only \(shown) of \(cells.total)" + (cells.order.map { ", sorted by \($0). To find the most or least of another column, press that column's name first" }
            ?? ". The rest are not listed here")
    }

    private static func cut(_ given: String, _ most: Int) -> String {
        let text = PreparedText.shown(given)
        return text.count > most ? text.prefix(most) + "…" : text
    }

    private static func state(_ control: VerifiedControl, _ most: Int) -> String {
        guard let value = control.value, !value.isEmpty else { return "" }
        if ["AXCheckBox", "AXRadioButton"].contains(control.role) { return value == "1" ? " (on)" : value == "0" ? " (off)" : "" }
        return " = \(cut(value, most))"
    }
}
