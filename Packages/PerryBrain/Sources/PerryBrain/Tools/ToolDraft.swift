import Foundation
import os

/// A tool whose list of steps can start while the model is still writing it.
public protocol DraftedToolExecutor: ToolExecutor {
    /// The argument that holds the steps, as a list of strings.
    static var draftedList: String { get }
}

/// A tool call the model hasn't finished writing.
public final class ToolDraft: Sendable {
    public struct State: Sendable, Equatable {
        /// Steps that are written in full.
        public internal(set) var items: [String] = []
        /// The start of the step being written now.
        public internal(set) var partial: String?
        /// The whole call, once it has arrived.
        public internal(set) var call: ToolCall?
        /// The model was cut off, so nothing more will come.
        public internal(set) var isCut = false
        public var isOpen: Bool { call == nil && !isCut }
    }

    public let list: String
    /// The newest state each time it changes. For one reader.
    public let states: AsyncStream<State>
    private let sink: AsyncStream<State>.Continuation
    private let scan: OSAllocatedUnfairLock<(reader: DraftedList, state: State)>

    public init(list: String) {
        self.list = list
        (states, sink) = AsyncStream.makeStream(bufferingPolicy: .bufferingNewest(1))
        scan = OSAllocatedUnfairLock(initialState: (DraftedList(name: list), State()))
    }

    public var state: State { scan.withLock { $0.state } }

    /// The call as far as it has been written.
    func call(id: String, name: String) -> ToolCall {
        ToolCall(id: id, name: name, arguments: .object([list: .array(state.items.map(JSONValue.string))]))
    }

    /// Worth starting on: a step is complete, or a long one is under way.
    var hasWork: Bool { scan.withLock { !$0.state.items.isEmpty || ($0.state.partial?.count ?? 0) >= 24 } }

    public func append(_ json: String) {
        scan.withLock { scan in
            guard scan.state.isOpen, scan.reader.feed(json, into: &scan.state) else { return }
            sink.yield(scan.state)
        }
    }

    /// With nil, the model was cut off.
    public func close(_ call: ToolCall?) {
        scan.withLock { scan in
            guard scan.state.isOpen else { return }
            // A call that comes by another way than its pieces can overtake the last of them.
            if let steps = call?.arguments[list]?.arrayValue { scan.state.items = steps.compactMap(\.stringValue) }
            scan.state.call = call
            scan.state.isCut = call == nil
            scan.state.partial = nil
            sink.yield(scan.state)
            sink.finish()
        }
    }
}

/// Reads the strings of one top-level list out of JSON that is still arriving.
struct DraftedList: Sendable {
    let name: String
    private var depth = 0, isInString = false, escape = "", surrogate: UInt32?
    private var text = "", key = "", isKey = false, isInList = false

    init(name: String) { self.name = name }

    /// True when the steps so far have changed.
    mutating func feed(_ json: String, into state: inout ToolDraft.State) -> Bool {
        var changed = false
        for scalar in json.unicodeScalars {
            if isInString {
                if let done = take(scalar) {
                    isInString = !done
                    if done, isKey { key = text }
                    if done, isInList, depth == 2 { state.items.append(text); state.partial = nil; changed = true }
                }
                continue
            }
            switch scalar {
            case "\"": (isInString, text) = (true, "")
            case "{", "[":
                depth += 1
                if depth == 1 { isKey = scalar == "{" }
                if depth == 2 { isInList = scalar == "[" && key == name; if isInList { isKey = false } }
            case "}", "]":
                depth -= 1
                if depth < 2 { isInList = false }
            case ":" where depth == 1: isKey = false
            case "," where depth == 1: isKey = true
            default: break
            }
        }
        // An open item only grows. Its closing quote clears the previous partial.
        if isInString, isInList, depth == 2, state.partial?.utf8.count != text.utf8.count {
            state.partial = text
            changed = true
        }
        return changed
    }

    /// True at the closing quote, and nil inside an escape.
    private mutating func take(_ scalar: Unicode.Scalar) -> Bool? {
        guard !escape.isEmpty else {
            switch scalar {
            case "\\": escape = "\\"; return nil
            case "\"": return true
            default: text.unicodeScalars.append(scalar); return false
            }
        }
        escape.unicodeScalars.append(scalar)
        if escape.count == 2 {
            guard scalar != "u" else { return nil }
            text.unicodeScalars.append(["n": "\n", "t": "\t", "r": "\r", "b": "\u{8}", "f": "\u{c}"][scalar] ?? scalar)
        } else {
            guard escape.count == 6 else { return nil }
            let unit = UInt32(escape.dropFirst(2), radix: 16) ?? 0xFFFD
            if (0xD800..<0xDC00).contains(unit) {
                surrogate = unit
            } else {
                let value = surrogate.map { 0x10000 + (($0 - 0xD800) << 10) + (unit &- 0xDC00) } ?? unit
                text.unicodeScalars.append(Unicode.Scalar(value) ?? "\u{FFFD}")
                surrogate = nil
            }
        }
        escape = ""
        return false
    }
}
