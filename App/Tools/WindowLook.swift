import AppKit
import CoreGraphics
import Foundation
import PerryBrain
import PerryCore
import PerryGuide
import os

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
        let arrivals = AXAppChangeMonitor()
        var watching: pid_t?
        while front.windowID == nil, !Task.isCancelled {
            if ContinuousClock.now >= deadline {
                guard limit > .zero, let pid = front.processID, !Keys.isAnswering(pid) else { break }
                guard ContinuousClock.now < busyUntil else { Keys.gaveUp(on: pid); break }
            }
            if let pid = front.processID, watching != pid {
                watching = pid
                _ = arrivals.arm(pid: pid, notifications: AXAppChangeMonitor.windows, timeout: 0.01)
            } else {
                _ = await arrivals.wait(after: arrivals.changeCount, within: .milliseconds(20))
            }
            front = EnvironmentProbe.frontmostTarget()
        }
        guard !Task.isCancelled, front.windowID != nil || (orApp && front.processID != nil),
              await Leave.mayUse(front.bundleID ?? "", title: front.windowTitle ?? ""), !Task.isCancelled else { return nil }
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
        /// A web page is told line by line as it is laid out.
        var isPage = false
        var window: ScreenWindowTarget?
        var unreadableWindow: ScreenTargetHint?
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

    static func afterLaunch(_ app: String, observations: AgentObservationStore, runID: UUID) async -> String {
        guard let front = await front(observations, runID), front.bundleID == app, front.windowID != nil else {
            return "The requested app isn't in front yet. Verify the destination before acting."
        }
        observations.writes(in: front, runID: runID)
        let name = QuickPick.appName(app)
        let view = await within(.milliseconds(150)) {
            await VerifiedAXSession.open(front, runID: runID, budget: .milliseconds(120))
        }
        guard case .controls(let controls, _, let window, _)? = view, window.processID == front.processID,
              window.windowID == front.windowID, !QuickPick.isBlind(controls, in: window),
              EnvironmentProbe.frontmostTarget() == front else {
            return "Opened \(name). Its controls aren't confirmed yet. Check any unknown targets before acting."
        }
        return describe(controls, app: name, title: window.title)
    }

    /// What the window holds, once it has stopped changing. `first` is told what it held to begin with.
    static func look(observations: AgentObservationStore? = nil, runID: UUID = UUID(), screenIsChanging: Bool, waitsForList: Bool = true, isThorough: Bool = false, first: (@Sendable (View) -> Void)? = nil) async -> View {
        let view = await view(observations: observations, runID: runID, screenIsChanging: screenIsChanging, waitsForList: waitsForList, isThorough: isThorough, first: first)
        // Whoever reads this knows which window is in front, so words sent next are meant for it.
        if view.hasWindow, let observations { observations.writes(in: observations.target(runID: runID), runID: runID) }
        return view
    }

    private static func view(observations: AgentObservationStore?, runID: UUID, screenIsChanging: Bool, waitsForList: Bool, isThorough: Bool, first: (@Sendable (View) -> Void)?) async -> View {
        let clock = ContinuousClock(), began = clock.now, listDeadline = clock.now + (waitsForList ? listLimit : .zero), busyUntil = clock.now + (screenIsChanging ? Keys.patience(observations?.target(runID: runID)?.processID, busyLimit) : .milliseconds(300))
        var deadline = clock.now.advanced(by: .milliseconds(screenIsChanging ? 900 : 0))
        let changes = AXAppChangeMonitor()
        var last: [String]?, steadySince = clock.now, still = Stillness(), first = first, newPage: String?
        while true {
            if screenIsChanging, let tell = first, case let hint = EnvironmentProbe.frontmostTarget(), hint.windowID == nil, let pid = hint.processID, Keys.isAnswering(pid) {
                first = nil
                tell(await withoutWindow())
            }
            guard let front = await front(observations, runID, within: screenIsChanging ? settleLimit : .zero) else { return await withoutWindow() }
            let revision = front.processID.map { WindowRevision(pid: $0) }
            if let pid = front.processID, !Keys.isAnswering(pid) {
                if screenIsChanging, clock.now - began >= silenceLimit, Keys.worksInSilence(pid, since: observations?.errand(runID: runID).actedAt, in: front.bundleID) {
                    PerfMark.mark("do.silent")
                    return View(text: "In front: \(QuickPick.appName(front.bundleID ?? "")). It is still busy, so its names can't be read yet. The picture is how it looks now, and what the last step did may still be on its way. Clicks and keys wait their turn.", isReadable: false, isFrozen: true)
                }
                if clock.now < busyUntil, !Task.isCancelled {
                    await revision?.wait(within: min(.milliseconds(40), busyUntil - .now))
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
            let mark = screenIsChanging && !isLast ? front.processID.flatMap {
                changes.arm(pid: $0, notifications: waitsForList ? AXAppChangeMonitor.lists : AXAppChangeMonitor.notifications, timeout: 0.02)
            } : nil
            let opened = await VerifiedAXSession.open(front, runID: runID, budget: QuickPick.readLimit)
            if let mark, case .controls(_, _, let window, _) = opened {
                WindowFeed.live(for: window)?.observe(changes, for: window)
                if changes.changeCount != mark { PerfMark.write("surface.changed_during_scan", runID: runID) }
            }
            func wait(_ limit: Duration) async {
                guard let mark else {
                    if let revision { await revision.wait(within: limit) }
                    else { try? await Task.sleep(for: limit) }
                    return
                }
                PerfMark.write("surface.wait", runID: runID)
                let changed = await changes.wait(after: mark, within: limit)
                PerfMark.write(changed ? "surface.event" : "surface.fallback", runID: runID)
            }
            let isReadable = if case .controls(let controls, _, let window, _) = opened { document != nil || !QuickPick.isBlind(controls, in: window) } else { false }
            let isStill = if isLast || isReadable || opened.isUnavailable || WindowEyes.isBlind(front.bundleID) { false } else { await still.time(at: front) >= .milliseconds(150) }
            if case .controls(let controls, let session, let window, _) = opened, isReadable {
                // Activity Monitor's rows never stop moving, so they don't count as the window changing.
                let rows = ["\(front.windowID ?? 0) \(window.title)"] + OnePlan.rows(OnePlan.usable(controls).filter { $0.role != "AXRow" })
                if rows != last { steadySince = clock.now }
                func view() async -> (View, isEmptyList: Bool) {
                    let inPage = Set(await session.pageIDs)
                    let read = await session.withValues(controls) { hasState($0) && !($0.role == "AXButton" && inPage.contains($0.id)) }
                    let hasRows = read.contains { $0.role == "AXRow" }
                    let cells = hasRows ? await session.cells(maxRows: isThorough ? 200 : maxRows, budget: .milliseconds(isThorough ? 600 : 120)) : .init(isEmptyList: await session.hasEmptyList())
                    let panels = await session.panels(), inPanels = panels.reduce(into: Set<String>()) { $0.formUnion($1.controls) }, app = QuickPick.appName(front.bundleID ?? "")
                    let onTop = panels.filter(\.isPopover).map { panel in "\nOn top of the window a pop-up is open. " + Self.lines(ofPopover: read.filter { panel.controls.contains($0.id) }) }.joined()
                    let beside = panels.filter { !$0.isPopover }.map { panel in
                        "\nIts panel\(panel.title.isEmpty ? "" : " “\(panel.title)”") is open too. In it:\n"
                            + describe(read.filter { panel.controls.contains($0.id) }, app: app, title: "", isThorough: isThorough).split(separator: "\n").dropFirst().joined(separator: "\n")
                    }.joined()
                    let ids = Set(await session.pageIDs), onPage = read.filter { ids.contains($0.id) }
                    let page = await session.pageText(maxBytes: isThorough ? 40_000 : 200_000)
                    // A page of nothing but plain text has no pieces with names.
                    guard !onPage.isEmpty || !page.isEmpty else {
                        let paper = await session.paperText(maxBytes: isThorough ? 60_000 : maxPaperBytes)
                        let saidInPaper = WindowEyes.Writing.bare(paper.joined())
                        let document = document ?? (paper.isEmpty ? CursorText.unnamed(front.processID, among: read) : nil)
                        return (View(text: describe(read.filter { !inPanels.contains($0.id) && !(!paper.isEmpty && $0.role == "AXStaticText" && saidInPaper.contains(WindowEyes.Writing.bare($0.value ?? $0.label))) }, app: app, title: window.title, place: front.processID.flatMap(FileStep.open(in:)).map(FileFinder.short), cells: cells, isThorough: isThorough) + onTop + beside + (await session.isPartial ? partly : "") + (document.map { "\n" + $0 } ?? "")
                                        + (paper.isEmpty ? "" : "\nThe document in it says, word for word\(isThorough ? "" : " (from the page on screen; screen.observe reads more)"):\n" + withoutSecrets(paper.joined(separator: "\n"))),
                                     shown: paper + OnePlan.texts(read) + cells.rows.values.flatMap(\.self) + [document].compactMap(\.self), hasPanels: !panels.isEmpty, window: window, steadySince: steadySince), cells.isEmptyList)
                    }
                    let address = await session.pageAddress
                    let seen = await session.seen(on: onPage), words = VerifiedAXSession.words(on: onPage, seen: seen), isNew = !isThorough && lastPage.withLock { $0 != "\(runID) \(address ?? window.title)" }
                    let more: String
                    if isThorough || isNew {
                        let pieces = await session.wholePage(budget: .milliseconds(isThorough ? 500 : 90)), elsewhere = pieces.filter { !ids.contains($0.id) }
                        let far = await session.seen(on: elsewhere, budget: .milliseconds(isThorough ? 300 : 60)), said = VerifiedAXSession.words(on: elsewhere, seen: far)
                        let usable = Set(OnePlan.usable(pieces).map(\.id))
                        var text = PageText(page)
                        for piece in pieces {
                            let isOnScreen = ids.contains(piece.id)
                            let shown = seen[piece.id] ?? far[piece.id]
                            text.add(.init(said: shown.map { [$0] } ?? [piece.role == "AXStaticText" ? piece.value : nil, piece.label].compactMap(\.self), mark: isOnScreen ? nil : marked(piece, words: said, usable: usable), isOnScreen: isOnScreen), frame: piece.frame)
                        }
                        let (further, isCut) = text.beyondScreen(maxBytes: isThorough ? 40_000 : maxElsewhere)
                        more = further.isEmpty ? "" : "\nThe rest of the page, further down or up (press and type reach these by name as well, without scrolling):\n\(further.joined(separator: "\n"))" + (isCut ? "\n\(isThorough ? "(and more)" : seeAll)" : "")
                    } else {
                        let (up, down) = await session.goesOn
                        more = goesOn(page, past: onPage.map { $0.value ?? $0.label } + onPage.map(\.label) + words.values)
                            ? "\n(\(down ? up ? "The page goes on past what is on screen." : "The page goes on further down." : "This is the bottom of the page. The rest of it is above.") screen.observe reads all of it at once, without scrolling.)" : ""
                    }
                    if isNew { newPage = "\(runID) \(address ?? window.title)" }
                    return (View(text: "In front: \(app)\(window.title.isEmpty || window.title == app ? "" : ", “\(window.title)”")\n" + Self.lines(of: onPage, words: words, among: read, maxBytes: isThorough ? 40_000 : 9000) + more
                                    + "\nAround the page, in \(app) itself:\n" + describe(read.filter { !inPanels.contains($0.id) && !ids.contains($0.id) && $0.role != "AXStaticText" }, app: app, title: "", isThorough: isThorough).split(separator: "\n").dropFirst().joined(separator: "\n") + onTop + beside + (await session.isPartial ? partly : "") + (document.map { "\n" + $0 } ?? ""),
                                 shown: page + OnePlan.texts(read) + cells.rows.values.flatMap(\.self) + [document].compactMap(\.self), hasPanels: !panels.isEmpty, isPage: true, window: window, steadySince: steadySince), false)
                }
                let isLoading = if screenIsChanging, clock.now - began < pageLimit { await session.isLoadingPage() } else { false }
                let isFilling = if screenIsChanging { await session.isFilling() } else { false }
                let isEmptyPage = screenIsChanging ? await session.isEmptyPage() : false
                if isFilling || isEmptyPage && clock.now - steadySince < blankPageFor || isLoading && clock.now - steadySince < (isEmptyPage ? emptyPageFor : steadyPageFor) {
                    deadline = max(deadline, clock.now + .milliseconds(900))
                } else if isLast || (rows == last && (clock.now - steadySince >= steadyFor || hasSettled(window, since: observations?.errand(runID: runID).actedAt))) {
                    let (view, isEmptyList) = await view()
                    if isEmptyList, !Task.isCancelled, clock.now < (emptyWindow.withLock { $0 } == window.windowID ? min(listDeadline, began + knownEmptyLimit) : listDeadline) {
                        PerfMark.write("do.look.empty_list", runID: runID)
                        await wait(.milliseconds(100))
                        continue
                    }
                    if isEmptyList, clock.now >= listDeadline { emptyWindow.withLock { $0 = window.windowID } }
                    if let newPage { lastPage.withLock { $0 = newPage } }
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
                return View(text: "In front: \(QuickPick.appName(front.bundleID ?? "")). It can't be read by name. Use screen.observe, then click takes places from its picture.", isReadable: false, unreadableWindow: front)
            }
            await wait(.milliseconds(30))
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
        let isAnswering = Keys.isAnswering(pid)
        if !isAnswering, let seconds = Keys.deadFor(pid) {
            return View(text: "In front: \(QuickPick.appName(bundleID)), with no window. It hasn't answered for \(seconds) seconds, so it is stuck, and opening it again, waiting or looking won't change that. If another app does this just as well, use that one. If not, tell the user it isn't responding.", hasWindow: false)
        }
        return View(text: "In front: \(QuickPick.appName(bundleID)), with no window open\(isAnswering ? ". If the user means something they have open, like “this page”, it isn't: ask which one instead of searching for it" : " yet, because it is busy. Look once more").\(commands.isEmpty ? "" : "\nIts menu commands, for menu steps:\n\(commands)")", hasWindow: false)
    }

    /// What macOS asks about an app, such as whether it may read the Desktop, comes in a window of its own beside it. The app looks
    /// merely stuck until the user has answered.
    @concurrent static func waitingForUser(_ app: String) async -> String? {
        let asking = Set((WindowList.copy(.optionOnScreenOnly) ?? []).filter { $0[kCGWindowLayer as String] as? Int ?? 0 > 0 }.compactMap { $0[kCGWindowOwnerPID as String] as? pid_t })
            .filter { NSRunningApplication(processIdentifier: $0)?.bundleIdentifier.map { TrustGuard.systemPromptBundleIDs.contains($0.lowercased()) } == true }
        for pid in asking {
            for window in AXQuery.elements(AXUIElementCreateApplication(pid), kAXWindowsAttribute) {
                let said = AXQuery.elements(window, kAXChildrenAttribute).filter { AXQuery.string($0, kAXRoleAttribute) == kAXStaticTextRole }.compactMap { AXQuery.string($0, kAXValueAttribute) }
                guard let question = said.first(where: { $0.localizedCaseInsensitiveContains("“\(app)”") }) else { continue }
                PerfMark.mark("do.waiting_for_user")
                return "macOS is asking the user, in a window of its own: \(question.prefix(200)) What \(app) was told to do may be waiting for that, and \(GivingUp.onlyTheUser). If the rest can't be done without it, stop and tell them to answer it."
            }
        }
        return nil
    }

    /// macOS sends a frame whenever a window draws anything, so none for a while after the last step means that it is done.
    private static func hasSettled(_ window: ScreenWindowTarget, since acted: ContinuousClock.Instant?) -> Bool {
        guard let acted, acted.duration(to: .now) >= .milliseconds(120), let drawn = WindowFeed.live(for: window)?.lastDrawn, drawn > acted else { return false }
        return drawn.duration(to: .now) >= .milliseconds(50)
    }

    /// A closing panel and the window that replaces it can each hold still for a frame or two.
    private static let steadyFor: Duration = .milliseconds(90)
    /// Some pages go on loading adverts for as long as they are open.
    private static let steadyPageFor: Duration = .milliseconds(600), emptyPageFor: Duration = .seconds(4)
    /// A page says that it has loaded while it is still blank.
    private static let blankPageFor: Duration = .milliseconds(1500)
    static let pageLimit: Duration = .seconds(8)

    private static let partly = "\n(the window holds more than Perry read: its picture shows the rest)"
    /// The window whose list was still empty after a full wait, so it isn't waited for as long again.
    private static let emptyWindow = OSAllocatedUnfairLock<Int64?>(initialState: nil), knownEmptyLimit: Duration = .milliseconds(400)
    /// The page whose whole text the model has had.
    private static let lastPage = OSAllocatedUnfairLock<String?>(initialState: nil)
    private static let maxElsewhere = 6000

    /// What a page says that can't be seen without scrolling. Told once for each page: the model would spend a turn on every scroll.
    private static func goesOn(_ page: [String], past shown: [String]) -> Bool {
        let seen = shown.map(PreparedText.key), names = Set(seen), long = Set(seen.filter { $0.count >= 12 })
        var next = 0
        return page.contains { line in
            let key = PreparedText.key(line)
            if names.contains(key) { return false }
            // pageText replaces tabs with " | ". Try whole cells before scanning every visible label.
            if key.contains("|") {
                for cell in key.components(separatedBy: " | ") {
                    if let index = long.firstIndex(of: cell), key.contains(long[index]) { return false }
                }
            }
            // Page lines often follow control order. Stop predicting after the first miss.
            for i in next..<min(next + 4, seen.count) {
                guard let index = long.firstIndex(of: seen[i]) else { continue }
                let label = long[index]
                if key.contains(label) || label.contains(key) {
                    next = i + 1
                    return false
                }
            }
            next = seen.count
            return !long.contains { key.contains($0) || $0.contains(key) }
        }
    }

    private static let seeAll = "(and more: screen.observe reads the whole page at once, without scrolling)"

    /// A web page as it is laid out, so that each button stands beside what it belongs to.
    static func lines(of page: [VerifiedControl], words: [String: String] = [:], among everything: [VerifiedControl]? = nil, maxBytes: Int) -> String {
        let numbers = SpotRunner.numbers(of: page, among: everything ?? page), menu = page.filter { $0.role == "AXMenuItem" }
        let (lines, isCut) = laidOut(page.filter { $0.role != "AXMenuItem" }, words: words, numbers: numbers, maxBytes: maxBytes)
        // Pages write a menu far from what opened it, where its choices look like more of the same names.
        let choices = menu.isEmpty ? "" : "In its menu: \(laidOut(menu, words: words, numbers: numbers, maxBytes: maxBytes).lines.joined(separator: " "))\n"
        return "The page on screen, line by line ([name] can be pressed, ▾ opens a menu, ✎ takes text, ☑ is on, ☐ is off):\n" + choices + lines.joined(separator: "\n") + (isCut ? "\n(and more: screen.observe lists it)" : "")
    }

    private static func lines(ofPopover controls: [VerifiedControl]) -> String {
        var rows: [(top: CGFloat, bottom: CGFloat, controls: [VerifiedControl])] = []
        for control in controls.sorted(by: { $0.frame.midY < $1.frame.midY }) {
            if let last = rows.last, (last.top...last.bottom).contains(control.frame.midY) { rows[rows.count - 1].controls.append(control) } else { rows.append((control.frame.minY, control.frame.maxY, [control])) }
        }
        return "In it, line by line ([name] can be pressed, ▾ opens a menu, ✎ takes text, ☑ is on, ☐ is off):\n"
            + laidOut(rows.flatMap { $0.controls.sorted { $0.frame.minX < $1.frame.minX } }, words: [:], maxBytes: 4000).lines.joined(separator: "\n")
    }

    private static func laidOut(_ page: [VerifiedControl], words: [String: String], numbers: [String: Int] = [:], maxBytes: Int) -> (lines: [String], isCut: Bool) {
        let usable = Set(OnePlan.usable(page).map(\.id))
        var lines: [String] = [], line = "", span: ClosedRange<CGFloat>?, right: CGFloat = 0, bytes = 0, isCut = false, around: [VerifiedControl] = []
        for control in page {
            let isText = control.role == "AXStaticText", frame = control.frame
            let said: String
            if isText {
                let text = PreparedText.shown(control.value ?? control.label), key = PreparedText.key(text)
                guard !text.isEmpty, !around.contains(where: { (VerifiedPlan.isBox($0.role) || $0.role == DateBox.role) && $0.frame.contains(CGPoint(x: frame.midX, y: frame.midY)) || $0.frame.insetBy(dx: -2, dy: -2).contains(CGPoint(x: frame.minX, y: frame.midY)) && PreparedText.key($0.label + (words[$0.id] ?? "")).contains(key) }) else { continue }
                said = text
            } else {
                guard let mark = marked(control, words: words, usable: usable, number: numbers[control.id]) else { continue }
                around = around.suffix(5) + [control]
                said = mark
            }
            bytes += said.utf8.count + 3
            guard bytes <= maxBytes else { isCut = true; break }
            let overlap = span.map { min($0.upperBound, frame.maxY) - max($0.lowerBound, frame.minY) } ?? 0
            if !line.isEmpty, overlap >= min(frame.height, span.map { $0.upperBound - $0.lowerBound } ?? 0) * 0.5 {
                line += (isText && frame.minX - right < 12 ? " " : frame.minX - right > 24 ? " | " : " ") + said
            } else {
                if !line.isEmpty { lines.append(line) }
                (line, span) = (said, frame.minY...max(frame.minY, frame.maxY))
            }
            right = frame.maxX
        }
        if !line.isEmpty { lines.append(line) }
        return (lines, isCut)
    }

    /// How a control is shown among the words of a page.
    private static func marked(_ control: VerifiedControl, words: [String: String], usable: Set<String>, number: Int? = nil) -> String? {
        let isField = VerifiedPlan.isBox(control.role), isSecret = isField && PreparedText.isPassword(control.label), isSlider = VerifiedAXSession.sliderRoles.contains(control.role), isDate = control.role == DateBox.role
        guard control.role != "AXStaticText", isSecret || isSlider || isDate || usable.contains(control.id) else { return nil }
        let name = "[\(cut(control.label, 160))\(number.map { " #\($0)" } ?? "")]"
        if isSecret { return "✎\(name) (only the user types here)" }
        if isField { return "✎\(name)\(PreparedText.isSecret(control.label) ? "" : state(control, 400))" }
        if isDate { return "✎\(name)\(state(control, 80))" }
        if isSlider { return "slider \(name)\(state(control, 80))" }
        return switch control.role {
        case "AXCheckBox", "AXRadioButton": (control.value == "1" ? "☑" : "☐") + name
        case "AXPopUpButton", "AXMenuButton": "▾\(name)\(state(control, 80))"
        default: name + (words[control.id].map { " “\(cut($0, 200))”" } ?? "")
        }
    }

    static func told(_ document: String, isThorough: Bool = false) -> String {
        if document.allSatisfy(\.isWhitespace) { return "The cursor is in an empty document. type \"<text>\" writes in it." }
        let limit = isThorough ? 60_000 : CursorText.maxShownBytes
        // Replacing a partial UTF-8 scalar can add two bytes before the length comparison.
        let document = withoutSecrets(document, stoppingAfter: limit + 2)
        let start = String(decoding: document.utf8.prefix(limit), as: UTF8.self)
        return "The cursor is in a document that says\(start.utf8.count < document.utf8.count ? " (the start of it\(isThorough ? "" : ", screen.observe reads more"))" : ""):\n\(start)"
    }

    private static let secretPattern = #"(?i)passw|passcode|(?:api|secret|access|private)[ _-]?key|credentials?\s*[:=]|secret\s*[:=]|token\s*[:=]"#
    private static let asciiSecret = try! NSRegularExpression(pattern: secretPattern)
    private static let secret = try! Regex(secretPattern)

    private static func withoutSecrets(_ document: String, stoppingAfter limit: Int = .max) -> String {
        var remaining = document[...]
        var result = ""
        while true {
            let end = remaining.firstIndex(of: "\n") ?? remaining.endIndex
            let line = remaining[..<end]
            // ICU can rule out ASCII lines quickly. Swift decides every possible match and all Unicode text.
            let possible = !line.utf8.allSatisfy { $0 < 128 }
                || asciiSecret.firstMatch(in: String(line), range: NSRange(location: 0, length: line.utf8.count)) != nil
            result += possible && line.firstMatch(of: secret) != nil ? "(a line about a password or a key, which Perry doesn't pass on)" : line
            if end == remaining.endIndex { return result }
            result.append("\n")
            if result.utf8.count > limit { return result }
            remaining = remaining[remaining.index(after: end)...]
        }
    }

    private static let maxPaperBytes = 6000

    private static func hasState(_ control: VerifiedControl) -> Bool {
        (VerifiedPlan.isBox(control.role) || ["AXCheckBox", "AXRadioButton", "AXPopUpButton", "AXButton"].contains(control.role) || control.role == DateBox.role || VerifiedAXSession.sliderRoles.contains(control.role)) && !PreparedText.isSecret(control.label)
    }

    private static let maxControls = 120, maxTexts = 60, maxShownBytes = 4000, maxRows = 30, maxCellBytes = 3000

    static func describe(
        _ everything: [VerifiedControl], app: String, title: String, place: String? = nil, cells: VerifiedAXSession.Cells = .init(), isThorough: Bool = false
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
        usable += everything.filter { (VerifiedAXSession.sliderRoles.contains($0.role) || $0.role == DateBox.role) && $0.enabled }
        var groups: [(kind: String, names: [String])] = []
        let namesakes = namesakes(among: usable, in: everything, cells: cells)
        for control in usable.prefix(maxControls) {
            let kind = QuickPick.kind(control.role)
            let name = (namesakes[control.id] ?? cut(control.label, maxName)) + (hasState(control) ? state(control, isThorough ? 2000 : 80) : cells.selected.contains(control.id) ? " (selected)" : "")
            if let index = groups.firstIndex(where: { $0.kind == kind }) { groups[index].names.append(name) } else { groups.append((kind, [name])) }
        }
        var texts: [String] = [], bytes = 0, isCut = false
        for text in captioned(everything) where !text.isEmpty && !texts.contains(text) && !inTable.contains(text) {
            bytes += text.utf8.count
            guard bytes <= maxShownBytes, texts.count < maxTexts else { isCut = true; break }
            texts.append(text)
        }
        return "In front: \(app)\(title.isEmpty || title == app ? "" : ", “\(title)”")\(place.map { " (\($0))" } ?? "")\n"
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

    /// "Edit Details #2 (Head torch)" for the second of three buttons called Edit Details, when what they stand beside tells them apart.
    private static func namesakes(among usable: [VerifiedControl], in everything: [VerifiedControl], cells: VerifiedAXSession.Cells) -> [String: String] {
        let pressable = usable.filter { ["AXButton", "AXCheckBox", "AXPopUpButton", "AXMenuButton", "AXLink", "AXTextField"].contains($0.role) }
        let rows = everything.filter { $0.role == "AXRow" }, texts = everything.filter { $0.role == "AXStaticText" }
        lazy var byLabel = Dictionary(grouping: everything.filter { $0.enabled && $0.role != "AXStaticText" }) {
            PreparedText.key($0.label)
        }.mapValues(SpotRunner.fromTheTop)

        func numbered(_ control: VerifiedControl) -> String {
            let name = cut(control.label, 100)
            // A shortened or masked name can require value or fuzzy matching.
            guard let same = byLabel[PreparedText.key(name)] else {
                return SpotRunner.numbered(name, control, in: everything)
            }
            return SpotRunner.numbered(name, control, ordered: same)
        }

        var told: [String: String] = [:]
        for (_, same) in Dictionary(grouping: pressable, by: { PreparedText.key($0.label) }) where (2...20).contains(same.count) {
            let beside = same.map { control -> String? in
                let center = CGPoint(x: control.frame.midX, y: control.frame.midY)
                if let row = rows.last(where: { $0.frame.contains(center) }) { return cells.rows[row.id]?.first ?? row.label }
                return texts.filter { $0.frame.maxX <= control.frame.minX + 2 && ($0.frame.minY...$0.frame.maxY).contains(center.y) }.max { $0.frame.maxX < $1.frame.maxX }.map { $0.value ?? $0.label }
            }
            guard Set(beside.compactMap(\.self)).count > 1 else {
                // Two days that begin with T, side by side after the same word.
                if same.count <= 3 { for control in same { told[control.id] = numbered(control) } }
                continue
            }
            for (control, beside) in zip(same, beside) {
                if let beside { told[control.id] = "\(numbered(control)) (\(cut(beside, 40)))" }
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
        // "Input Unit" is a button that opens a menu, and only its value says which unit was chosen.
        if control.role == "AXButton", !value.contains(where: \.isLetter) || value == control.label { return "" }
        return " = \(cut(value, most))"
    }
}
