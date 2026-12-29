import AppKit
import ApplicationServices
import PerryCore
import PerryBrain
import os

/// Reads and acts on one window's accessibility tree, and proves on every call that the window is still the
/// one it was given. Every read and perform blocks on the target app, and any doubt throws instead of guessing.
actor VerifiedAXSession {
    enum Failure: Error, LocalizedError, Equatable {
        case notFrontmost, windowChanged, ambiguousWindow, modalPresent
        case timedOut, staleControl, controlChanged, unsupported, rejected, cancelled

        var errorDescription: String? {
            switch self {
            case .notFrontmost: "The app's window is not in front."
            case .windowChanged: "The window is not the one this task started in."
            case .ambiguousWindow: "I can't tell this window apart from another one."
            case .modalPresent: "A dialog, sheet or menu is open."
            case .timedOut: "The app took too long to answer."
            case .staleControl: "That control is from an earlier look at the window."
            case .controlChanged: "The control changed before I could use it."
            case .unsupported: "That action isn't supported on this control."
            case .rejected: "The app didn't accept the action."
            case .cancelled: "The task was cancelled."
            }
        }
    }

    private struct Held {
        let element: AXUIElement
        let control: VerifiedControl
        var beside: String?
        /// The part of the screen it can be seen in.
        let clip: CGRect
        var palette: Palette?
        var isInPage = false
        var date: DateBox?
    }

    /// What floats above the window and leaves it the focus: Colours, Fonts, an inspector.
    private struct Palette {
        let element: AXUIElement, id: CGWindowID, frame: CGRect
        /// Part of the window, and on top of it until it closes.
        var isPopover = false
    }

    /// The app's floating panels, by their titles, and the controls of the last reading that are in them.
    func panels() -> [(title: String, isPopover: Bool, controls: Set<String>)] {
        Dictionary(grouping: held.values.filter { $0.palette != nil }) { $0.palette!.id }.sorted { $0.key < $1.key }.map { _, held in
            held[0].palette!.isPopover ? ("", true, Set(held.map(\.control.id))) : (AXQuery.string(held[0].palette!.element, kAXTitleAttribute) ?? "", false, Set(held.map(\.control.id)))
        }
    }

    private struct FrontWindow {
        let pid: pid_t
        let id: Int64
        let bounds: CGRect
        let name: String?
    }

    private static let messagingTimeout: Float = 0.25
    private static let performBudget: Duration = .seconds(1)
    private static let maxNodes = 6000
    private static let maxDepth = 80
    private static let maxLabelLength = 300
    private static let maxValueLength = 40_000
    private static let tolerance: CGFloat = 2
    private static let collectedRoles: Set<String> = [
        "AXButton", "AXTextField", "AXTextArea", "AXStaticText", "AXCheckBox", "AXRadioButton",
        "AXPopUpButton", "AXMenuButton", "AXComboBox", "AXLink", "AXSlider", "AXIncrementor",
    ]
    static let sliderRoles: Set<String> = [kAXSliderRole, kAXIncrementorRole]
    private static let virtualizedRoles: Set<String> = ["AXList", "AXTable", "AXOutline"]
    private static let rowSubroles: Set<String> = ["AXOutlineRow", "AXTableRow"]
    private static let menuRoles: Set<String> = ["AXMenu", "AXMenuItem", "AXMenuBarItem", "AXMenuBar"]

    private let spokenLabels: Bool
    private let quick: Bool
    private let target: ScreenWindowTarget
    private let running: NSRunningApplication?
    private let app: AXUIElement
    private static let useWindowEvents = ProcessInfo.processInfo.environment["PERRY_PLAN_AX_PRESS_ONLY"] != "1"
    private let changes = AXAppChangeMonitor()
    private var readMark: Int?
    private var revision: WindowRevision?
    private var scannedAt = ContinuousClock.now
    private var lastWake = 0

    func canReuse(_ hint: ScreenTargetHint, within lifetime: Duration) -> Bool {
        guard generation == 1, !isPartial, revision?.isCurrent == true, readWindow != nil, let readMark, scannedAt.duration(to: .now) < lifetime,
              AXIsProcessTrusted(), Self.frontTarget(hint) == target else { return false }
        return changes.changeCount == readMark && scannedAt.duration(to: .now) < lifetime
    }

    private func changedSinceRead(within limit: Duration) async -> Bool {
        guard let readMark, limit > .zero else { return false }
        return await changes.wait(after: readMark, within: limit)
    }

    func waitForUpdate(runID: UUID, within limit: Duration = .milliseconds(30)) async throws {
        guard let readMark else { return try await Task.sleep(for: limit) }
        PerfMark.write("surface.wait", runID: runID)
        let changed = await changes.wait(after: max(readMark, lastWake), within: limit)
        lastWake = changes.changeCount
        try Task.checkCancellation()
        PerfMark.write(changed ? "surface.event" : "surface.fallback", runID: runID)
    }

    private var awaitingClick = false
    private var directPress: (entry: Held, window: AXUIElement)?
    private var generation = 0
    /// True when the last read was of a dialog or sheet, which only quick picks may read.
    private(set) var isDialog = false
    /// Some apps go on calling the window under a sheet the focused one. Only the sheet can be used then.
    private var isUnderSheet = false
    private var smallContainers = Set<AXUIElement>()
    private var directControls = Set<AXUIElement>()
    private struct Layout {
        let root: [AXUIElement]
        var containers: [(element: AXUIElement, children: [AXUIElement])] = []
    }
    private var checkedLayout: Layout?
    private var held: [String: Held] = [:]
    private var readWindow: (element: AXUIElement, frame: CGRect)?
    private var page: AXUIElement?
    private var pageArea = CGRect.infinite
    private var paper: [(element: AXUIElement, frame: CGRect, isOnScreen: Bool)] = []

    init(target: ScreenWindowTarget, spokenLabels: Bool = false, quick: Bool = false) {
        self.quick = quick
        self.spokenLabels = spokenLabels
        self.target = target
        running = NSRunningApplication(processIdentifier: target.processID)
        app = AXUIElementCreateApplication(target.processID)
        AXUIElementSetMessagingTimeout(app, Self.messagingTimeout)
    }

    func waitForPostedClick() async throws {
        guard awaitingClick, let readMark else { return }
        _ = await changes.wait(after: readMark, within: .milliseconds(12))
        try Task.checkCancellation()
    }

    func waitForChange(within limit: Duration) async throws {
        guard let readMark else {
            // Recheck once after subscribing so a change between the read and subscription isn't missed.
            self.readMark = changes.arm(pid: target.processID)
            if self.readMark == nil { try await Task.sleep(for: limit) }
            return
        }
        _ = await changes.wait(after: readMark, within: limit)
        try Task.checkCancellation()
    }

    func read(valueLabels: Set<String>, budget: Duration = .seconds(2), watchForClick: Bool = false, checkLayout: Bool = false) throws -> [VerifiedControl] {
        if watchForClick, readMark == nil {
            readMark = changes.arm(pid: target.processID)
            WindowFeed.live(for: target)?.observe(changes, for: target)
        }
        let deadline = ContinuousClock.now.advanced(by: budget)
        do {
            return try scan(valueLabels: valueLabels, deadline: deadline, checkLayout: checkLayout)
        } catch Failure.staleControl {
            // A control may disappear mid-walk. Restart only the read, with the original deadline.
            PerfMark.mark("plan.scan_restarted")
            try Self.check(deadline)
            return try scan(valueLabels: valueLabels, deadline: deadline, checkLayout: checkLayout)
        }
    }

    /// Only the opaque handle crosses sessions, for CFEqual. Reads and actions stay on the owning actor.
    private struct Identity: @unchecked Sendable {
        let element: AXUIElement
        let window: AXUIElement
    }

    private func identity(_ anchor: VerifiedControl) -> Identity? {
        guard let window = readWindow?.element, let original = held[anchor.id], original.control == anchor else { return nil }
        return Identity(element: original.element, window: window)
    }

    private func contains(_ anchor: VerifiedControl, original: Identity) -> Bool {
        guard !isDialog, !isWorking, let window = readWindow?.element, CFEqual(window, original.window) else { return false }
        return held.values.contains {
            $0.control.label == anchor.label && $0.control.role == anchor.role &&
            Self.near($0.control.frame, anchor.frame) && CFEqual(original.element, $0.element)
        }
    }

    func readForPlan(valueLabels: Set<String>, anchor: VerifiedControl? = nil) throws -> [VerifiedControl] {
        if let anchor {
            guard let original = identity(anchor) else { return [] }
            let controls = try guardedRead(valueLabels: valueLabels, budget: .seconds(2))
            return contains(anchor, original: original) ? controls : []
        }
        let controls = try read(valueLabels: valueLabels, watchForClick: true)
        guard !isPartial else { throw Failure.ambiguousWindow }
        return controls
    }

    private func guardedRead(valueLabels: Set<String>, budget: Duration) throws -> [VerifiedControl] {
        let controls = try read(valueLabels: valueLabels, budget: budget, watchForClick: true, checkLayout: true)
        guard !isPartial, checkedLayout != nil else { throw Failure.ambiguousWindow }
        return controls
    }

    struct ReleaseRead: Sendable {
        let session: VerifiedAXSession
        let controls: [VerifiedControl]
        fileprivate let finished: ContinuousClock.Instant
    }

    private var isButtonList: Bool {
        !isPartial && !isWorking && !isDialog && page == nil && readMark != nil && held.values.allSatisfy {
            $0.palette == nil && directControls.contains($0.element)
                && ($0.control.role == kAXButtonRole || $0.control.role == kAXStaticTextRole)
        }
    }

    private func scanOnRelease() -> ReleaseRead? {
        guard !Task.isCancelled,
              let controls = try? guardedRead(valueLabels: [], budget: QuickPick.readLimit),
              isButtonList else { return nil }
        return ReleaseRead(session: self, controls: controls, finished: .now)
    }

    @concurrent static func scanOnRelease(_ glimpse: Task<QuickView, Never>) async -> ReleaseRead? {
        guard case .controls(let controls, let session, let window, false) = await glimpse.value,
              controls.count >= 48, await session.isButtonList, !Task.isCancelled,
              !AppTools.isBrowser(window.bundleID), frontTarget(window.hint) == window else { return nil }
        PerfMark.mark("plan.release_scan")
        return await VerifiedAXSession(target: window, quick: true).scanOnRelease()
    }

    private func unchanged(_ anchor: VerifiedControl, original: Identity) -> Bool {
        contains(anchor, original: original) && revision?.isCurrent == true && readMark == changes.changeCount
    }

    private func descendants(of node: Node) -> [AXUIElement] {
        var children = quick && Self.virtualizedRoles.contains(node.role) && node.values[9] as? [AXUIElement] == nil
            ? AXQuery.elements(node.element, kAXVisibleRowsAttribute) : node.children
        if quick, ["AXTable", "AXOutline"].contains(node.role), let header = AXQuery.element(node.element, kAXHeaderAttribute) {
            children += AXQuery.elements(header, kAXChildrenAttribute)
        }
        return children
    }

    /// AppKit can draw a second button with the same name before its AX notifications arrive.
    private func validateNames(besides target: VerifiedControl, until deadline: ContinuousClock.Instant) throws {
        for other in held.values where other.control.id != target.id && !other.isInPage {
            try Self.check(deadline)
            if let title = AXQuery.string(other.element, kAXTitleAttribute), !title.isEmpty {
                guard ColourName.spoken(title) == other.control.label else { throw Failure.controlChanged }
            } else {
                let node = try Node(other.element, extra: .none)
                guard node.reading(id: other.control.id, clip: other.clip, valueLabels: [], rows: quick,
                                   beside: other.beside, isItem: other.control.role == kAXImageRole)?.label == other.control.label
                else { throw Failure.controlChanged }
            }
        }
    }

    /// The window holds more than was read.
    private(set) var isPartial = false

    private func scan(valueLabels: Set<String>, deadline: ContinuousClock.Instant, checkLayout: Bool) throws -> [VerifiedControl] {
        if readMark != nil { readMark = changes.changeCount }
        revision = WindowRevision(pid: target.processID)
        scannedAt = .now
        held.removeAll(keepingCapacity: true)
        checkedLayout = nil
        (isPartial, isWorking) = (false, false)
        (readWindow, page, paper) = (nil, nil, [])
        generation += 1
        let (window, frame, root) = try focusedRoot()
        if checkLayout {
            guard let children = AXQuery.raw(window, kAXChildrenAttribute) as? [AXUIElement] else { throw Failure.windowChanged }
            checkedLayout = Layout(root: children)
        }

        var found: [Held] = [], unnamed: [(node: Node, clip: CGRect, palette: Palette?, isInPage: Bool)] = [], nameless = unnamed, hinted: [(index: Int, node: Node)] = []
        directControls.removeAll(keepingCapacity: true)
        var nextSmall = Set<AXUIElement>()
        var queue: [(element: AXUIElement, depth: Int, clip: CGRect, isItem: Bool, palette: Palette?)] = [(window, 0, frame, false, nil)]
        var inPage = Set<AXUIElement>(), dates: [(piece: DateBox.Piece, at: Int, node: Node, clip: CGRect, palette: Palette?, isInPage: Bool)] = [], dateAreas: [(frame: CGRect, title: String)] = []
        if quick { queue += (palettes() + FloatingPiece.lists(over: target).map { Palette(element: $0.element, id: $0.id, frame: $0.frame, isPopover: true) }).map { ($0.element, 1, $0.frame, false, $0) } }
        var seen: [CFHashCode: [AXUIElement]] = [:]
        var index = 0, hasPointed = false
        while true {
            if index == queue.count {
                // A page from another site is drawn by another process, and the window can go on naming the page before it, which is gone.
                guard quick, inPage.isEmpty, !hasPointed, AppTools.isBrowser(target.bundleID) else { break }
                hasPointed = true
                guard let shown = pageUnder(CGPoint(x: frame.midX, y: frame.midY)), page.map({ !CFEqual($0, shown) }) ?? true else { break }
                PerfMark.mark("quick.page_by_place")
                page = nil
                queue.append((shown, 1, frame, false, nil))
            }
            try Self.check(deadline)
            var (element, depth, clip, isItem, palette) = queue[index]
            index += 1
            var owner: pid_t = 0
            guard AXUIElementGetPid(element, &owner) == .success, owner == target.processID || PanelItem.isTrusted(owner) else { continue }
            let isInPage = inPage.contains(element)
            let read = isInPage ? try? Node(element, extra: .none) : try depth == 0 ? root : Node(element, extra: smallContainers.contains(element) ? .children : .none)
            // A page replaces its pieces all the time, so one that has gone says nothing about the rest.
            guard let node = read, !node.hidden else { continue }
            let role = node.role
            if depth == 1, palette == nil, Self.collectedRoles.contains(role) { directControls.insert(element) }
            if role == "AXWebArea", page == nil { (page, pageArea) = (element, clip) }
            if role == "AXPage" {
                let isOnScreen = node.frame.map { $0.intersects(clip) } ?? false
                paper.append((element, node.frame ?? .zero, isOnScreen))
                if !isOnScreen { continue }
            }
            if isInPage, Self.workingRoles.contains(role), AXQuery.raw(element, kAXValueAttribute) == nil { isWorking = true }
            if quick, role == DateBox.role || isInPage && role == kAXIncrementorRole, let area = node.frame, clip.intersects(area) {
                if role == DateBox.role, isInPage {
                    dateAreas.append((area, node.title ?? ""))
                    continue
                }
                if let piece = DateBox.Piece(element, role: role, name: node.title, frame: area) {
                    dates.append((piece, found.count, node, clip, palette, isInPage))
                    continue
                }
            }
            if role != kAXImageRole || isItem, let control = node.reading(id: "g\(generation).\(found.count)", clip: clip, valueLabels: valueLabels, spokenLabels: spokenLabels, rows: quick, isItem: isItem, isInPage: isInPage) {
                if quick, node.isNamedByHint || node.isNamedByChoice { hinted.append((found.count, node)) }
                found.append(Held(element: element, control: control, clip: clip, palette: palette, isInPage: isInPage))
            } else if quick, Self.captionedRoles.contains(role), node.values[1] as? String != kAXSecureTextFieldSubrole {
                unnamed.append((node, clip, palette, isInPage))
            } else if quick, Self.pressedRoles.contains(role), !Self.windowParts.contains(node.values[1] as? String ?? ""), node.values[3] as? Bool != false {
                nameless.append((node, clip, palette, isInPage))
            }
            if Self.childlessRoles.contains(role) { continue }
            if quick, role == kAXPopoverRole, let area = node.frame, let piece = FloatingPiece.at(CGPoint(x: area.midX, y: area.midY), over: target) {
                (depth, clip, palette) = (1, area, Palette(element: element, id: piece.id, frame: piece.frame, isPopover: true))
            }
            if quick, role == "AXWebArea", let shown = Self.shown(on: element) {
                for piece in shown where !inPage.contains(piece) {
                    inPage.insert(piece)
                    queue.append((piece, depth + 1, clip, false, palette))
                }
                continue
            }
            if isInPage { continue }
            let children = descendants(of: node)
            if depth > 0, !children.isEmpty || !Self.collectedRoles.contains(role) {
                checkedLayout?.containers.append((element, children))
            }
            if children.count <= 16 && node.needsAllChildren { nextSmall.insert(element) }
            if children.isEmpty { continue }
            guard depth < Self.maxDepth else { isPartial = true; continue }
            var childClip = clip
            if role == "AXScrollArea", let area = node.frame { childClip = clip.intersection(area) }
            // An open menu hangs over the edge of its window, and is still growing when it is first read.
            if role == kAXMenuRole { childClip = .infinite }
            // A file shown as an icon is a picture with a name. Pictures anywhere else are mostly decoration.
            let holdsItems = quick && (isItem || role == kAXBrowserRole || (role == kAXListRole && node.values[1] as? String == "AXCollectionList"))
            for child in children {
                let key = CFHash(child)
                if seen[key]?.contains(where: { CFEqual($0, child) }) == true { continue }
                seen[key, default: []].append(child)
                guard queue.count < Self.maxNodes else { isPartial = true; break }
                queue.append((child, depth + 1, childClip, holdsItems, palette))
            }
        }
        guard CFEqual(try verifiedWindow().window, window) else { throw Failure.windowChanged }
        if !unnamed.isEmpty {
            let boxes = unnamed.compactMap { $0.node.frame }
            let everyText = byColumn(found.filter { $0.control.role == "AXStaticText" }, near: boxes)
            for (node, clip, palette, isInPage) in unnamed {
                // Words outside the list a box is in are about something else.
                let texts = everyText.filter { clip.intersects($0.frame) }
                let isSlider = Self.sliderRoles.contains(node.role), isBox = node.role == kAXCheckBoxRole, isField = node.role == kAXTextFieldRole
                guard let beside = node.frame.flatMap({ (isBox ? Self.captionAfter($0, among: texts) : nil) ?? Self.caption(of: $0, among: texts) ?? (isField ? Self.captionOver($0, among: texts) : nil) ?? (isSlider ? Self.captionAbove(or: $0, among: texts) ?? Self.unit(of: node.element) ?? "slider" : nil) ?? (paper.isEmpty ? nil : Self.captionFar(from: $0, among: texts, boxes: boxes)) }),
                      let control = node.reading(id: "g\(generation).\(found.count)", clip: clip, valueLabels: valueLabels, spokenLabels: spokenLabels, rows: true, beside: beside, isInPage: isInPage) else { continue }
                found.append(Held(element: node.element, control: control, beside: beside, clip: clip, palette: palette, isInPage: isInPage))
            }
        }
        if !nameless.isEmpty {
            let known = found.map(\.control), texts = known.filter { $0.role == "AXStaticText" && $0.label.contains(where: \.isLetter) }
            var told = 0
            for (node, clip, palette, isInPage) in nameless where told < Self.maxNameless {
                guard let area = node.frame, area.width >= 10, area.height >= 10, area.width <= 240, area.height <= 120, clip.contains(CGPoint(x: area.midX, y: area.midY)),
                      !known.contains(where: { $0.role != "AXStaticText" && area.insetBy(dx: -2, dy: -2).contains(CGPoint(x: $0.frame.midX, y: $0.frame.midY)) }),
                      let control = node.reading(id: "g\(generation).\(found.count)", clip: clip, valueLabels: valueLabels, spokenLabels: spokenLabels, rows: true, beside: Self.placeName(area, in: frame, among: isInPage ? [] : texts), isInPage: isInPage) else { continue }
                told += 1
                found.append(Held(element: node.element, control: control, clip: clip, palette: palette, isInPage: isInPage))
            }
        }
        if !hinted.isEmpty {
            let texts = found.map(\.control).filter { $0.role == "AXStaticText" && $0.label.hasSuffix(":") }
            for (index, node) in hinted {
                let held = found[index]
                guard let beside = node.frame.flatMap({ Self.caption(of: $0, among: texts) }),
                      let control = node.reading(id: held.control.id, clip: held.clip, valueLabels: valueLabels, spokenLabels: spokenLabels, rows: true, beside: beside, isInPage: held.isInPage) else { continue }
                found[index] = Held(element: held.element, control: control, beside: beside, clip: held.clip, palette: held.palette, isInPage: held.isInPage)
            }
        }
        if !dates.isEmpty {
            let texts = found.map(\.control).filter { $0.role == "AXStaticText" }
            var boxes: [(at: Int, held: Held)] = []
            for box in DateBox.grouped(dates.map(\.piece)) {
                guard let (_, at, node, clip, palette, isInPage) = dates.first(where: { CFEqual($0.piece.element, box.pieces[0].element) }) else { continue }
                let area = dateAreas.first { $0.frame.insetBy(dx: -2, dy: -2).contains(box.frame) }, own = box.isWritten ? area?.title : node.title
                let label = own.flatMap { $0.isEmpty ? nil : $0 } ?? Self.caption(of: area?.frame ?? box.frame, among: texts) ?? (box.hasDate ? "Date" : "Time")
                let control = VerifiedControl(id: "g\(generation).d\(boxes.count)", role: DateBox.role, label: label, value: box.told ?? "", enabled: node.values[3] as? Bool != false, frame: clip.intersection(box.frame))
                boxes.append((at, Held(element: node.element, control: control, clip: clip, palette: palette, isInPage: isInPage, date: box)))
            }
            for (at, held) in boxes.sorted(by: { $0.at > $1.at }) { found.insert(held, at: at) }
        }
        if found.contains(where: { $0.palette?.isPopover == true }) {
            let names = Set(found.filter { $0.palette?.isPopover == true && $0.control.role != "AXStaticText" }.map { PreparedText.key($0.control.label) })
            found.removeAll { $0.palette?.isPopover != true && $0.control.role != "AXStaticText" && names.contains(PreparedText.key($0.control.label)) }
        }
        if found.contains(where: { $0.palette?.isPopover == false }) {
            // A name means what it did before the palette opened.
            let names = Set(found.filter { $0.palette?.isPopover != false && $0.control.role != "AXStaticText" }.map { PreparedText.key($0.control.label) })
            found.removeAll { $0.palette?.isPopover == false && names.contains(PreparedText.key($0.control.label)) }
        }
        if found.contains(where: { Self.sliderRoles.contains($0.control.role) }) {
            // The box beside a slider takes the same number, and says it the way people do.
            let boxes = Set(found.filter { VerifiedPlan.isBox($0.control.role) }.map(\.control.label))
            found.removeAll { Self.sliderRoles.contains($0.control.role) && boxes.contains($0.control.label) }
        }
        pageIDs = found.filter(\.isInPage).map(\.control.id)
        if !isWorking { isWorking = found.contains { $0.isInPage && $0.control.role == "AXStaticText" && ($0.control.value ?? $0.control.label).wholeMatch(of: Self.workingWords) != nil } }
        held = Dictionary(uniqueKeysWithValues: found.map { ($0.control.id, $0) })
        smallContainers = nextSmall
        readWindow = (window, frame)
        return found.map(\.control)
    }

    private func pageUnder(_ point: CGPoint) -> AXUIElement? {
        var hit = AXQuery.hit(app, at: point)
        for _ in 0..<60 {
            guard let element = hit else { return nil }
            if AXQuery.string(element, kAXRoleAttribute) == "AXWebArea" { return element }
            hit = AXQuery.element(element, kAXParentAttribute)
        }
        return nil
    }

    private static let maxShown = 1500

    /// What a web page shows right now, in reading order. Safari and Chrome both answer this in one go, where walking a long page takes thousands of
    /// questions and leaves the browser too busy for anything else.
    private static func shown(on page: AXUIElement) -> [AXUIElement]? {
        pieces(of: page, ["AXResultsLimit": maxShown, "AXVisibleOnly": true])
    }

    private static func pieces(of page: AXUIElement, _ wanted: [String: Any]) -> [AXUIElement]? {
        let question = ["AXSearchKey": ["AXAnyTypeSearchKey"], "AXDirection": "AXDirectionNext"].merging(wanted) { $1 }
        var answer: CFTypeRef?
        guard AXUIElementCopyParameterizedAttributeValue(page, "AXUIElementsForSearchPredicate" as CFString, question as CFDictionary, &answer) == .success,
              let pieces = answer as? [AXUIElement], !pieces.isEmpty else { return nil }
        return pieces
    }

    var hasPage: Bool { page != nil }

    /// What the web page of the last read shows, in the order it was written.
    private(set) var pageIDs: [String] = []
    /// The page says that part of it is still on its way.
    private(set) var isWorking = false
    private static let workingRoles: Set<String> = [kAXBusyIndicatorRole, kAXProgressIndicatorRole]
    private static let workingWords = #/(?i)\W*(?:loading|please wait|wird geladen|laden|chargement|cargando|caricamento|carregando)\b.{0,30}/#

    var pageAddress: String? { page.flatMap { (AXQuery.raw($0, kAXURLAttribute) as? URL)?.absoluteString } }

    /// Everything on the page in the order it was written, as far as the time allows. What is on screen has the names of the last read. None of the
    /// rest can be acted on from this reading: `reveal` brings it into view first.
    func wholePage(budget: Duration) -> [VerifiedControl] {
        guard let page, let pieces = Self.pieces(of: page, ["AXResultsLimit": Self.maxShown]) else { return [] }
        let deadline = ContinuousClock.now + budget, shown = Dictionary(held.values.filter(\.isInPage).map { ($0.element, $0.control) }) { first, _ in first }
        let rest = Set(held.values.compactMap(\.date).flatMap { $0.pieces.dropFirst().map(\.element) })
        far = [:]
        return pieces.enumerated().compactMap { index, piece in
            if let control = shown[piece] { return control }
            if rest.contains(piece) { return nil }
            guard ContinuousClock.now < deadline, !Task.isCancelled, let control = try? Node(piece, extra: .none).reading(id: "far.\(index)", clip: .infinite, rows: quick, isInPage: true) else { return nil }
            far[control.id] = piece
            return control
        }
    }

    private var far: [String: AXUIElement] = [:]

    /// Which way the page of the last read goes on. Both ways when it scrolls in a box of its own, whose place can't be told.
    var goesOn: (up: Bool, down: Bool) {
        guard let page, let frame = AXQuery.frame(of: page), frame.height > pageArea.height + 8 else { return (true, true) }
        return (frame.minY < pageArea.minY - 8, frame.maxY > pageArea.maxY + 8)
    }

    /// What can be seen on each of these, which is nothing for one that is only a picture.
    func seen(on controls: [VerifiedControl], budget: Duration = .milliseconds(40)) -> [String: String] {
        let deadline = ContinuousClock.now + budget
        var seen: [String: String] = [:]
        for control in controls where ["AXButton", "AXLink", "AXPopUpButton", "AXMenuButton", "AXCheckBox", "AXRadioButton"].contains(control.role) {
            guard ContinuousClock.now < deadline, !Task.isCancelled else { break }
            seen[control.id] = (held[control.id]?.element ?? far[control.id]).flatMap(Self.said)
        }
        return seen
    }

    /// The words that can be seen on these, where their names say something else: "Edit title of card 9" can show "Coffee machine lease".
    static func words(on controls: [VerifiedControl], seen: [String: String]) -> [String: String] {
        var words: [String: String] = [:]
        for control in controls where !["AXCheckBox", "AXRadioButton"].contains(control.role) {
            guard let said = seen[control.id] else { continue }
            let known = PreparedText.key(control.label), new = said.split { !$0.isLetter }.filter { $0.count > 2 && !known.contains(PreparedText.key(String($0))) }
            // Safari runs a row's columns together, as in "financeInvoice due".
            let isTold = PreparedText.gist(control.label).contains(PreparedText.gist(said))
            if !new.isEmpty, !isTold { words[control.id] = said.split(whereSeparator: \.isWhitespace).joined(separator: " ") }
        }
        return words
    }

    /// Everything this shows, as copying it would give it. Safari and Chrome both answer that for a whole page within a millisecond or two.
    private static func rawText(of element: AXUIElement) -> String? {
        var range: CFTypeRef?, text: CFTypeRef?
        guard AXUIElementCopyParameterizedAttributeValue(element, "AXTextMarkerRangeForUIElement" as CFString, element, &range) == .success, let range,
              AXUIElementCopyParameterizedAttributeValue(element, "AXStringForTextMarkerRange" as CFString, range, &text) == .success else { return nil }
        return text as? String
    }

    private static func said(by element: AXUIElement) -> String? {
        rawText(of: element)?.replacing("\u{fffc}", with: "")
    }

    private static func pageLines(_ raw: String, maxBytes: Int) -> [String]? {
        var remaining = raw[...]
        var lines: [String] = []
        var bytes = 0
        var hasContent = false
        while !remaining.isEmpty {
            // Keep marker removal and trimming on complete lines, even across a byte boundary.
            var end = remaining.endIndex
            if var cut = remaining.utf8.index(remaining.startIndex, offsetBy: max(4096, maxBytes), limitedBy: end) {
                while String.Index(cut, within: remaining) == nil { remaining.utf8.formIndex(after: &cut) }
                if let newline = remaining[cut...].firstIndex(where: \.isNewline) {
                    end = remaining.index(after: newline)
                }
            }
            let chunk = remaining[..<end].replacing("\u{fffc}", with: "")
            remaining = remaining[end...]
            if !hasContent { hasContent = !chunk.allSatisfy(\.isWhitespace) }
            for line in chunk.split(whereSeparator: \.isNewline) {
                let text = line.trimmingCharacters(in: .whitespaces).replacing("\t", with: " | ")
                guard text.contains(where: { $0.isLetter || $0.isNumber }) else { continue }
                let shown = PreparedText.shown(text)
                bytes += shown.utf8.count + 1
                guard bytes <= maxBytes else { return lines }
                lines.append(shown)
            }
        }
        return hasContent ? lines : nil
    }

    /// Presses a control that something of the same window lies over, such as a cookie notice, so that a click would go to that instead. Nil when nothing does.
    func pressCovered(_ control: VerifiedControl) -> Bool? {
        guard let element = held[control.id]?.element, let hit = AXQuery.hit(app, at: CGPoint(x: control.frame.midX, y: control.frame.midY)) else { return nil }
        func holds(_ outer: AXUIElement, _ inner: AXUIElement) -> Bool {
            var at: AXUIElement? = inner
            for _ in 0..<25 {
                guard let now = at else { return false }
                if CFEqual(now, outer) { return true }
                at = AXQuery.element(now, kAXParentAttribute)
            }
            return false
        }
        guard !holds(element, hit), !holds(hit, element) else { return nil }
        PerfMark.mark("steps.covered")
        return InputDispatch.perform(element, kAXPressAction as CFString) == .success
    }

    /// Those of them that nothing lies over.
    func onTop(_ controls: [VerifiedControl]) -> [VerifiedControl] {
        controls.filter { control in
            guard let element = held[control.id]?.element,
                  var at = AXQuery.hit(app, at: CGPoint(x: control.frame.midX, y: control.frame.midY)) else { return false }
            for _ in 0..<8 {
                if CFEqual(at, element) { return true }
                guard let parent = AXQuery.element(at, kAXParentAttribute) else { return false }
                at = parent
            }
            return false
        }
    }

    func leadToTheSame(_ controls: [VerifiedControl]) -> Bool {
        let addresses = controls.map { control in held[control.id].flatMap { AXQuery.raw($0.element, kAXURLAttribute) as? URL } }
        return addresses.allSatisfy { $0 != nil } && Set(addresses).count == 1
    }

    /// Whether the web page of the last read says this anywhere, further down too.
    func pageSays(_ text: String) -> Bool {
        page.flatMap { Self.pieces(of: $0, ["AXResultsLimit": 1, "AXSearchText": text]) } != nil
    }

    private static let reachable = ["AXLinkSearchKey", "AXButtonSearchKey", "AXControlSearchKey", "AXTextFieldSearchKey"]

    /// Brings what goes by this name on the web page into view, from wherever on it that is. Returns how many go by it: one is in view, several are
    /// left where they are, and none may just not be there yet.
    func reveal(_ name: String, onlyExact: Bool = false, budget: Duration = .milliseconds(400)) async -> Int {
        guard let page else { return 0 }
        let deadline = ContinuousClock.now + budget
        func called(_ name: String, among pieces: [AXUIElement]) -> [AXUIElement] {
            var elements: [String: AXUIElement] = [:]
            let controls = pieces.prefix { _ in ContinuousClock.now < deadline && !Task.isCancelled }.enumerated().compactMap { index, piece -> VerifiedControl? in
                guard let control = try? Node(piece, extra: .none).reading(id: "\(index)", clip: .infinite, isInPage: true), control.enabled, control.role != "AXStaticText" else { return nil }
                elements[control.id] = piece
                return control
            }
            return SpotRunner.called(name, in: controls).filter { !onlyExact || PreparedText.key($0.label) == PreparedText.key(name) }.compactMap { elements[$0.id] }
        }
        var pieces = called(name, among: Self.pieces(of: page, ["AXSearchKey": Self.reachable, "AXSearchText": SpotRunner.numbered(name)?.name ?? name, "AXResultsLimit": 200]) ?? [])
        if pieces.isEmpty { pieces = called(name, among: Self.pieces(of: page, ["AXSearchKey": Self.reachable, "AXResultsLimit": Self.maxShown]) ?? []) }
        let addresses = pieces.map { AXQuery.raw($0, kAXURLAttribute) as? URL }
        guard let piece = pieces.first, pieces.count == 1 || addresses.allSatisfy({ $0 != nil && $0 == addresses[0] }) else { return pieces.count }
        guard InputDispatch.perform(piece, "AXScrollToVisible" as CFString) == .success else { return 0 }
        // Some pages glide there.
        var last: CGRect?
        for _ in 0..<40 {
            try? await Task.sleep(for: .milliseconds(16))
            let now = AXQuery.frame(of: piece)
            if now == last { break }
            last = now
        }
        return 1
    }

    /// Everything the web page of the last read says, from top to bottom.
    func pageText(maxBytes: Int, budget: Duration = .milliseconds(500)) -> [String] {
        if let page, let raw = Self.rawText(of: page), let lines = Self.pageLines(raw, maxBytes: maxBytes) { return lines }
        guard let page, let pieces = Self.pieces(of: page, ["AXSearchKey": ["AXStaticTextSearchKey"], "AXResultsLimit": 4000]) else { return [] }
        let deadline = ContinuousClock.now + budget
        var said: [String] = [], bytes = 0
        for piece in pieces {
            guard bytes < maxBytes, ContinuousClock.now < deadline, !Task.isCancelled else { break }
            guard let text = AXQuery.string(piece, kAXValueAttribute).map(PreparedText.shown), text.contains(where: { $0.isLetter || $0.isNumber }) else { continue }
            said.append(text)
            bytes += text.utf8.count
        }
        return said
    }

    func isOnPaper(_ control: VerifiedControl) -> Bool { paper.contains { $0.frame.contains(CGPoint(x: control.frame.midX, y: control.frame.midY)) } }

    private static let slowPaper = OSAllocatedUnfairLock<Int64?>(initialState: nil)

    /// What a PDF says, from the first page on screen on, each page with its number.
    func paperText(maxBytes: Int, budget: Duration = .milliseconds(400)) -> [String] {
        guard !paper.isEmpty, Self.slowPaper.withLock({ $0 }) != target.windowID else { return [] }
        let deadline = ContinuousClock.now + budget, start = paper.firstIndex(where: \.isOnScreen) ?? 0
        var said: [String] = [], bytes = 0
        for sheet in paper.dropFirst(start) {
            guard bytes < maxBytes, ContinuousClock.now < deadline, !Task.isCancelled else { break }
            let asking = ContinuousClock.now
            // Pages of nothing but odd symbols keep the app busy for seconds.
            defer { if asking.duration(to: .now) > .milliseconds(200) { Self.slowPaper.withLock { $0 = target.windowID }; PerfMark.mark("quick.slow_paper") } }
            guard let count = AXQuery.raw(sheet.element, kAXNumberOfCharactersAttribute) as? Int, count > 0 else { continue }
            var range = CFRange(location: 0, length: min(count, maxBytes)), answer: CFTypeRef?
            guard let asked = AXValueCreate(.cfRange, &range),
                  AXUIElementCopyParameterizedAttributeValue(sheet.element, kAXAttributedStringForRangeParameterizedAttribute as CFString, asked, &answer) == .success,
                  let text = (answer as? NSAttributedString)?.string else { continue }
            let lines = text.split(whereSeparator: \.isNewline).map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
            guard !lines.isEmpty else { continue }
            let place = AXQuery.batch(sheet.element, ["AXPageIndex", "AXTotalPagesDescription"])
            said.append("Page \((place?[0] as? Int).map { "\($0 + 1)" } ?? "")\((place?[1] as? String)?.firstMatch(of: #/\d+/#).map { " of \($0.0)" } ?? ""):")
            for line in lines {
                bytes += line.utf8.count + 1
                guard bytes <= maxBytes else { break }
                said.append(line)
            }
        }
        return said
    }

    /// A printed form gives whole lines, across every column: "Dog" and "Breed" are one text, with a box between them.
    private func byColumn(_ texts: [Held], near boxes: [CGRect]) -> [VerifiedControl] {
        guard !paper.isEmpty else { return texts.map(\.control) }
        let near = texts.filter { text in isOnPaper(text.control) && text.control.label.contains(" ") && boxes.contains { $0.insetBy(dx: -240, dy: -20).intersects(text.control.frame) } }
        let key = "\(target.windowID) \(near.map { "\($0.control.label)\($0.control.frame.origin)" })"
        let deadline = ContinuousClock.now + .milliseconds(150)
        let known = Self.columns.withLock { $0?.key == key ? $0?.pieces : nil }
        let pieces = known ?? Dictionary(near.compactMap { text in ContinuousClock.now < deadline ? Self.pieces(of: text).map { (text.control.label, $0) } : nil }, uniquingKeysWith: +)
        if known == nil { Self.columns.withLock { [pieces] in $0 = (key, pieces) } }
        let split = Set(near.map(\.control.id))
        return texts.flatMap { text in
            split.contains(text.control.id) ? pieces[text.control.label]?.filter { text.control.frame.insetBy(dx: -4, dy: -4).contains($0.frame) } ?? [text.control] : [text.control]
        }
    }

    private static func pieces(of text: Held) -> [VerifiedControl]? {
        guard let words = AXQuery.string(text.element, kAXValueAttribute) else { return nil }
        var pieces: [(words: String, frame: CGRect)] = []
        for word in words.split(whereSeparator: \.isWhitespace) {
            let at = NSRange(word.startIndex..<word.endIndex, in: words)
            var spot = CFRange(location: at.location, length: at.length), place: CFTypeRef?, frame = CGRect.zero
            guard let asked = AXValueCreate(.cfRange, &spot),
                  AXUIElementCopyParameterizedAttributeValue(text.element, kAXBoundsForRangeParameterizedAttribute as CFString, asked, &place) == .success,
                  let place, CFGetTypeID(place) == AXValueGetTypeID(), AXValueGetValue(unsafeDowncast(place, to: AXValue.self), .cgRect, &frame),
                  !frame.isEmpty, text.control.frame.height < frame.height * 1.8 else { return nil }
            if let last = pieces.last, (-2...max(frame.height, 10)).contains(frame.minX - last.frame.maxX) {
                pieces[pieces.count - 1] = (last.words + " " + word, last.frame.union(frame))
            } else {
                pieces.append((String(word), frame))
            }
        }
        guard pieces.count > 1 else { return nil }
        return pieces.map { VerifiedControl(id: text.control.id, role: text.control.role, label: $0.words, value: nil, enabled: true, frame: $0.frame) }
    }

    private static let columns = OSAllocatedUnfairLock<(key: String, pieces: [String: [VerifiedControl]])?>(initialState: nil)

    /// The words a box is for can stand well before it on its line, with nothing between.
    private static func captionFar(from frame: CGRect, among texts: [VerifiedControl], boxes: [CGRect]) -> String? {
        guard let near = texts.filter({ abs($0.frame.midY - frame.midY) <= 6 && (-4...240).contains(frame.minX - $0.frame.maxX) }).max(by: { $0.frame.maxX < $1.frame.maxX }),
              !boxes.contains(where: { $0 != frame && abs($0.midY - frame.midY) <= 6 && $0.minX >= near.frame.maxX - 4 && $0.maxX <= frame.minX + 4 }) else { return nil }
        return asName(near.label)
    }

    private static let childlessRoles: Set<String> = ["AXStaticText", "AXCheckBox", "AXRadioButton", "AXSlider"]

    /// Whether the web page of the last read is still on its way. Its window holds still meanwhile, or shows the page before it.
    func isLoadingPage() -> Bool {
        guard let page, let values = AXQuery.batch(page, ["AXLoaded", "AXLoadingProgress"]) else { return false }
        return values[0] as? Bool == false || (values[1] as? NSNumber).map { $0.doubleValue < 1 } == true
    }

    func isEmptyPage() -> Bool {
        page != nil && pageIDs.isEmpty && ["", "http", "abou"].contains(String((pageAddress ?? "").prefix(4))) && pageText(maxBytes: 200).isEmpty
    }

    func isComing() -> Bool { isLoadingPage() || isFilling() }

    /// Whether the page says itself that something is still to come. Some spin for as long as they are open.
    func isFilling() -> Bool {
        let key = "\(target.windowID) \(pageAddress ?? "")", now = ContinuousClock.now, isWorking = isWorking
        return Self.spinning.withLock { spinning in
            guard isWorking else { spinning[key] = nil; return false }
            if spinning[key] == nil {
                if spinning.count > 40 { spinning.removeAll() }
                spinning[key] = now
            }
            return now - spinning[key]! < Self.spinLimit
        }
    }

    private static let spinning = OSAllocatedUnfairLock(initialState: [String: ContinuousClock.Instant]())
    private static let spinLimit: Duration = .seconds(5)

    func panelItem(_ id: String) -> PanelItem? { held[id].map { PanelItem($0.element) } }

    /// The controls from the last read, with what the given ones hold now.
    func withValues(_ controls: [VerifiedControl], for wanted: (VerifiedControl) -> Bool) -> [VerifiedControl] {
        controls.map { control in
            if Self.sliderRoles.contains(control.role), let range = range(of: control.id) {
                return VerifiedControl(id: control.id, role: control.role, label: control.label, value: "\(range)", enabled: control.enabled, frame: control.frame)
            }
            if control.role == DateBox.role { return control }
            guard wanted(control), let element = held[control.id]?.element,
                  let value = VerifiedPlan.isBox(control.role) ? AXQuery.string(element, kAXValueAttribute)
                    : (AXQuery.raw(element, kAXValueAttribute) as? NSNumber)?.stringValue ?? AXQuery.string(element, kAXValueAttribute), value != control.label else { return control }
            return VerifiedControl(id: control.id, role: control.role, label: control.label, value: value, enabled: control.enabled, frame: control.frame)
        }
    }

    private static let captionedRoles: Set<String> = ["AXPopUpButton", "AXTextField", "AXCheckBox", kAXSliderRole, kAXIncrementorRole]

    private static let pressedRoles: Set<String> = ["AXButton", "AXMenuButton", "AXRadioButton", "AXLink"], maxNameless = 16
    private static let windowParts: Set<String> = [kAXCloseButtonSubrole, kAXMinimizeButtonSubrole, kAXZoomButtonSubrole, kAXFullScreenButtonSubrole, kAXIncrementArrowSubrole, kAXDecrementArrowSubrole, kAXIncrementPageSubrole, kAXDecrementPageSubrole]

    /// A button that is only a picture, and that its app gives no name, goes by where it is in its window.
    private static func placeName(_ area: CGRect, in window: CGRect, among texts: [VerifiedControl]) -> String {
        let before = texts.filter { abs($0.frame.midY - area.midY) <= 10 && $0.frame.maxX <= area.minX + 4 && area.minX - $0.frame.maxX <= 160 }.max { $0.frame.maxX < $1.frame.maxX }
        let above = texts.filter { $0.frame.maxY <= area.minY + 4 && area.minY - $0.frame.maxY < 60 && $0.frame.minX <= area.maxX + 80 && $0.frame.maxX >= area.minX - 160 }.max { $0.frame.maxY < $1.frame.maxY }
        let place = before.map { " beside “\($0.label.prefix(40))”" } ?? above.map { " under “\($0.label.prefix(40))”" } ?? ""
        let across = Int((area.midX - window.minX) / window.width * 100), down = Int((area.midY - window.minY) / window.height * 100)
        return "unnamed\(place), \(across)% across and \(down)% down"
    }

    /// Many apps leave a control without a name when the words right before it say what it is, as in "Size: [12]".
    static func caption(of frame: CGRect, among texts: [VerifiedControl]) -> String? {
        let row = texts.filter { abs($0.frame.midY - frame.midY) <= 6 && $0.frame.maxX <= frame.minX + 4 && frame.minX - $0.frame.maxX <= 40 }
        return row.max(by: { $0.frame.maxX < $1.frame.maxX }).flatMap { asName($0.label) }
    }

    /// A box to tick on a printed form has its words after it.
    private static func captionAfter(_ frame: CGRect, among texts: [VerifiedControl]) -> String? {
        let row = texts.filter { abs($0.frame.minY - frame.minY) <= 8 && $0.frame.minX >= frame.maxX - 2 && $0.frame.minX - frame.maxX <= 16 }
        return row.min(by: { $0.frame.minX < $1.frame.minX }).flatMap { asName($0.label) }
    }

    /// A box to write in on a printed form often has its words over it, at its left end. Several boxes for one number share them.
    private static func captionOver(_ frame: CGRect, among texts: [VerifiedControl]) -> String? {
        let near = texts.filter { (-6...14).contains(frame.minY - $0.frame.maxY) && $0.frame.minX <= frame.minX + 30 && $0.label.contains { $0.isLetter } }
        // Forms number their boxes: "5 Address".
        return near.max(by: { ($0.frame.minX, $0.frame.maxY) < ($1.frame.minX, $1.frame.maxY) }).flatMap { asName($0.label) }?.replacing(#/^\d{1,2}[a-z]?[.)]? (?=\p{L})/#, with: "")
    }

    private static func asName(_ words: String) -> String? {
        let words = words.split(whereSeparator: \.isWhitespace).joined(separator: " ").trimmingCharacters(in: .whitespaces.union([":"]))
        guard words.count > 1, words.contains(where: \.isLetter) else { return nil }
        guard words.count > 60 else { return words }
        let sentence = words.prefix(while: { $0 != "." && $0 != "(" && $0 != ":" }).trimmingCharacters(in: .whitespaces)
        if (8...60).contains(sentence.count) { return sentence }
        let start = words.prefix(60)
        return start.lastIndex(of: " ").map { String(start[..<$0]) }
    }

    /// A slider often has its name over or under the middle of it.
    static func captionAbove(or frame: CGRect, among texts: [VerifiedControl]) -> String? {
        let near = texts.filter { abs($0.frame.midX - frame.midX) <= 30 && min(abs($0.frame.minY - frame.maxY), abs(frame.minY - $0.frame.maxY)) <= 14 && $0.label.contains { $0.isLetter } }
        return near.count == 1 ? near[0].label.trimmingCharacters(in: .whitespaces.union([":"])) : nil
    }

    /// A wheel that says "8 minutes" and nothing else is the one for minutes.
    private static func unit(of slider: AXUIElement) -> String? {
        AXQuery.string(slider, kAXValueAttribute)?.wholeMatch(of: #/\s*-?[\d.,]+\s*(\p{L}[\p{L} ]+)/#).map { String($0.1) }
    }

    /// Where a slider or a stepper stands.
    struct Range: Sendable, CustomStringConvertible {
        let value: Double, least: Double?, most: Double?
        /// An app can keep a size as its logarithm: Font Book's 9 to 256 points come as 2.197 to 5.545.
        private let isLogarithm: Bool

        init?(_ element: AXUIElement) {
            func number(_ name: String) -> Double? {
                (AXQuery.raw(element, name) as? NSNumber)?.doubleValue ?? AXQuery.string(element, name)?.firstMatch(of: #/^\s*(-?\d+(?:\.\d+)?)\b/#).flatMap { Double($0.1) }
            }
            guard let value = number(kAXValueAttribute) else { return nil }
            let ends = [number(kAXMinValueAttribute), number(kAXMaxValueAttribute)]
            // The ends come cut to six digits, so 256 reads as 255.9999.
            let isLogarithm = ends.allSatisfy { end in end.map { $0 != $0.rounded() && $0 < 20 && abs(exp($0) - exp($0).rounded()) < 1e-3 } == true }
            func size(_ end: Double) -> Double { isLogarithm ? exp(end).rounded() : end }
            self.isLogarithm = isLogarithm
            self.value = ends.contains(value) ? size(value) : isLogarithm ? (exp(value) * 1e4).rounded() / 1e4 : value
            let isRange = if let least = ends[0], let most = ends[1] { least < most } else { true }
            (least, most) = isRange ? (ends[0].map(size), ends[1].map(size)) : (nil, nil)
        }

        /// The number the app itself takes for one of these.
        func own(_ number: Double) -> Double { isLogarithm ? log(number) : number }

        static func told(_ number: Double) -> String { number.formatted(.number.precision(.fractionLength(0...3)).grouping(.never).locale(Locale(identifier: "en_US_POSIX"))) }

        var description: String {
            guard let least, let most, least < most, most < 1e9 else { return Self.told(value) }
            return "\(Self.told(value)), from \(Self.told(least)) to \(Self.told(most))"
        }
    }

    func range(of id: String) -> Range? { held[id].flatMap { Range($0.element) } }

    /// Puts a slider or a stepper at a value, in one go where the app allows it and step by step where it doesn't. Returns where it then stands.
    func slide(_ id: String, to wanted: Double, didSend: () -> Void) async throws -> Range? {
        guard let slider = held[id], var now = Range(slider.element) else { return nil }
        var element = slider.element
        _ = try verifiedWindow()
        /// A page can draw itself anew at every step, with a new slider where this one was.
        func hasNewOne() -> Bool {
            guard let hit = AXQuery.hit(app, at: CGPoint(x: slider.control.frame.midX, y: slider.control.frame.midY)),
                  let new = sequence(first: hit, next: { AXQuery.element($0, kAXParentAttribute) }).prefix(3).first(where: { AXQuery.string($0, kAXRoleAttribute).map(Self.sliderRoles.contains) == true }),
                  !CFEqual(new, element), let read = Range(new), read.value != now.value else { return false }
            (element, now) = (new, read)
            return true
        }
        func isThere(_ range: Range) -> Bool { abs(range.value - wanted) <= max(1e-6, ((range.most ?? 0) - (range.least ?? 0)) / 1000) }
        if isThere(now) { return now }
        var isSettable: DarwinBoolean = false
        if AXUIElementIsAttributeSettable(element, kAXValueAttribute as CFString, &isSettable) == .success, isSettable.boolValue {
            didSend()
            _ = InputDispatch.set(element, kAXValueAttribute as CFString, NSNumber(value: now.own(wanted)))
            for _ in 0..<12 {
                guard let read = Range(element) else { break }
                let hasMoved = read.value != now.value
                now = read
                if isThere(read) || hasMoved { return read }
                try await Task.sleep(for: .milliseconds(8))
            }
            if hasNewOne(), isThere(now) { return now }
        }
        for _ in 0..<2000 {
            try Task.checkCancellation()
            let before = now.value
            didSend()
            guard InputDispatch.perform(element, (before < wanted ? kAXIncrementAction : kAXDecrementAction) as CFString) == .success else { break }
            for _ in 0..<12 {
                if let read = Range(element) { now = read }
                if now.value != before { break }
                try await Task.sleep(for: .milliseconds(8))
            }
            if now.value == before { _ = hasNewOne() }
            // Past it counts too: the steps the app takes don't include every number.
            if now.value == before || isThere(now) || (before < wanted) != (now.value < wanted) { break }
        }
        // A wheel, as for a timer's minutes, says it can be moved and isn't. It takes the number from the keyboard.
        let frame = held[id]?.control.frame ?? .null
        guard !isThere(now), AXQuery.raw(element, kAXValueAttribute) is String, wanted >= 0, wanted == wanted.rounded(), wanted < 1e6,
              let events = Self.clickEvents(at: CGPoint(x: frame.midX, y: frame.midY), in: target, window: target.frame, hoverFirst: true) else { return now }
        didSend()
        await Self.userLetsGo()
        for event in events { event.sendInput(to: target.processID) }
        try await Task.sleep(for: .milliseconds(40))
        guard try await Keys.type(String(Int(wanted)), to: target.processID, bundleID: target.bundleID, isInField: true) else { return now }
        for _ in 0..<60 {
            if let read = Range(element) { now = read }
            if isThere(now) { break }
            try await Task.sleep(for: .milliseconds(10))
        }
        return now
    }

    /// The date box the cursor is in, which takes a whole date as well as the part under the cursor.
    func dateAtCursor() -> VerifiedControl? {
        guard held.values.contains(where: { $0.date != nil }), let focused = AXQuery.element(app, kAXFocusedUIElementAttribute) else { return nil }
        return held.values.first { $0.date?.pieces.contains { CFEqual($0.element, focused) } == true }?.control
    }

    /// Returns what the box then says.
    func setDate(_ id: String, to words: DateWords, didSend: () -> Void) async throws -> (told: String, isRight: Bool)? {
        guard let box = held[id]?.date else { return nil }
        _ = try verifiedWindow()
        if let told = box.told, box.says(words) { return (told, true) }
        didSend()
        if box.isWritten {
            for (element, text, number) in box.keys(for: words) {
                InputDispatch.set(element, kAXFocusedAttribute as CFString, kCFBooleanTrue)
                guard try await Keys.type(text, to: target.processID, bundleID: target.bundleID, isInField: true) else { break }
                // The next part gets the cursor at once, and keys still on their way would follow it there.
                for _ in 0..<30 where (AXQuery.raw(element, kAXValueAttribute) as? NSNumber)?.intValue != number { try await Task.sleep(for: .milliseconds(5)) }
            }
        } else { box.set(words) }
        for _ in 0..<50 where !box.says(words) { try await Task.sleep(for: .milliseconds(10)) }
        return (box.told ?? "", box.says(words))
    }

    struct Cells: Sendable {
        var columns: [String] = []
        /// By the row's id.
        var rows: [String: [String]] = [:]
        var selected: Set<String> = []
        /// How many rows the list has, on screen or not.
        var total = 0
        /// "% CPU, highest first"
        var order: String?
        var isEmptyList = false
    }

    /// Column titles from the last read with no row under them, on screen or not.
    func hasEmptyList() -> Bool {
        guard let title = held.values.first(where: { $0.control.label.hasSuffix(" column") }),
              let table = AXQuery.element(title.element, kAXParentAttribute).flatMap({ AXQuery.element($0, kAXParentAttribute) }) else { return false }
        var rows: CFIndex = 0
        return AXUIElementGetAttributeValueCount(table, kAXRowsAttribute as CFString, &rows) == .success && rows == 0
    }

    /// The text in each row from the last read, which rows are selected, and the names of the columns.
    func cells(maxRows: Int, budget: Duration) -> Cells {
        let deadline = ContinuousClock.now.advanced(by: budget)
        let listed = held.values.filter { $0.control.role == "AXRow" }.sorted { $0.control.frame.minY < $1.control.frame.minY }.prefix(maxRows)
        var found = Cells()
        for row in listed {
            if AXQuery.raw(row.element, kAXSelectedAttribute) as? Bool == true { found.selected.insert(row.control.id) }
            var queue = [row.element], index = 0, texts: [String] = []
            while index < queue.count, index < 60, texts.count < 14 {
                guard ContinuousClock.now < deadline, !Task.isCancelled else { return found }
                guard let values = AXQuery.batch(queue[index], [kAXRoleAttribute, kAXValueAttribute, kAXChildrenAttribute]) else { break }
                index += 1
                if values[0] as? String == kAXPopoverRole { continue }
                if ["AXStaticText", "AXTextField"].contains(values[0] as? String), let text = values[1] as? String, !text.isEmpty { texts.append(text) }
                queue += values[2] as? [AXUIElement] ?? []
            }
            found.rows[row.control.id] = texts
        }
        guard found.rows.values.contains(where: { $0.count > 1 }), let first = listed.first,
              let table = AXQuery.element(first.element, kAXParentAttribute), let header = AXQuery.element(table, kAXHeaderAttribute) else { return found }
        var rowCount: CFIndex = 0
        if AXUIElementGetAttributeValueCount(table, kAXRowsAttribute as CFString, &rowCount) == .success { found.total = rowCount }
        // Some apps count a row or two that aren't there. With room left under the last one, these are all of them.
        if listed.count < maxRows, let last = listed.last?.control.frame, first.control.frame.height > 0, let area = AXQuery.element(table, kAXParentAttribute).flatMap(AXQuery.frame(of:)),
           area.maxY - last.maxY > first.control.frame.height * 1.5, let top = AXQuery.elements(table, kAXRowsAttribute).first.flatMap(AXQuery.frame(of:)), top.minY >= area.minY { found.total = listed.count }
        for column in AXQuery.elements(header, kAXChildrenAttribute).prefix(14) {
            let title = AXQuery.string(column, kAXTitleAttribute) ?? ""
            found.columns.append(title)
            switch AXQuery.string(column, kAXSortDirectionAttribute) {
            case kAXDescendingSortDirectionValue: found.order = "\(title), highest first"
            case kAXAscendingSortDirectionValue: found.order = "\(title), lowest first"
            default: break
            }
        }
        return found
    }

    private func palettes() -> [Palette] {
        let ids = (WindowList.copy([.optionOnScreenOnly, .excludeDesktopElements]) ?? []).filter { row in
            guard row[kCGWindowOwnerPID as String] as? pid_t == target.processID, let layer = row[kCGWindowLayer as String] as? Int, layer > 0, EnvironmentProbe.layers.contains(layer) else { return false }
            return row[kCGWindowNumber as String] as? Int64 != target.windowID && !EnvironmentProbe.isAdornment(row)
        }.compactMap { $0[kCGWindowNumber as String] as? Int64 }
        guard !ids.isEmpty else { return [] }
        return AXQuery.elements(app, kAXWindowsAttribute).compactMap { element in
            guard let id = AXQuery.windowID(element), ids.contains(id), let frame = AXQuery.frame(of: element) else { return nil }
            return Palette(element: element, id: CGWindowID(id), frame: frame)
        }
    }

    private func focusedRoot() throws -> (window: AXUIElement, frame: CGRect, node: Node) {
        guard let appValues = AXQuery.batch(app, [kAXFrontmostAttribute, kAXFocusedWindowAttribute]),
              appValues[0] as? Bool == true, let window = AXQuery.element(appValues[1]) ?? AXQuery.frontWindow(app) else { throw Failure.notFrontmost }
        let root = try Node(window, extra: smallContainers.contains(window) ? .children : .none)
        guard (root.title ?? "") == target.title, let frame = root.frame,
              Self.near(frame, CGRect(x: target.x, y: target.y, width: target.width, height: target.height))
        else { throw Failure.windowChanged }
        isDialog = quick && (root.role == kAXSheetRole || ["AXDialog", "AXSystemDialog"].contains(root.values[1] as? String ?? "")
            || AXQuery.raw(window, "AXModal") as? Bool == true)
        if isUnderSheet, let sheet = Self.sheet(in: AXQuery.elements(window, kAXChildrenAttribute)), let area = AXQuery.frame(of: sheet) {
            isDialog = true
            return (sheet, area, try Node(sheet, extra: .none))
        }
        return (window, frame, root)
    }

    /// Some pages keep the cursor where it was when a box of theirs is clicked.
    func placeCursor(in box: VerifiedControl) {
        // The window may have been read again since, and then the same box goes by another number.
        guard let element = (held[box.id] ?? held.values.first { $0.control.role == box.role && $0.control.label == box.label && Self.near($0.control.frame, box.frame) })?.element else { return }
        InputDispatch.set(element, kAXFocusedAttribute as CFString, kCFBooleanTrue)
    }

    func perform(_ action: VerifiedAction, _ control: VerifiedControl, runID: UUID? = nil) throws {
        let deadline = ContinuousClock.now.advanced(by: Self.performBudget)
        guard let entry = held[control.id], entry.control == control, let (window, _) = readWindow else {
            throw Failure.staleControl
        }
        defer { checkedLayout = nil }
        if let checkedLayout {
            try validateNames(besides: control, until: deadline)
            for (element, children) in checkedLayout.containers {
                try Self.check(deadline)
                let node = try Node(element, extra: .children)
                guard !node.hidden, descendants(of: node).elementsEqual(children, by: CFEqual) else { throw Failure.controlChanged }
            }
        }
        held.removeAll(keepingCapacity: true)
        readWindow = nil
        awaitingClick = false
        directPress = nil

        switch action {
        case .click:
            guard VerifiedPlan.pressableRoles.contains(control.role) else { throw Failure.unsupported }
            if readMark == nil { readMark = changes.arm(pid: target.processID) }
        case .setValue(let text):
            guard VerifiedPlan.isField(control.role), Self.isPlainText(text) else { throw Failure.unsupported }
        }

        try Self.check(deadline)

        let element = entry.element
        var owner: pid_t = 0
        guard AXUIElementGetPid(element, &owner) == .success, owner == target.processID || PanelItem.isTrusted(owner) else { throw Failure.controlChanged }
        let node = try Node(element, extra: .window(entry.palette.flatMap { $0.isPopover ? nil : $0.element } ?? window))
        let embedded = node.embedded
        guard let current = node.reading(id: control.id, clip: control.role == kAXMenuItemRole ? control.frame : entry.clip, rows: quick, beside: entry.beside, isItem: control.role == kAXImageRole, isInPage: entry.isInPage),
              current == control, current.enabled else { throw Failure.controlChanged }

        var takesPress = true
        switch action {
        case .click where control.role == "AXRow":
            var settable: DarwinBoolean = false
            takesPress = AXUIElementIsAttributeSettable(element, kAXSelectedAttribute as CFString, &settable) == .success && settable.boolValue
        case .click:
            var names: CFArray?
            takesPress = AXUIElementCopyActionNames(element, &names) == .success && (names as? [String])?.contains(kAXPressAction) == true
        case .setValue:
            var settable: DarwinBoolean = false
            guard AXUIElementIsAttributeSettable(element, kAXValueAttribute as CFString, &settable) == .success,
                  settable.boolValue else { throw Failure.unsupported }
        }

        try Self.check(deadline)
        let last = try verifiedWindow()
        guard CFEqual(last.window, window) else { throw Failure.windowChanged }

        try Self.check(deadline)
        let result: AXError
        switch action {
        case .click where owner != target.processID && !takesPress:
            try armDelivery(runID)
            guard PanelItem(element).press() else { throw Failure.unsupported }
            result = .success
        case .click:
            // Embedded panes and sheets can swallow a posted click, so they get the accessibility press.
            // One that takes no accessibility press can only be clicked.
            let isPanel = PanelItem.isPanel(window)
            if takesPress, owner == target.processID, control.role == kAXButtonRole, entry.palette == nil, !embedded,
               !isDialog, !isPanel, !entry.isInPage, directControls.contains(element), let runID,
               let hit = AXQuery.hit(app, at: CGPoint(x: control.frame.midX, y: control.frame.midY)), CFEqual(hit, element) {
                guard !Self.userIsPressing else { throw Failure.controlChanged }
                try Self.check(deadline)
                // AppKit can hold the reply for 100 ms after invoking a button. Never resend a timed-out
                // press. A live postcondition must settle the outcome even when the reply was prompt.
                AXUIElementSetMessagingTimeout(element, 0.008)
                defer { AXUIElementSetMessagingTimeout(element, Self.messagingTimeout) }
                try armDelivery(runID)
                PerfMark.write("plan.semantic", runID: runID)
                result = InputDispatch.perform(element, kAXPressAction as CFString)
                if result == .success || result == .cannotComplete { directPress = (entry, window) }
                break
            }
            if !takesPress && !isPanel || (!isDialog && !isPanel && !embedded && control.role != kAXMenuItemRole),
               try postClick(element, frame: control.frame, window: last.frame, palette: entry.palette, deadline: deadline, runID: runID) { return }
            try armDelivery(runID)
            if !takesPress, control.role == kAXImageRole, PanelItem(element).press() { return }
            if control.role == "AXRow", PanelItem(element).select() { return }
            guard takesPress else { throw Failure.unsupported }
            result = control.role == "AXRow"
                ? InputDispatch.set(element, kAXSelectedAttribute as CFString, kCFBooleanTrue)
                : InputDispatch.perform(element, kAXPressAction as CFString)
        case .setValue(let text):
            // A search box that isn't focused can take the words and never run the search.
            // One holding an amount keeps the old one until the new one is entered. A page takes the words without the cursor
            // and drops them.
            let runs = VerifiedPlan.runsWhenFilled(control) || (!embedded && VerifiedPlan.amount(control.value ?? "") != nil && VerifiedPlan.amount(text) != nil)
            try armDelivery(runID)
            if runs || entry.isInPage { InputDispatch.set(element, kAXFocusedAttribute as CFString, kCFBooleanTrue) }
            AXUIElementSetMessagingTimeout(element, 1)
            result = InputDispatch.set(element, kAXValueAttribute as CFString, text as CFString)
            if result == .success, runs { InputDispatch.perform(element, kAXConfirmAction as CFString) }
        }
        if result == .cannotComplete, directPress != nil, let runID {
            PerfMark.write("plan.reply_pending", runID: runID)
        } else if result != .success {
            PerfMark.markDynamic("plan.ax_error.\(result.rawValue)")
        }
        // An app that replaces the button while handling the press can answer "cannot complete" after doing it.
        // The plan's proof decides, and nothing is pressed twice.
        guard result == .success || (action == .click && [.cannotComplete, .attributeUnsupported].contains(result)) else { throw Failure.rejected }
    }

    /// A renamed native button at the same point proves a plain press. Explicit outcomes, sheets,
    /// changes elsewhere and every subsequent step still require a complete live read.
    func confirmsPress(_ before: VerifiedControl) -> Bool {
        defer { directPress = nil }
        guard let (entry, window) = directPress, entry.control == before, ToolContext.mayDispatch,
              running?.isTerminated == false, AXIsProcessTrusted(),
              Self.isFrontWindow(pid: target.processID, windowID: target.windowID),
              let current = try? Node(entry.element, extra: .window(window)), !current.embedded,
              let after = current.reading(id: before.id, clip: entry.clip),
              after.role == before.role, !after.label.isEmpty, after.label != before.label,
              Self.near(after.frame, before.frame),
              let focus = AXQuery.batch(app, [kAXFrontmostAttribute, kAXFocusedWindowAttribute]),
              focus[0] as? Bool == true, let live = AXQuery.element(focus[1]), CFEqual(live, window),
              AXQuery.windowID(live) == target.windowID, AXQuery.raw(live, "AXModal") as? Bool != true,
              let hit = AXQuery.hit(app, at: CGPoint(x: before.frame.midX, y: before.frame.midY)) else { return false }
        return CFEqual(hit, entry.element) && ToolContext.mayDispatch
    }

    private func armDelivery(_ runID: UUID?) throws {
        try ToolContext.requireDispatch()
        if readMark != nil { readMark = changes.changeCount }
        if let runID {
            WindowFeed.watchDelivery(in: target, runID: runID)
            PerfMark.write("plan.input", runID: runID)
        }
    }

    // Returning false is permitted only before posting. Never retry an unconfirmed click.
    private func postClick(_ element: AXUIElement, frame: CGRect, window: CGRect, palette: Palette?, deadline: ContinuousClock.Instant, runID: UUID?) throws -> Bool {
        let point = CGPoint(x: frame.midX, y: frame.midY)
        guard Self.useWindowEvents, let events = Self.clickEvents(at: point, in: target, window: window, palette: palette.map { ($0.id, $0.frame) }) else { return false }
        // Ask this app, never the whole screen: a system-wide question about a point under Perry's own notch is answered by
        // Perry, on this background thread, and SwiftUI locks up. The click goes to this window whatever floats above it.
        AXUIElementSetMessagingTimeout(app, 0.05)
        defer { AXUIElementSetMessagingTimeout(app, Self.messagingTimeout) }
        guard let hit = AXQuery.hit(app, at: point), Self.hits(hit, element) else { return false }
        guard !Self.userIsPressing else { throw Failure.controlChanged }
        try Self.check(deadline)
        try armDelivery(runID)
        awaitingClick = true
        for event in events { event.sendInput(to: target.processID) }
        return true
    }

    static var userIsPressing: Bool {
        CGEventSource.buttonState(.combinedSessionState, button: .left) || CGEventSource.buttonState(.combinedSessionState, button: .right)
    }

    /// A click sent while the user drags something would end their drag, so theirs goes first.
    static func userLetsGo(within limit: Duration = .seconds(3)) async {
        let deadline = ContinuousClock.now + limit
        while userIsPressing, ContinuousClock.now < deadline, !Task.isCancelled { try? await Task.sleep(for: .milliseconds(20)) }
    }

    /// One click, a double one, or turns of the wheel, addressed to a window, so the user's pointer never moves.
    static func clickEvents(at point: CGPoint, in target: ScreenWindowTarget, window: CGRect, palette: (id: CGWindowID, frame: CGRect)? = nil, hoverFirst: Bool = false, clicks: Int = 1, held: CGEventFlags = [], button: CGMouseButton = .left, wheel: WindowEyes.Wheel? = nil) -> [CGEvent]? {
        guard PerryReactionSession.windowTargetingAvailable, let id = CGWindowID(exactly: target.windowID),
              CGPreflightPostEventAccess(), let source = CGEventSource(stateID: .privateState) else { return nil }
        let there = palette ?? FloatingPiece.at(point, over: target) ?? (id, window)
        let local = CGPoint(x: point.x - there.frame.minX, y: point.y - there.frame.minY)
        let address = PerryReactionWindow(processID: target.processID, windowID: there.id)
        let group = Int64(DispatchTime.now().uptimeNanoseconds % 1_000_000_000)
        let press: [CGEventType] = button == .right ? [.rightMouseDown, .rightMouseUp] : [.leftMouseDown, .leftMouseUp]
        var types: [(CGEventType, Int64)] = hoverFirst ? [(.mouseMoved, 0)] : []
        if wheel == nil, clicks > 0 { for click in 1...Int64(clicks) { types += press.map { ($0, click) } } }
        var events = types.compactMap {
            PerryReactionSession.mouseEvent($0.0, at: point, local: local, clickState: $0.1, group: group, target: address, source: source, button: button)
        }
        guard events.count == types.count else { return nil }
        if let wheel {
            let turns = (0..<wheel.lines).compactMap { _ in PerryReactionSession.wheelEvent(wheel.step, at: point, local: local, target: address, source: source) }
            guard turns.count == wheel.lines else { return nil }
            events += turns
        }
        if !held.isEmpty { for event in events { event.flags = held } }
        return events
    }

    /// A row's own cell or text answers the hit test, so a row also accepts its descendants.
    private static func hits(_ hit: AXUIElement, _ element: AXUIElement) -> Bool {
        if CFEqual(hit, element) { return true }
        guard AXQuery.string(element, kAXRoleAttribute) == "AXRow" else { return false }
        var current = hit
        for _ in 0..<5 {
            guard let parent = AXQuery.element(current, kAXParentAttribute) else { return false }
            if CFEqual(parent, element) { return true }
            current = parent
        }
        return false
    }

    private func verifiedWindow(recheck: Bool = true) throws -> (window: AXUIElement, frame: CGRect) {
        try Self.check(nil)
        guard let running, !running.isTerminated,
              running.bundleIdentifier == target.bundleID else { throw Failure.windowChanged }
        guard let id = CGWindowID(exactly: target.windowID),
              let front = Self.frontWindow(through: id, expectedPID: target.processID), front.pid == target.processID else { throw Failure.notFrontmost }
        return try focusedWindow(checking: front, recheck: recheck)
    }

    private func focusedWindow(checking front: FrontWindow, recheck: Bool = false) throws -> (window: AXUIElement, frame: CGRect) {
        let appNames = [kAXFrontmostAttribute, kAXFocusedWindowAttribute, kAXWindowsAttribute, kAXFocusedUIElementAttribute]
        guard let appValues = AXQuery.batch(app, appNames), appValues[0] as? Bool == true,
              let window = AXQuery.element(appValues[1]) ?? AXQuery.frontWindow(app) else { throw Failure.notFrontmost }
        let names = [kAXTitleAttribute, kAXPositionAttribute, kAXSizeAttribute, "AXModal", kAXChildrenAttribute]
        guard let values = AXQuery.batch(window, names),
              (values[0] as? String ?? "") == target.title,
              let origin = AXQuery.point(values[1]),
              let size = AXQuery.size(values[2]) else { throw Failure.windowChanged }
        let frame = CGRect(origin: origin, size: size)
        guard Self.near(frame, CGRect(x: target.x, y: target.y, width: target.width, height: target.height))
        else { throw Failure.windowChanged }
        guard quick || values[3] as? Bool != true else { throw Failure.modalPresent }
        guard let windows = appValues[2] as? [AXUIElement], let children = values[4] as? [AXUIElement] else {
            throw Failure.ambiguousWindow
        }
        if let checkedLayout, !children.elementsEqual(checkedLayout.root, by: CFEqual) { throw Failure.controlChanged }
        guard front.id == target.windowID, Self.near(frame, front.bounds) || (quick && AXQuery.windowID(window) == front.id) else { throw Failure.windowChanged }
        if !quick, let name = front.name, !name.isEmpty, name != target.title { throw Failure.windowChanged }

        var matches = 0
        var containsFocused = false
        let otherNames = ["AXModal", kAXTitleAttribute, kAXPositionAttribute, kAXSizeAttribute]
        for other in windows {
            if CFEqual(other, window) {
                matches += 1
                containsFocused = true
                continue
            }
            guard let values = AXQuery.batch(other, otherNames) else {
                // An auxiliary window may disappear between enumeration and inspection.
                guard recheck else { throw Failure.ambiguousWindow }
                let fresh = try verifiedWindow(recheck: false)
                guard CFEqual(fresh.window, window) else { throw Failure.windowChanged }
                return fresh
            }
            if values[0] as? Bool == true { throw Failure.modalPresent }
            if (values[1] as? String ?? "") == target.title, !quick || AXQuery.windowID(other).map({ $0 == target.windowID }) ?? true,
               let origin = AXQuery.point(values[2]), let size = AXQuery.size(values[3]),
               Self.near(CGRect(origin: origin, size: size), frame) {
                matches += 1
            }
        }
        // A sheet is not in the app's window list. It counts only while the window it belongs to is. "Replace the file?" is a sheet on the sheet for saving.
        if quick, !containsFocused {
            var owner = window
            for _ in 0..<3 where AXQuery.string(owner, kAXRoleAttribute) == kAXSheetRole { owner = AXQuery.element(owner, kAXParentAttribute) ?? owner }
            if windows.contains(where: { CFEqual($0, owner) }) {
                matches += 1
                containsFocused = true
            }
        }
        guard matches == 1, containsFocused else { throw Failure.ambiguousWindow }

        // The live child list catches sheets added after the scan. A known native control's role was
        // already fetched in the same generation. Never use it after an event or for a virtualized page.
        let same = readMark != nil && readMark == changes.changeCount && revision?.isCurrent == true && page == nil && !isPartial
        let sheet = children.first { child in
            if same, directControls.contains(child) { return false }
            return AXQuery.string(child, kAXRoleAttribute) == kAXSheetRole
        }
        guard sheet == nil || quick else { throw Failure.modalPresent }
        guard isUnderSheet == (sheet != nil) else {
            isUnderSheet = sheet != nil
            throw Failure.staleControl
        }
        if let focused = AXQuery.element(appValues[3]), Self.menuRoles.contains(AXQuery.string(focused, kAXRoleAttribute) ?? "") {
            throw Failure.modalPresent
        }
        guard let sheet else { return (window, frame) }
        guard let area = AXQuery.frame(of: sheet) else { throw Failure.staleControl }
        return (sheet, area)
    }

    private static func sheet(in children: [AXUIElement]) -> AXUIElement? { children.first { AXQuery.string($0, kAXRoleAttribute) == kAXSheetRole } }

    private static func check(_ deadline: ContinuousClock.Instant?) throws {
        if !ToolContext.mayDispatch { throw Failure.cancelled }
        if let deadline, ContinuousClock.now >= deadline { throw Failure.timedOut }
    }

    private static func near(_ a: CGRect, _ b: CGRect) -> Bool {
        abs(a.minX - b.minX) <= tolerance && abs(a.minY - b.minY) <= tolerance
            && abs(a.width - b.width) <= tolerance && abs(a.height - b.height) <= tolerance
    }

    struct LocalPreparation: Sendable {
        let window: ScreenWindowTarget
        let session: VerifiedAXSession
        let callID: String
        let values: [String: String]
        /// Set when the target was found by looking, so the press is checked against pixels instead of a control.
        var seen: WindowEyes.Target?
        var anchor: VerifiedControl?
        var releaseRead: Task<ReleaseRead?, Never>?

        /// A completed speculative read is never a dispatch permit. Only join an active scan while
        /// holding the worker, then check the original element, events and live window again.
        func joinRead() async -> ReleaseRead? {
            let requested = ContinuousClock.now
            guard let anchor, let releaseRead, !releaseRead.isCancelled, let fresh = await releaseRead.value,
                  fresh.finished >= requested, !Task.isCancelled, fresh.session.target == window,
                  let original = await session.identity(anchor),
                  await fresh.session.unchanged(anchor, original: original) else { return nil }
            return fresh
        }
    }

    struct LabelScan: Sendable {
        fileprivate let session: VerifiedAXSession
        fileprivate let controls: [VerifiedControl]
        fileprivate let captured: ContinuousClock.Instant

        var isFresh: Bool { captured.duration(to: .now) < .milliseconds(200) }

        func changed(within limit: Duration) async -> Bool {
            await session.changedSinceRead(within: limit)
        }

        func match(_ command: VerifiedPlanCompiler.Compiled, target: ScreenTargetHint) async -> LocalPreparation? {
            guard !Task.isCancelled else { return nil }
            guard isFresh else { PerfMark.mark("plan.preflight_expired"); return nil }
            guard session.target.hint == target else { PerfMark.mark("plan.preflight_moved"); return nil }
            let bound = await session.bind(command, to: controls)
            if bound == nil { PerfMark.mark("plan.preflight_changed") }
            return bound
        }
    }

    /// Partials read labels only. Only the confirmed request can select which values to read.
    private func bind(_ command: VerifiedPlanCompiler.Compiled, to labels: [VerifiedControl]) -> LocalPreparation? {
        guard generation == 1, revision?.isCurrent == true, let readMark, changes.changeCount == readMark, !isPartial,
              !Task.isCancelled, AXIsProcessTrusted() else { return nil }
        let edits = command.intent.edits
        if !edits.isEmpty {
            guard let original = readWindow?.element, let live = try? verifiedWindow().window, CFEqual(original, live) else { return nil }
        }
        let controls = edits.isEmpty ? labels : withValues(labels) { field in
            field.role == "AXTextField" && edits.contains { field.matches($0.label, spoken: true) }
        }
        guard changes.changeCount == readMark, command.intent.isReady(in: controls, spokenLabels: true) else { return nil }
        var values: [String: String] = [:]
        for edit in edits { values[edit.label] = controls.first { $0.matches(edit.label, spoken: true) }?.value }
        return LocalPreparation(window: target, session: self, callID: command.call.id, values: values)
    }


    @concurrent static func scanLabels(hint: ScreenTargetHint) async -> LabelScan? {
        guard let session = foregroundSession(hint, id: UUID(), spokenLabels: true),
              let controls = try? await session.read(valueLabels: [], budget: QuickPick.readLimit, watchForClick: true) else { return nil }
        return LabelScan(session: session, controls: controls, captured: .now)
    }

    private static func foregroundSession(_ hint: ScreenTargetHint, id sessionID: UUID, spokenLabels: Bool, quick: Bool = false) -> VerifiedAXSession? {
        guard !Task.isCancelled, let bundle = hint.bundleID, let pid = hint.processID, let number = hint.windowID,
              let id = CGWindowID(exactly: number), NSRunningApplication(processIdentifier: pid)?.bundleIdentifier == bundle,
              let front = frontWindow(through: id, expectedPID: pid), front.pid == pid, front.id == number,
              let title = windowTitle(front, hint: hint, pid: pid, quick: quick),
              ![title, front.name ?? ""].contains(where: { TrustGuard().isWindowBlocked(WindowContext(appBundleID: bundle, title: $0)) })
        else { return nil }
        // The window server moves and grows a window on its way to the front, while the app already goes by the place it ends up.
        let bounds = (quick ? WindowFlight.end(of: number, pid: pid) : nil) ?? front.bounds
        let target = ScreenWindowTarget(
            bundleID: bundle, processID: pid, windowID: number, 
            title: title, x: bounds.minX, y: bounds.minY, width: bounds.width, height: bounds.height, isOnScreen: true
        )
        return VerifiedAXSession(target: target, spokenLabels: spokenLabels, quick: quick)
    }

    /// Quick picks use the title accessibility reports. The window server's copy is missing in System Settings, lags while
    /// a page loads, and leaves out subtitles in apps such as Mail. The process, window number and frame stay pinned.
    private static func windowTitle(_ front: FrontWindow, hint: ScreenTargetHint, pid: pid_t, quick: Bool) -> String? {
        guard quick else {
            guard let title = front.name ?? hint.windowTitle, !title.isEmpty,
                  hint.windowTitle == nil || hint.windowTitle == title else { return nil }
            return title
        }
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, messagingTimeout)
        guard let window = AXQuery.frontWindow(app) else { return front.name ?? hint.windowTitle ?? "" }
        return AXQuery.string(window, kAXTitleAttribute) ?? ""
    }

    @concurrent static func prepare(_ command: VerifiedPlanCompiler.Compiled, hint: ScreenTargetHint, runID: UUID, spokenLabels: Bool = false) async -> LocalPreparation? {
        PerfMark.write("plan.prepare", runID: runID)
        defer { PerfMark.write("plan.prepared", runID: runID) }
        guard let session = foregroundSession(hint, id: runID, spokenLabels: spokenLabels) else {
            PerfMark.write("plan.prepare_failed.window", runID: runID)
            return nil
        }
        let intent = command.intent
        // A click has no field values to bind ahead of time. The plan checks its complete precondition
        // in the foreground worker immediately before acting, including absence of the expected label.
        if intent.edits.isEmpty {
            return LocalPreparation(window: session.target, session: session, callID: command.call.id, values: [:])
        }
        let fields = Set(intent.edits.map(\.label))
        let controls: [VerifiedControl]
        do {
            controls = try await session.read(valueLabels: fields, budget: QuickPick.readLimit, watchForClick: true)
        } catch {
            if let failure = error as? Failure { PerfMark.write("plan.prepare_failed.\(failure)", runID: runID) }
            return nil
        }
        guard !(await session.isPartial), intent.isReady(in: controls, spokenLabels: spokenLabels) else {
            PerfMark.write("plan.prepare_failed.unready", runID: runID)
            return nil
        }
        var values: [String: String] = [:]
        for label in fields {
            values[label] = controls.first { $0.matches(label, spoken: spokenLabels) }?.value
        }
        return LocalPreparation(window: session.target, session: session, callID: command.call.id, values: values)
    }

    /// The window a quick pick would use, if it is in front and allowed.
    static func frontTarget(_ hint: ScreenTargetHint) -> ScreenWindowTarget? {
        foregroundSession(hint, id: UUID(), spokenLabels: false, quick: true)?.target
    }

    /// Stage Manager can activate a window before its final bounds reach the window server.
    @concurrent static func readyTarget(_ hint: ScreenTargetHint) async throws -> ScreenWindowTarget? {
        guard let pid = hint.processID, hint.windowID != nil else { return nil }
        let deadline = ContinuousClock.now + .milliseconds(900)
        repeat {
            try Task.checkCancellation()
            if let target = frontTarget(hint) { return target }
            guard EnvironmentProbe.frontmostTarget() == hint else { return nil }
            await WindowRevision(pid: pid).wait(within: .milliseconds(16))
        } while ContinuousClock.now < deadline
        return nil
    }

    /// Retry a pending lookup without rebuilding the observer or losing the container index.
    /// A fresh scan still verifies the focused window and all controls.
    func refresh(_ hint: ScreenTargetHint, budget: Duration) -> QuickView? {
        guard quick, hint == target.hint, !Task.isCancelled, !isDialog,
              !TrustGuard().isWindowBlocked(WindowContext(appBundleID: target.bundleID, title: target.title)),
              Self.isFrontWindow(pid: target.processID, windowID: target.windowID),
              let controls = try? read(valueLabels: [], budget: budget) else { return nil }
        return .controls(controls, session: self, window: target, isDialog: isDialog)
    }

    /// Watching for what a click changes takes the app a dozen answers, so only a session that may click asks for it.
    @concurrent static func open(
        _ hint: ScreenTargetHint, runID: UUID, budget: Duration, mayClick: Bool = false, valueLabels: Set<String> = []
    ) async -> QuickView {
        if let pid = hint.processID, !Keys.isAnswering(pid) {
            PerfMark.write("quick.app_busy", runID: runID)
            return .unavailable
        }
        guard let session = foregroundSession(hint, id: runID, spokenLabels: false, quick: true) else {
            PerfMark.write("quick.window_unavailable", runID: runID)
            return .unavailable
        }
        do {
            let controls = try await session.read(valueLabels: valueLabels, budget: budget, watchForClick: mayClick)
            return .controls(controls, session: session, window: session.target, isDialog: await session.isDialog)
        } catch {
            guard let failure = error as? Failure else { return .unavailable }
            PerfMark.write("quick.read_failed.\(failure)", runID: runID)
            switch failure {
            case .timedOut: return .unreadable(session: session, window: session.target, isEmpty: false)
            case .notFrontmost where session.running?.isActive == true: return .unreadable(session: session, window: session.target, isEmpty: true)
            default: return .unavailable
            }
        }
    }

    enum QuickView: Sendable {
        func waitForUpdate(runID: UUID, within limit: Duration = .milliseconds(30)) async throws {
            switch self {
            case .controls(_, let session, _, _), .unreadable(let session, _, _):
                try await session.waitForUpdate(runID: runID, within: limit)
            case .unavailable: try await Task.sleep(for: limit)
            }
        }

        var isUnavailable: Bool { if case .unavailable = self { true } else { false } }

        case controls([VerifiedControl], session: VerifiedAXSession, window: ScreenWindowTarget, isDialog: Bool)
        /// The window is safe to use but its controls could not be listed. `isEmpty` means the app describes nothing at all.
        case unreadable(session: VerifiedAXSession, window: ScreenWindowTarget, isEmpty: Bool)
        /// Not in front, protected, or in the middle of something. Never look at it another way.
        case unavailable
    }

    static func isFrontWindow(pid: pid_t, windowID: Int64) -> Bool {
        guard let id = CGWindowID(exactly: windowID), let front = frontWindow(through: id, expectedPID: pid) else { return false }
        return front.id == windowID && front.pid == pid
    }

    private static func frontWindow(through id: CGWindowID, expectedPID: pid_t) -> FrontWindow? {
        let list = WindowList.copy([.optionOnScreenAboveWindow, .optionIncludingWindow, .excludeDesktopElements], id)
        for window in list ?? [] {
            guard window[kCGWindowIsOnscreen as String] as? Bool == true,
                  let layer = window[kCGWindowLayer as String] as? Int, layer == 0 || (EnvironmentProbe.layers.contains(layer) && window[kCGWindowNumber as String] as? Int64 == Int64(id)),
                  (window[kCGWindowAlpha as String] as? Double ?? 1) > 0,
                  let bounds = (window[kCGWindowBounds as String] as? NSDictionary)
                      .flatMap({ CGRect(dictionaryRepresentation: $0 as CFDictionary) }),
                  bounds.width > 1, bounds.height > 1, !EnvironmentProbe.isAdornment(window),
                  let pid = window[kCGWindowOwnerPID as String] as? pid_t,
                  let id = window[kCGWindowNumber as String] as? Int64 else { continue }
            // WindowManager owns layer-zero decorations even when another app has focus.
            if pid != expectedPID, NSRunningApplication(processIdentifier: pid)?.bundleIdentifier == "com.apple.WindowManager" { continue }
            return FrontWindow(pid: pid, id: id, bounds: bounds, name: window[kCGWindowName as String] as? String)
        }
        return nil
    }

    private static func isPlainText(_ text: String) -> Bool {
        text.utf16.count <= maxValueLength && !text.unicodeScalars.contains { $0.properties.generalCategory == .control }
    }

    private static func text(_ element: AXUIElement, _ attribute: String) -> String? {
        guard let value = AXQuery.string(element, attribute), value.utf16.count <= maxLabelLength,
              value.contains(where: { !$0.isWhitespace }) else { return nil }
        return value
    }

    private struct Node {
        private static let attributes = [
            kAXRoleAttribute, kAXSubroleAttribute, kAXHiddenAttribute, kAXEnabledAttribute,
            kAXPositionAttribute, kAXSizeAttribute, kAXTitleAttribute, kAXDescriptionAttribute,
            kAXPlaceholderValueAttribute, kAXVisibleChildrenAttribute, kAXTitleUIElementAttribute
        ]
        let element: AXUIElement
        let role: String
        let values: [Any]
        private(set) var embedded = false

        // Prior size selects which attributes to ask for. Never reuse the previous children.
        private static let withChildren = attributes + [kAXChildrenAttribute]

        private static let withWindow = attributes + [kAXWindowAttribute]
        enum Extra { case none, children, window(AXUIElement) }

        init(_ element: AXUIElement, extra: Extra) throws {
            let attributes: [String]
            switch extra {
            case .none: attributes = Self.attributes
            case .children: attributes = Self.withChildren
            case .window: attributes = Self.withWindow
            }
            guard let values = AXQuery.batch(element, attributes),
                  let role = values[0] as? String else { throw Failure.staleControl }
            self.element = element
            self.role = role
            if case .window(let expected) = extra {
                let container = AXQuery.element(values[Self.attributes.count]) ?? AXQuery.element(element, kAXWindowAttribute)
                embedded = container.map { CFEqual($0, expected) } != true
                guard !embedded || Self.isInside(element, expected) else { throw Failure.controlChanged }
                self.values = Array(values.prefix(Self.attributes.count))
            } else {
                self.values = values
            }
        }

        /// Embedded panes, as in System Settings, report no window, and a sheet's controls may report the window behind it.
        private static func isInside(_ element: AXUIElement, _ window: AXUIElement) -> Bool {
            var current = element
            for _ in 0..<maxDepth {
                guard let parent = AXQuery.element(current, kAXParentAttribute) else { return false }
                if CFEqual(parent, window) { return true }
                current = parent
            }
            return false
        }

        var needsAllChildren: Bool {
            !(values[9] is [AXUIElement]) && !virtualizedRoles.contains(role)
        }

        var children: [AXUIElement] {
            // The holder of a PDF's pages in Safari says that none of them is visible.
            if let visible = values[9] as? [AXUIElement], !visible.isEmpty || role != kAXGroupRole { return visible }
            if virtualizedRoles.contains(role) { return [] }
            if values.count == Self.withChildren.count {
                if let all = values[11] as? [AXUIElement] { return all }
                let raw = values[11] as CFTypeRef
                var error = AXError.success
                if CFGetTypeID(raw) == AXValueGetTypeID(),
                   AXValueGetValue(raw as! AXValue, .axError, &error),
                   error == .noValue || error == .attributeUnsupported { return [] }
            }
            return AXQuery.elements(element, kAXChildrenAttribute)
        }

        var title: String? { values[6] as? String }
        var hidden: Bool { values[2] as? Bool == true }
        var frame: CGRect? {
            guard let point = AXQuery.point(values[4]),
                  let size = AXQuery.size(values[5]) else { return nil }
            return CGRect(origin: point, size: size)
        }

        private func label() -> String? {
            for index in [6, 7] {
                if let text = values[index] as? String, !text.isEmpty { return ColourName.spoken(text) }
            }
            if role == "AXStaticText" { return text(element, kAXValueAttribute) }
            if let title = AXQuery.element(values[10]) {
                return text(title, kAXValueAttribute) ?? text(title, kAXTitleAttribute)
            }
            return values[8] as? String
        }

        /// All that names it is the grey example in it, which goes away as soon as something is typed.
        var isNamedByHint: Bool {
            role == "AXTextField" && values[1] as? String != "AXSearchField" && [6, 7].allSatisfy { (values[$0] as? String)?.isEmpty != false }
                && AXQuery.element(values[10]) == nil && (values[8] as? String)?.isEmpty == false
        }

        /// All that names a menu button is what is chosen in it, which is another name as soon as something else is.
        var isNamedByChoice: Bool {
            role == "AXPopUpButton" && AXQuery.element(values[10]) == nil && (values[7] as? String)?.isEmpty != false
                && ((values[6] as? String)?.isEmpty != false || values[6] as? String == AXQuery.string(element, kAXValueAttribute))
        }

        private func unnamedSearchField(_ quick: Bool) -> String? {
            quick && role == "AXTextField" && values[1] as? String == "AXSearchField" ? "Search field" : nil
        }

        /// A page's editor often has no name at all, and it is what the page is for.
        private func unnamedBox(_ quick: Bool, _ isInPage: Bool) -> String? {
            quick && isInPage && (role == kAXTextAreaRole || role == kAXComboBoxRole) ? "text box" : nil
        }

        /// A menu button nobody named shows what is chosen in it.
        private func unnamedChoice(_ quick: Bool) -> String? {
            quick && role == "AXPopUpButton" ? text(element, kAXValueAttribute) : nil
        }

        /// The first text in the row. Nil when the row holds its own control, which is collected separately.
        private func rowLabel() -> String? {
            var queue = AXQuery.elements(element, kAXChildrenAttribute), index = 0
            while index < queue.count, index < 12 {
                let child = queue[index]
                index += 1
                switch AXQuery.string(child, kAXRoleAttribute) {
                case "AXStaticText", "AXTextField": return text(child, kAXValueAttribute)
                case "AXButton", "AXLink", "AXCheckBox", "AXRadioButton", "AXPopUpButton", "AXMenuButton": return nil
                default: queue += AXQuery.elements(child, kAXChildrenAttribute)
                }
            }
            return nil
        }

        func reading(id: String, clip: CGRect, valueLabels: Set<String>? = nil, spokenLabels: Bool = false, rows: Bool = false, beside: String? = nil, isItem: Bool = false, isInPage: Bool = false) -> VerifiedControl? {
            // In columns the name of a file is a box for words, for when it is renamed.
            let isName = isItem && role == "AXTextField" && values[1] as? String != kAXSecureTextFieldSubrole
            // A heading often shares its name with a tab.
            let isHeading = values[1] as? String == kAXSortButtonSubrole
            let isRow = rows && role == "AXRow" && rowSubroles.contains(values[1] as? String ?? "")
            guard !hidden, isRow || collectedRoles.contains(role) || (rows && [kAXMenuItemRole, kAXImageRole].contains(role)), let frame, !frame.isEmpty, clip.intersects(frame),
                  let label = isRow ? rowLabel() : isName ? text(element, kAXValueAttribute) : isHeading ? label().map { $0 + " column" } : (beside != nil && (isNamedByHint || isNamedByChoice) ? beside : nil) ?? label() ?? unnamedSearchField(rows) ?? beside ?? unnamedChoice(rows) ?? unnamedBox(rows, isInPage), !label.isEmpty, label.utf16.count <= maxLabelLength else { return nil }
            let subrole = values[1] as? String ?? ""
            // "Edit field" is what Calculator calls its display. What it shows is the value.
            let display = rows && role == "AXStaticText" && [6, 7].contains { (values[$0] as? String)?.isEmpty == false }
            let plain = role == "AXTextField" && subrole.isEmpty
            let reported = isName ? kAXImageRole : role == "AXTextField" && !plain ? "AXTextField." + subrole : isInPage && [kAXTextAreaRole, kAXComboBoxRole].contains(role) ? "AXTextField." + role : role
            let state = isRow ? kAXSelectedAttribute : role == "AXCheckBox" || role == "AXRadioButton" ? kAXValueAttribute : nil
            let wantsValue = valueLabels?.contains { $0 == label || (spokenLabels && $0.caseInsensitiveCompare(label) == .orderedSame) } ?? true
            return VerifiedControl(
                id: id, role: reported, label: label,
                value: display ? text(element, kAXValueAttribute) : !wantsValue ? nil : VerifiedPlan.isBox(reported) ? AXQuery.string(element, kAXValueAttribute)
                    : state.flatMap { (AXQuery.raw(element, $0) as? NSNumber)?.stringValue },
                enabled: isRow || values[3] as? Bool != false, frame: clip.intersection(frame))
        }
    }
}
