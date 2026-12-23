import Foundation
import ImageIO
import PerryBrain

enum ScreenLiveMode: Equatable, Sendable {
    case off
    case auto

    static func resolve(_ environment: [String: String]) -> ScreenLiveMode {
        switch environment["PERRY_CUA_LIVE"]?.lowercased() {
        case "0", "off", "false", "no": return .off
        default: return .auto
        }
    }
}

struct CuaLiveConfiguration: Sendable, Equatable {
    var mode: ScreenLiveMode = .auto
    var maxViewAge: Duration = .seconds(30)
    var observeTimeout: Duration = .seconds(10)
    /// A look at a window that has only just opened can hang for good, while a second one answers in 300 ms.
    var firstObserveTimeout: Duration = .milliseconds(2500)
    var actionTimeout: Duration = .seconds(25)
    var titleRecheck: Duration = .seconds(2)
    var maxRespawns = 3
    var minimumDriverVersion = [0, 82, 0]
    var pinnedTargetReuse: Duration = .seconds(30)

    static func fromEnvironment(_ environment: [String: String] = ProcessInfo.processInfo.environment) -> CuaLiveConfiguration {
        var configuration = CuaLiveConfiguration()
        configuration.mode = ScreenLiveMode.resolve(environment)
        if let milliseconds = environment["PERRY_CUA_LIVE_MAX_VIEW_AGE_MS"].flatMap(Int.init), milliseconds > 0 {
            configuration.maxViewAge = .milliseconds(milliseconds)
        }
        return configuration
    }
}

enum ScreenLiveAvailability: Sendable, Equatable {
    case available
    case disabled
    case unsupported(String)
    case unavailable(String)

    var isAvailable: Bool { self == .available }
}

struct ScreenLiveViewToken: Sendable, Equatable {
    let id: Int
    let windowID: Int64
    let processID: Int32
    let session: UUID
}

struct ScreenLiveObservation: Sendable {
    let token: ScreenLiveViewToken
    let target: ScreenWindowTarget
    let image: Data
    let imageMIMEType: String
    let imageSize: CGSize?
    let outline: String
    let notes: [String]
    let partial: Bool
    let source: String?
    let windowChanged: Bool
    let observedAt: ContinuousClock.Instant

    func age(now: ContinuousClock.Instant = .now) -> Duration { observedAt.duration(to: now) }
}

enum ScreenLiveControl: Sendable, Equatable {
    case row(Int)
    case name(String)
    case point(x: Int, y: Int)

    var wire: JSONValue {
        switch self {
        case .row(let row): return .object(["row": .number(Double(row))])
        case .name(let name): return .object(["name": .string(name)])
        case .point(let x, let y): return .object(["point": .array([.number(Double(x)), .number(Double(y))])])
        }
    }
}

enum ScreenLiveKey: String, Sendable, Equatable, CaseIterable {
    case enter, tab, escape, space, backspace, delete, home, end, pageup, pagedown, up, down, left, right
}

enum ScreenLiveShortcut: String, Sendable, Equatable, CaseIterable {
    case find
    case selectAll = "select_all"
    case save
    case undo
}

enum ScreenLiveAction: Sendable, Equatable {
    enum Direction: String, Sendable, Equatable { case up, down, left, right }

    case click(ScreenLiveControl)
    case doubleClick(ScreenLiveControl)
    case rightClick(ScreenLiveControl)
    case key(ScreenLiveKey)
    case shortcut(ScreenLiveShortcut)
    case insert(String)
    case scroll(x: Int, y: Int, direction: Direction, amount: Int)
    case set(ScreenLiveControl, value: String)
    case type(ScreenLiveControl, text: String)
    case drag(fromX: Int, fromY: Int, toX: Int, toY: Int)
    case expect(String)

    var name: String {
        switch self {
        case .click: "click"
        case .doubleClick: "double_click"
        case .rightClick: "right_click"
        case .key: "key"
        case .shortcut: "shortcut"
        case .insert: "insert"
        case .scroll: "scroll"
        case .set: "set"
        case .type: "type"
        case .drag: "drag"
        case .expect: "expect"
        }
    }

