import AppKit
import ApplicationServices
import PerryCore

/// Reads and acts on one window's accessibility tree, and proves on every call that the window is still the
/// one it was given. Every read and perform blocks on the target app, and any doubt throws instead of guessing.
actor VerifiedAXSession {
    enum Failure: Error, LocalizedError, Equatable {
        case notFrontmost, windowChanged, ambiguousWindow, modalPresent
        case timedOut, staleControl, controlChanged, unsupported, rejected, cancelled

        static let leftWindow: [Self] = [.notFrontmost, .windowChanged, .ambiguousWindow, .modalPresent]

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
    }

    /// What floats above the window and leaves it the focus: Colours, Fonts, an inspector.
    private struct Palette {
        let element: AXUIElement, id: CGWindowID, frame: CGRect
    }

    /// The app's floating panels, by their titles, and the controls of the last reading that are in them.
    func panels() -> [(title: String, controls: Set<String>)] {
        Dictionary(grouping: held.values.filter { $0.palette != nil }) { $0.palette!.id }.sorted { $0.key < $1.key }.map { _, held in
            (AXQuery.string(held[0].palette!.element, kAXTitleAttribute) ?? "", Set(held.map(\.control.id)))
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
    private var awaitingClick = false
    private var generation = 0
    /// True when the last read was of a dialog or sheet, which only quick picks may read.
    private(set) var isDialog = false
    /// Some apps go on calling the window under a sheet the focused one. Only the sheet can be used then.
    private var isUnderSheet = false
    private var smallContainers = Set<AXUIElement>()
    private var held: [String: Held] = [:]
    private var readWindow: (element: AXUIElement, frame: CGRect)?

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

    func read(valueLabels: Set<String>, budget: Duration = .seconds(2), watchForClick: Bool = false) throws -> [VerifiedControl] {
        if watchForClick, readMark == nil { readMark = changes.arm(pid: target.processID) }
        let deadline = ContinuousClock.now.advanced(by: budget)
        do {
            return try scan(valueLabels: valueLabels, deadline: deadline)
        } catch Failure.staleControl {
            // A control may disappear mid-walk. Restart only the read, with the original deadline.
            PerfMark.mark("plan.scan_restarted")
            try Self.check(deadline)
            return try scan(valueLabels: valueLabels, deadline: deadline)
        }
    }

    /// The window holds more than was read.
    private(set) var isPartial = false

    private func scan(valueLabels: Set<String>, deadline: ContinuousClock.Instant) throws -> [VerifiedControl] {
        if readMark != nil { readMark = changes.changeCount }
        held = [:]
        isPartial = false
        readWindow = nil
        generation += 1
        let (window, frame, root) = try focusedRoot()

        var found: [Held] = [], unnamed: [(node: Node, clip: CGRect, palette: Palette?)] = [], hinted: [(index: Int, node: Node)] = []
        var nextSmall = Set<AXUIElement>()
        var queue: [(element: AXUIElement, depth: Int, clip: CGRect, isItem: Bool, palette: Palette?)] = [(window, 0, frame, false, nil)]
        if quick { queue += palettes().map { ($0.element, 1, $0.frame, false, $0) } }
        var seen: [CFHashCode: [AXUIElement]] = [:]
        var index = 0
        while index < queue.count {
            try Self.check(deadline)
            let (element, depth, clip, isItem, palette) = queue[index]
            index += 1
            var owner: pid_t = 0
            guard AXUIElementGetPid(element, &owner) == .success, owner == target.processID || PanelItem.isTrusted(owner) else { continue }
            let node = try depth == 0 ? root : Node(element, extra: smallContainers.contains(element) ? .children : .none)
            if node.hidden { continue }
            let role = node.role
            if role != kAXImageRole || isItem, let control = node.reading(id: "g\(generation).\(found.count)", clip: clip, valueLabels: valueLabels, spokenLabels: spokenLabels, rows: quick, isItem: isItem) {
                if quick, node.isNamedByHint { hinted.append((found.count, node)) }
                found.append(Held(element: element, control: control, clip: clip, palette: palette))
            } else if quick, Self.captionedRoles.contains(role), node.values[1] as? String != kAXSecureTextFieldSubrole {
                unnamed.append((node, clip, palette))
            }
            if Self.childlessRoles.contains(role) { continue }
            var children = quick && Self.virtualizedRoles.contains(role) && node.values[9] as? [AXUIElement] == nil
                ? AXQuery.elements(element, kAXVisibleRowsAttribute) : node.children
            if quick, ["AXTable", "AXOutline"].contains(role), let header = AXQuery.element(element, kAXHeaderAttribute) {
                children += AXQuery.elements(header, kAXChildrenAttribute)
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
            let texts = found.map(\.control).filter { $0.role == "AXStaticText" }
            for (node, clip, palette) in unnamed {
                let isSlider = Self.sliderRoles.contains(node.role)
                guard let beside = node.frame.flatMap({ Self.caption(of: $0, among: texts) ?? (isSlider ? Self.captionAbove(or: $0, among: texts) ?? "slider" : nil) }),
                      let control = node.reading(id: "g\(generation).\(found.count)", clip: clip, valueLabels: valueLabels, spokenLabels: spokenLabels, rows: true, beside: beside) else { continue }
                found.append(Held(element: node.element, control: control, beside: beside, clip: clip, palette: palette))
            }
        }
        if !hinted.isEmpty {
            let texts = found.map(\.control).filter { $0.role == "AXStaticText" && $0.label.hasSuffix(":") }
            for (index, node) in hinted {
                let held = found[index]
                guard let beside = node.frame.flatMap({ Self.caption(of: $0, among: texts) }),
                      let control = node.reading(id: held.control.id, clip: held.clip, valueLabels: valueLabels, spokenLabels: spokenLabels, rows: true, beside: beside) else { continue }
                found[index] = Held(element: held.element, control: control, beside: beside, clip: held.clip, palette: held.palette)
            }
        }
        if found.contains(where: { $0.palette != nil }) {
            // A name means what it did before the palette opened.
            let names = Set(found.filter { $0.palette == nil && $0.control.role != "AXStaticText" }.map { PreparedText.key($0.control.label) })
            found.removeAll { $0.palette != nil && names.contains(PreparedText.key($0.control.label)) }
        }
        if found.contains(where: { Self.sliderRoles.contains($0.control.role) }) {
            // The box beside a slider takes the same number, and says it the way people do.
            let boxes = Set(found.filter { VerifiedPlan.isField($0.control.role) }.map(\.control.label))
            found.removeAll { Self.sliderRoles.contains($0.control.role) && boxes.contains($0.control.label) }
        }
        held = Dictionary(uniqueKeysWithValues: found.map { ($0.control.id, $0) })
        smallContainers = nextSmall
        readWindow = (window, frame)
        return found.map(\.control)
    }

    private static let childlessRoles: Set<String> = ["AXStaticText", "AXCheckBox", "AXRadioButton", "AXSlider"]

    func panelItem(_ id: String) -> PanelItem? { held[id].map { PanelItem($0.element) } }

    /// The controls from the last read, with what the given ones hold now.
    func withValues(_ controls: [VerifiedControl], for wanted: (VerifiedControl) -> Bool) -> [VerifiedControl] {
        controls.map { control in
            if Self.sliderRoles.contains(control.role), let range = range(of: control.id) {
                return VerifiedControl(id: control.id, role: control.role, label: control.label, value: "\(range)", enabled: control.enabled, frame: control.frame)
            }
            guard wanted(control), let element = held[control.id]?.element,
                  let value = VerifiedPlan.isField(control.role) ? AXQuery.string(element, kAXValueAttribute)
                    : (AXQuery.raw(element, kAXValueAttribute) as? NSNumber)?.stringValue ?? AXQuery.string(element, kAXValueAttribute), value != control.label else { return control }
            return VerifiedControl(id: control.id, role: control.role, label: control.label, value: value, enabled: control.enabled, frame: control.frame)
        }
    }

    private static let captionedRoles: Set<String> = ["AXPopUpButton", "AXTextField", "AXCheckBox", kAXSliderRole, kAXIncrementorRole]

    /// Many apps leave a control without a name when the words right before it say what it is, as in "Size: [12]".
    static func caption(of frame: CGRect, among texts: [VerifiedControl]) -> String? {
        let row = texts.filter { abs($0.frame.midY - frame.midY) <= 6 && $0.frame.maxX <= frame.minX + 4 && frame.minX - $0.frame.maxX <= 40 }
        guard let nearest = row.max(by: { $0.frame.maxX < $1.frame.maxX }) else { return nil }
        let words = nearest.label.trimmingCharacters(in: .whitespaces.union([":"]))
        return (2...60).contains(words.count) && words.contains(where: \.isLetter) ? words : nil
    }

    /// A slider often has its name over or under the middle of it.
    static func captionAbove(or frame: CGRect, among texts: [VerifiedControl]) -> String? {
        let near = texts.filter { abs($0.frame.midX - frame.midX) <= 30 && min(abs($0.frame.minY - frame.maxY), abs(frame.minY - $0.frame.maxY)) <= 14 && $0.label.contains { $0.isLetter } }
        return near.count == 1 ? near[0].label.trimmingCharacters(in: .whitespaces.union([":"])) : nil
    }

    /// Where a slider or a stepper stands.
    struct Range: Sendable, CustomStringConvertible {
        let value: Double, least: Double?, most: Double?
        /// An app can keep a size as its logarithm: Font Book's 9 to 256 points come as 2.197 to 5.545.
        private let isLogarithm: Bool

        init?(_ element: AXUIElement) {
            func number(_ name: String) -> Double? { (AXQuery.raw(element, name) as? NSNumber)?.doubleValue }
            guard let value = number(kAXValueAttribute) else { return nil }
            let ends = [number(kAXMinValueAttribute), number(kAXMaxValueAttribute)]
            // The ends come cut to six digits, so 256 reads as 255.9999.
            let isLogarithm = ends.allSatisfy { end in end.map { $0 != $0.rounded() && $0 < 20 && abs(exp($0) - exp($0).rounded()) < 1e-3 } == true }
            func size(_ end: Double) -> Double { isLogarithm ? exp(end).rounded() : end }
            self.isLogarithm = isLogarithm
            self.value = ends.contains(value) ? size(value) : isLogarithm ? (exp(value) * 1e4).rounded() / 1e4 : value
            (least, most) = (ends[0].map(size), ends[1].map(size))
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
        guard let element = held[id]?.element, var now = Range(element) else { return nil }
        _ = try verifiedWindow()
        func isThere(_ range: Range) -> Bool { abs(range.value - wanted) <= max(1e-6, ((range.most ?? 0) - (range.least ?? 0)) / 1000) }
        if isThere(now) { return now }
        var isSettable: DarwinBoolean = false
        if AXUIElementIsAttributeSettable(element, kAXValueAttribute as CFString, &isSettable) == .success, isSettable.boolValue {
            didSend()
            _ = AXUIElementSetAttributeValue(element, kAXValueAttribute as CFString, NSNumber(value: now.own(wanted)))
            for _ in 0..<12 {
                guard let read = Range(element) else { break }
                let hasMoved = read.value != now.value
                now = read
                if isThere(read) || hasMoved { return read }
                try await Task.sleep(for: .milliseconds(8))
            }
        }
        for _ in 0..<2000 {
            try Task.checkCancellation()
            let before = now.value
            didSend()
            guard AXUIElementPerformAction(element, (before < wanted ? kAXIncrementAction : kAXDecrementAction) as CFString) == .success else { break }
            for _ in 0..<12 {
                if let read = Range(element) { now = read }
                if now.value != before { break }
                try await Task.sleep(for: .milliseconds(8))
            }
            // Past it counts too: the steps the app takes don't include every number.
            if now.value == before || isThere(now) || (before < wanted) != (now.value < wanted) { break }
        }
        return now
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

    func perform(_ action: VerifiedAction, _ control: VerifiedControl) throws {
        let deadline = ContinuousClock.now.advanced(by: Self.performBudget)
        guard let entry = held[control.id], entry.control == control, let (window, _) = readWindow else {
            throw Failure.staleControl
        }
        held = [:]
        readWindow = nil
        awaitingClick = false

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
        let node = try Node(element, extra: .window(entry.palette?.element ?? window))
        let embedded = node.embedded
        guard let current = node.reading(id: control.id, clip: control.role == kAXMenuItemRole ? control.frame : entry.clip, rows: quick, beside: entry.beside, isItem: control.role == kAXImageRole),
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
            guard PanelItem(element).press() else { throw Failure.unsupported }
            result = .success
        case .click:
            // Embedded panes and sheets can swallow a posted click, so they get the accessibility press.
            // One that takes no accessibility press can only be clicked.
            let isPanel = PanelItem.isPanel(window)
            if !takesPress && !isPanel || (!isDialog && !isPanel && !embedded && control.role != kAXMenuItemRole),
               try postClick(element, frame: control.frame, window: last.frame, palette: entry.palette, deadline: deadline) { return }
            if !takesPress, control.role == kAXImageRole, PanelItem(element).press() { return }
            if control.role == "AXRow", PanelItem(element).select() { return }
            guard takesPress else { throw Failure.unsupported }
            result = control.role == "AXRow"
                ? AXUIElementSetAttributeValue(element, kAXSelectedAttribute as CFString, kCFBooleanTrue)
                : AXUIElementPerformAction(element, kAXPressAction as CFString)
        case .setValue(let text):
            // A search box that isn't focused can take the words and never run the search.
            // One holding an amount keeps the old one until the new one is entered.
            let runs = VerifiedPlan.runsWhenFilled(control) || (!embedded && VerifiedPlan.amount(control.value ?? "") != nil && VerifiedPlan.amount(text) != nil)
            if runs { AXUIElementSetAttributeValue(element, kAXFocusedAttribute as CFString, kCFBooleanTrue) }
            AXUIElementSetMessagingTimeout(element, 1)
            result = AXUIElementSetAttributeValue(element, kAXValueAttribute as CFString, text as CFString)
            if result == .success, runs { AXUIElementPerformAction(element, kAXConfirmAction as CFString) }
        }
        if result != .success { PerfMark.markDynamic("plan.ax_error.\(result.rawValue)") }
        // An app that replaces the button while handling the press can answer "cannot complete" after doing it.
        // The plan's proof decides, and nothing is pressed twice.
        guard result == .success || (action == .click && result == .cannotComplete) else { throw Failure.rejected }
    }

    // AXPress can hold its caller for 100 ms after AppKit has invoked the button handler.
    // Returning false is permitted only before posting. Never retry an unconfirmed click.
    private func postClick(_ element: AXUIElement, frame: CGRect, window: CGRect, palette: Palette?, deadline: ContinuousClock.Instant) throws -> Bool {
        let point = CGPoint(x: frame.midX, y: frame.midY)
        guard Self.useWindowEvents, let events = Self.clickEvents(at: point, in: target, window: window, palette: palette.map { ($0.id, $0.frame) }) else { return false }
        // Ask this app, never the whole screen: a system-wide question about a point under Perry's own notch is answered by
        // Perry, on this background thread, and SwiftUI locks up. The click goes to this window whatever floats above it.
        AXUIElementSetMessagingTimeout(app, 0.05)
        defer { AXUIElementSetMessagingTimeout(app, Self.messagingTimeout) }
        var hit: AXUIElement?
        guard AXUIElementCopyElementAtPosition(app, Float(point.x), Float(point.y), &hit) == .success,
              let hit, Self.hits(hit, element) else { return false }
        guard !Self.userIsPressing else { throw Failure.controlChanged }
        try Self.check(deadline)
        if readMark != nil { readMark = changes.changeCount }
        awaitingClick = true
        for event in events { event.postToPid(target.processID) }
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
        guard front.id == target.windowID, Self.near(frame, front.bounds) else { throw Failure.windowChanged }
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
        // A sheet is not in the app's window list. It counts only while the window it belongs to is.
        if quick, !containsFocused, AXQuery.string(window, kAXRoleAttribute) == kAXSheetRole,
           let owner = AXQuery.element(window, kAXParentAttribute), windows.contains(where: { CFEqual($0, owner) }) {
            matches += 1
            containsFocused = true
        }
        guard matches == 1, containsFocused else { throw Failure.ambiguousWindow }

        let sheet = Self.sheet(in: children)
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
        if Task.isCancelled { throw Failure.cancelled }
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
    }

    struct ClickScan: Sendable {
        fileprivate let session: VerifiedAXSession
        fileprivate let controls: [VerifiedControl]
        fileprivate let captured: ContinuousClock.Instant

        var isFresh: Bool { captured.duration(to: .now) < .milliseconds(200) }

        func match(_ command: VerifiedPlanCompiler.Compiled, target: ScreenTargetHint) -> LocalPreparation? {
            guard isFresh, session.target.hint == target,
                  command.intent.edits.isEmpty, command.intent.click != nil,
                  command.intent.isReady(in: controls, spokenLabels: true) else { return nil }
            return LocalPreparation(window: session.target, session: session, callID: command.call.id, values: [:])
        }
    }

    @concurrent static func scanClick(hint: ScreenTargetHint) async -> ClickScan? {
        guard let session = foregroundSession(hint, id: UUID(), spokenLabels: true),
              let controls = try? await session.read(valueLabels: [], budget: .milliseconds(20), watchForClick: true) else { return nil }
        return ClickScan(session: session, controls: controls, captured: .now)
    }

    private static func foregroundSession(_ hint: ScreenTargetHint, id sessionID: UUID, spokenLabels: Bool, quick: Bool = false) -> VerifiedAXSession? {
        guard !Task.isCancelled, let bundle = hint.bundleID, let pid = hint.processID, let number = hint.windowID,
              let id = CGWindowID(exactly: number), NSRunningApplication(processIdentifier: pid)?.bundleIdentifier == bundle,
              let front = frontWindow(through: id, expectedPID: pid), front.pid == pid, front.id == number,
              let title = windowTitle(front, hint: hint, pid: pid, quick: quick),
              ![title, front.name ?? ""].contains(where: { TrustGuard().isWindowBlocked(WindowContext(appBundleID: bundle, title: $0)) })
        else { return nil }
        let bounds = front.bounds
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
        let fields = Set(intent.edits.map(\.label))
        let controls: [VerifiedControl]
        do {
            controls = try await session.read(valueLabels: fields, budget: .milliseconds(20), watchForClick: intent.click != nil)
        } catch {
            if let failure = error as? Failure { PerfMark.write("plan.prepare_failed.\(failure)", runID: runID) }
            return nil
        }
        guard intent.isReady(in: controls, spokenLabels: spokenLabels) else {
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

    /// Watching for what a click changes takes the app a dozen answers, so only a session that may click asks for it.
    @concurrent static func open(
        _ hint: ScreenTargetHint, runID: UUID, budget: Duration, mayClick: Bool = false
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
            let controls = try await session.read(valueLabels: [], budget: budget, watchForClick: mayClick)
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
            if let visible = values[9] as? [AXUIElement] { return visible }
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

        private func unnamedSearchField(_ quick: Bool) -> String? {
            quick && role == "AXTextField" && values[1] as? String == "AXSearchField" ? "Search field" : nil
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

        func reading(id: String, clip: CGRect, valueLabels: Set<String>? = nil, spokenLabels: Bool = false, rows: Bool = false, beside: String? = nil, isItem: Bool = false) -> VerifiedControl? {
            // In columns the name of a file is a box for words, for when it is renamed.
            let isName = isItem && role == "AXTextField" && values[1] as? String != kAXSecureTextFieldSubrole
            // A heading often shares its name with a tab.
            let isHeading = values[1] as? String == kAXSortButtonSubrole
            let isRow = rows && role == "AXRow" && rowSubroles.contains(values[1] as? String ?? "")
            guard !hidden, isRow || collectedRoles.contains(role) || (rows && [kAXMenuItemRole, kAXImageRole].contains(role)), let frame, !frame.isEmpty, clip.intersects(frame),
                  let label = isRow ? rowLabel() : isName ? text(element, kAXValueAttribute) : isHeading ? label().map { $0 + " column" } : (isNamedByHint ? beside : nil) ?? label() ?? unnamedSearchField(rows) ?? beside ?? unnamedChoice(rows), !label.isEmpty, label.utf16.count <= maxLabelLength else { return nil }
            let subrole = values[1] as? String ?? ""
            // "Edit field" is what Calculator calls its display. What it shows is the value.
            let display = rows && role == "AXStaticText" && [6, 7].contains { (values[$0] as? String)?.isEmpty == false }
            let plain = role == "AXTextField" && subrole.isEmpty
            let reported = isName ? kAXImageRole : role == "AXTextField" && !plain ? "AXTextField." + subrole : role
            let state = isRow ? kAXSelectedAttribute : role == "AXCheckBox" || role == "AXRadioButton" ? kAXValueAttribute : nil
            let wantsValue = valueLabels?.contains { $0 == label || (spokenLabels && $0.caseInsensitiveCompare(label) == .orderedSame) } ?? true
            return VerifiedControl(
                id: id, role: reported, label: label,
                value: display ? text(element, kAXValueAttribute) : !wantsValue ? nil : VerifiedPlan.isField(reported) ? AXQuery.string(element, kAXValueAttribute)
                    : state.flatMap { (AXQuery.raw(element, $0) as? NSNumber)?.stringValue },
                enabled: isRow || values[3] as? Bool != false, frame: clip.intersection(frame))
        }
    }
}
