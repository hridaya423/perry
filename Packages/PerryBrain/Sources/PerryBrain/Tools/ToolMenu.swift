import Foundation

/// Every tool's full description goes out with every model call, and each one costs time before the first word comes back.
/// So the model gets the few it needs most, and one more, `more`, that reaches the rest by name. `AgentLoop` swaps a call to
/// `more` for the tool it names before anything runs, so consent, limits and receipts see the real tool.
struct ToolMenu: Sendable {
    static let name = "more"
    static let core: Set<String> = ["ui.do", "screen.observe", "screen.zoom"]
    /// Covered by `ui.do` or reserved for prepared calls.
    private static let covered: Set<String> = ["ui.verifiedPlan", "app.launch", "browser.follow"]
    /// Below this a menu costs more than it saves.
    private static let smallest = 12

    struct Cache {
        private var tools: [ToolSpec] = []
        private var value: ToolMenu?

        mutating func menu(for tools: [ToolSpec]) -> ToolMenu? {
            if self.tools != tools {
                self.tools = tools
                value = ToolMenu(tools)
            }
            return value
        }
    }

    let offered: [ToolSpec]
    private let hidden: [String: ToolSpec]

    init?(_ tools: [ToolSpec]) {
        let kept = tools.filter { Self.core.contains($0.name) }, rest = tools.filter { !Self.core.contains($0.name) }
        guard kept.contains(where: { $0.name == "ui.do" }), rest.count >= Self.smallest, !tools.contains(where: { $0.name == Self.name }) else { return nil }
        hidden = Dictionary(uniqueKeysWithValues: rest.map { ($0.name, $0) })
        offered = kept + [Self.spec(for: rest.filter { !Self.covered.contains($0.name) })]
    }

    func unwrap(_ call: ToolCall) -> ToolCall {
        guard call.name == Self.name, let name = call.arguments["tool"]?.stringValue, let tool = tool(name) else { return call }
        let given = call.arguments["arguments"] ?? .object([:])
        // Some models send an object inside a string.
        let arguments = given.stringValue.flatMap { try? JSONValue(parsing: Data($0.utf8)) } ?? given
        guard case .object(let object) = arguments, !object.isEmpty || tool.inputSchema["required"]?.arrayValue?.isEmpty != false else { return call }
        return ToolCall(id: call.id, name: tool.name, arguments: arguments)
    }

    /// Models also send the names Codex sees, such as "perry_0_screen_observe", and ask here for tools they already have.
    private func tool(_ name: String) -> ToolSpec? {
        func key(_ name: String) -> String { name.replacing(#/^perry_\d+_/#, with: "").replacing(".", with: "_").lowercased() }
        return hidden[name] ?? (offered.filter { $0.name != Self.name } + hidden.values).first { key($0.name) == key(name) }
    }

    /// What to tell a model that named a tool without its arguments, or got them wrong.
    func help(for call: ToolCall) -> String? {
        let name = call.name == Self.name ? call.arguments["tool"]?.stringValue ?? "" : call.name
        guard let tool = call.name == Self.name ? tool(name) : hidden[name] else {
            return call.name == Self.name ? "There is no tool called \"\(name)\". Pick one from the list in this tool's description." : nil
        }
        let needed = tool.inputSchema["required"]?.arrayValue?.compactMap(\.stringValue) ?? []
        let example = JSONValue.object(["tool": .string(tool.name), "arguments": .object(Dictionary(needed.map { ($0, .string("…")) }) { $1 })])
        return "\(tool.name): \(tool.description)\nArguments: \(Self.text(tool.inputSchema))\nThat ran nothing. To run it, call \(Self.name) with \(Self.text(example))"
    }

    private static func spec(for tools: [ToolSpec]) -> ToolSpec {
        var groups: [(form: String, names: [String], about: String)] = []
        for tool in tools {
            let form = form(tool.inputSchema), summary = about(tool)
            if let index = groups.firstIndex(where: { $0.form == form && !form.isEmpty && similar($0.about, summary) }) {
                groups[index].names.append(tool.name)
            } else {
                groups.append((form, [tool.name], summary))
            }
        }
        let lines = groups.map { "\($0.names.joined(separator: ", "))(\($0.form)) \($0.names.count == 1 ? $0.about : "")".trimmingCharacters(in: .whitespaces) }
        let browser = tools.contains { $0.name == "browser.page" } ? " For web pages in Chrome, Edge, Brave or Arc use browser.*, starting with browser.page." : ""
        return ToolSpec(
            name: name,
            description: "Runs any of the tools below. Send only its name to read its full instructions. A ? marks what can be left out.\(browser)\n" + lines.joined(separator: "\n"),
            inputSchema: .object([
                "type": .string("object"),
                "properties": .object(["tool": .object(["type": .string("string")]), "arguments": .object(["type": .string("object")])]),
                "required": .array([.string("tool")]),
            ]),
            tier: .green, surfaces: [.agent, .talk]
        )
    }

    /// "x, y, button?" from a schema.
    private static func form(_ schema: JSONValue) -> String {
        let properties = schema["properties"]?.objectValue ?? [:], required = Set(schema["required"]?.arrayValue?.compactMap(\.stringValue) ?? [])
        let names = properties.keys.sorted { (required.contains($0) ? 0 : 1, $0) < (required.contains($1) ? 0 : 1, $1) }
        return names.map { name in
            let options = properties[name]?["enum"]?.arrayValue?.compactMap(\.stringValue) ?? []
            return name + (required.contains(name) ? "" : "?") + (options.isEmpty || options.count > 5 ? "" : ": " + options.joined(separator: "|"))
        }.joined(separator: ", ")
    }

    private static func about(_ tool: ToolSpec) -> String {
        let sentence = tool.description.prefix { $0 != "." && $0 != ":" && $0 != "(" && !$0.isNewline }.trimmingCharacters(in: .whitespaces)
        return sentence.count <= 90 ? sentence : sentence.prefix(90).split(separator: " ").dropLast().joined(separator: " ")
    }

    private static func similar(_ one: String, _ other: String) -> Bool {
        zip(one.split(separator: " "), other.split(separator: " ")).filter { $0 != $1 }.count <= 1
    }

    private static func text(_ value: JSONValue) -> String {
        (try? value.data()).flatMap { String(data: $0, encoding: .utf8) } ?? "{}"
    }
}