    var writesText: Bool {
        switch self {
        case .insert, .set, .type: true
        default: false
        }
    }

    var control: ScreenLiveControl? {
        switch self {
        case .click(let control), .doubleClick(let control), .rightClick(let control): control
        case .set(let control, _), .type(let control, _): control
        default: nil
        }
    }

    var points: [(x: Int, y: Int)] {
        var found: [(x: Int, y: Int)] = []
        if case .point(let x, let y)? = control { found.append((x, y)) }
        switch self {
        case .scroll(let x, let y, _, _): found.append((x, y))
        case .drag(let fromX, let fromY, let toX, let toY): found += [(fromX, fromY), (toX, toY)]
        default: break
        }
        return found
    }

    var wire: JSONValue {
        func number(_ value: Int) -> JSONValue { .number(Double(value)) }
        func field(_ control: ScreenLiveControl, _ text: String) -> JSONValue {
            guard case .object(var fields) = control.wire else { return .null }
            fields["value"] = .string(text)
            return .object(fields)
        }
        switch self {
        case .click(let control): return .object(["click": control.wire])
        case .doubleClick(let control): return .object(["double_click": control.wire])
        case .rightClick(let control): return .object(["right_click": control.wire])
        case .key(let key): return .object(["key": .string(key.rawValue)])
        case .shortcut(let shortcut): return .object(["shortcut": .string(shortcut.rawValue)])
        case .insert(let text): return .object(["insert": .string(text)])
        case .scroll(let x, let y, let direction, let amount):
            return .object(["scroll": .object([
                "x": number(x), "y": number(y), "direction": .string(direction.rawValue), "amount": number(amount),
            ])])
        case .set(let control, let value): return .object(["set": field(control, value)])
        case .type(let control, let text): return .object(["type": field(control, text)])
        case .drag(let fromX, let fromY, let toX, let toY):
            return .object(["drag": .array([number(fromX), number(fromY), number(toX), number(toY)])])
        case .expect(let text): return .object(["expect": .string(text)])
        }
    }
}

struct ScreenLiveSettle: Sendable, Equatable {
    enum Trigger: String, Sendable, Equatable { case change, window }

    var trigger = Trigger.change
    var milliseconds: Int

    var wire: [String: JSONValue] {
        ["wait_for": .string(trigger.rawValue), "wait_ms": .number(Double(min(max(milliseconds, 0), 3000)))]
    }
}

struct ScreenLiveReceipt: Sendable, Equatable {
    enum Status: Sendable, Equatable {
        case confirmed
        case sentUnconfirmed
        case refused
        case failed
    }

    let index: Int
    let action: String
    let status: Status
    let detail: String
}

enum ScreenLiveOutcome: Sendable, Equatable {
    case completed
    case notSent
    case stoppedBeforeNext
    case uncertain
}

struct ScreenLiveTurn: Sendable {
    let outcome: ScreenLiveOutcome
    let requested: Int
    let attempted: Int
    let completed: Int
    let receipts: [ScreenLiveReceipt]
    let sentUnconfirmed: Bool
    let messages: [String]
    let next: ScreenLiveObservation?
    let durationMilliseconds: Int?
    var timeline: JSONValue?

    var mustNotRetry: Bool { outcome == .uncertain || sentUnconfirmed || attempted > 0 }

    var summary: String {
        messages.filter { !$0.isEmpty }.joined(separator: " ")
    }
}

enum ScreenLiveError: Error, Equatable, LocalizedError {
    case disabled
    case unsupported(String)
    case unavailable(String)
    case stopped
    case busy
    case noView
    case staleView
    case windowMismatch
    case protectedTarget
    case invalidAction(String)
    case outcomeUncertain(String)

    var errorDescription: String? {
        switch self {
        case .disabled: "Live screen control is turned off."
        case .unsupported(let reason): "Live screen control isn’t supported here: \(reason)"
        case .unavailable(let reason): "Live screen control isn’t available: \(reason)"
        case .stopped: "Screen control was stopped, so I sent nothing."
        case .busy: "Another screen action is still running, so I sent nothing."
        case .noView: "I need to look at the window again before acting."
        case .staleView: "That view of the window is out of date. I need to look again."
        case .windowMismatch: "The window changed, so I stopped instead of acting on the wrong one."
        case .protectedTarget: "I won’t look at or use a window that holds sensitive information."
        case .invalidAction(let reason): "I didn’t send that: \(reason)"
        case .outcomeUncertain(let detail):
            "The action may or may not have happened\(detail.isEmpty ? "" : " (\(detail))"). Look at the window again before the next step."
        }
    }

    var driverError: ScreenDriverError {
        switch self {
        case .stopped: .processExited
        case .busy, .noView, .staleView: .staleTarget
        case .windowMismatch: .targetMismatch
        case .protectedTarget: .protectedTarget
        case .invalidAction(let reason): .toolRejected(reason)
        case .outcomeUncertain: .actionUnanswered
        case .disabled, .unsupported, .unavailable: .unavailable
        }
    }
}

enum CuaLiveVersion {
    static func parse(_ text: String) -> [Int]? {
        let parts = text.split(separator: "-", maxSplits: 1)[0].split(separator: ".").map { Int($0) }
        guard parts.count >= 3, parts.allSatisfy({ $0 != nil }) else { return nil }
        return parts.compactMap { $0 }
    }

    static func atLeast(_ version: [Int], _ minimum: [Int]) -> Bool {
        for (value, floor) in zip(version, minimum) where value != floor {
            return value > floor
        }
        return version.count >= minimum.count
    }
}

struct CuaLiveReply {
    struct Window: Equatable {
        let title: String
        let bounds: CGRect?
    }

    struct Meta {
        var view: Int?
        var window: Int64?
        var source: String?
        var requested = 0
        var attempted = 0
        var completed = 0
        var unattempted = 0
        var missingReceipt = false
        var malformed = false
        var stepResults: [Bool?] = []
        var durationMilliseconds: Int?
        var timeline: JSONValue?
    }

    let output: CuaToolOutput
    let meta: Meta
    let texts: [String]
    let receipts: [ScreenLiveReceipt]
    let viewText: String?
    let notes: [String]
    let windows: [Int64: Window]
    let sentUnconfirmed: Bool
    let partial: Bool

    var isError: Bool { output.isError }
    var image: (data: Data, mimeType: String)? {
        output.images.first.map { ($0, output.imageMIMEType ?? "image/png") }
    }

    init(_ result: JSONValue) {
        output = CuaToolOutput(result)
        var meta = Meta()
        if let live = result["_meta"]?["ai.cua/live"] {
            var bad = false
            func integer(_ value: JSONValue?) -> Int? {
                guard let value, value != .null else { return nil }
                guard let number = value.doubleValue, let exact = Int(exactly: number) else {
                    bad = true
                    return nil
                }
                return exact
            }
            meta.view = integer(live["view"])
            meta.window = integer(live["window"]).map(Int64.init)
            meta.source = live["source"]?.stringValue
            meta.requested = integer(live["requested"]) ?? 0
            meta.attempted = integer(live["attempted"]) ?? 0
            meta.completed = integer(live["completed"]) ?? 0
            meta.unattempted = integer(live["unattempted"]) ?? 0
            meta.missingReceipt = live["missing_receipt"]?.boolValue ?? false
            meta.malformed = bad
            let timeline = live["timeline"]
            meta.timeline = timeline
            meta.durationMilliseconds = integer(timeline?["duration_ms"])
            meta.stepResults = (timeline?["steps"]?.arrayValue ?? []).map { $0["ok"]?.boolValue }
        }
        self.meta = meta
        let blocks = (result["content"]?.arrayValue ?? []).compactMap { $0["text"]?.stringValue }
        texts = blocks
        var receipts: [ScreenLiveReceipt] = []
        var viewText: String?
        var notes: [String] = []
        var windows: [Int64: Window] = [:]
        var unconfirmed = false
        var partial = false
        for block in blocks {
            if let receipt = Self.receipt(block) {
                receipts.append(receipt)
            } else if block.hasPrefix("Current view ") {
                viewText = block
            } else if block.hasPrefix("Windows: ") {
                windows.merge(Self.windows(block)) { _, new in new }
                notes.append(block)
            } else {
                if block.contains("outcome unconfirmed") || block.contains("Outcome unconfirmed") { unconfirmed = true }
                if block.hasPrefix("Partial accessibility") || block.hasPrefix("Accessibility timed out") { partial = true }
                notes.append(block)
            }
        }
        self.receipts = receipts
        self.viewText = viewText
        self.notes = notes
        self.windows = windows
        sentUnconfirmed = unconfirmed || receipts.contains { $0.status == .sentUnconfirmed }
        self.partial = partial
    }

    static func receipt(_ line: String) -> ScreenLiveReceipt? {
        let parts = line.split(separator: " ", maxSplits: 2, omittingEmptySubsequences: true)
        guard parts.count >= 3, parts[0].hasSuffix("."), let index = Int(parts[0].dropLast()) else { return nil }
        let name = String(parts[1])
        guard name.allSatisfy({ $0.isLowercase || $0 == "_" }) else { return nil }
        var rest = String(parts[2])
        if rest.hasPrefix("["), let close = rest.firstIndex(of: "]") {
            rest = String(rest[rest.index(after: close)...]).trimmingCharacters(in: .whitespaces)
        }
        let status: ScreenLiveReceipt.Status
        if rest.hasPrefix("ok") {
            status = .confirmed
        } else if rest.hasPrefix("sent") {
            status = .sentUnconfirmed
        } else if rest.hasPrefix("refused") {
            status = .refused
        } else if rest.hasPrefix("partial") || rest.hasPrefix("error") {
            status = .failed
        } else {
            return nil
        }
        return ScreenLiveReceipt(index: index, action: name, status: status, detail: rest)
    }

    static func windows(_ block: String) -> [Int64: Window] {
        guard let json = block.dropFirst("Windows: ".count).data(using: .utf8),
              let value = try? JSONValue(parsing: json),
              let object = value.objectValue else { return [:] }
        var windows: [Int64: Window] = [:]
        for (key, entry) in object {
            guard let id = Int64(key) else { continue }
            let bounds = entry["bounds"].flatMap { bounds -> CGRect? in
                guard let x = bounds["x"]?.doubleValue, let y = bounds["y"]?.doubleValue,
                      let width = bounds["width"]?.doubleValue, let height = bounds["height"]?.doubleValue else { return nil }
                return CGRect(x: x, y: y, width: width, height: height)
            }
            windows[id] = Window(title: entry["title"]?.stringValue ?? "", bounds: bounds)
        }
        return windows
    }

    var outline: String {
        guard let viewText else { return "" }
        guard let newline = viewText.firstIndex(of: "\n") else { return "" }
        return String(viewText[viewText.index(after: newline)...])
    }

    var outcome: ScreenLiveOutcome {
        if meta.malformed { return .uncertain }
        if meta.requested == 0 { return .completed }
        if meta.attempted == 0 { return .notSent }
        if meta.missingReceipt { return .uncertain }
        if meta.completed == meta.requested { return .completed }
        if meta.attempted > meta.completed {
            let failing = receipts.last { $0.index == meta.attempted }
            return failing?.status == .refused ? .stoppedBeforeNext : .uncertain
        }
        return .stoppedBeforeNext
    }

    static func imageSize(_ data: Data) -> CGSize? {
        guard let source = CGImageSourceCreateWithData(data as CFData, nil),
              let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
              let width = properties[kCGImagePropertyPixelWidth] as? Int,
              let height = properties[kCGImagePropertyPixelHeight] as? Int else { return nil }
        return CGSize(width: width, height: height)
    }
}
