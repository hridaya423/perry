@testable import PerryBrain
import XCTest

final class ToolMenuTests: XCTestCase {
    private let point = toolSchema(["x": .object(["type": .string("number")]), "button": .object(["type": .string("string"), "enum": .array([.string("left"), .string("right")])])], required: ["x"])

    private func tools() -> [RecordingExecutor] {
        let extras = (1...10).map { ToolSpec(name: "extra.tool\($0)", description: "Does thing \($0). More detail nobody needs yet.", inputSchema: toolSchema(["a\($0)": .object(["type": .string("string")])])) }
        return ([ToolSpec(name: "ui.do", description: "steps", inputSchema: toolSchema([:])),
                 ToolSpec(name: "ui.click", description: "Click a control", inputSchema: toolSchema([:])),
                 ToolSpec(name: "ui.steps", description: "batch", inputSchema: toolSchema([:])),
                 ToolSpec(name: "browser.click", description: "Click in a page. Long story.", inputSchema: point),
                 ToolSpec(name: "browser.page", description: "Read a page", inputSchema: toolSchema([:]))] + extras).map(RecordingExecutor.init)
    }

    func testTheModelSeesAFewToolsAndCanReachTheRest() throws {
        let menu = try XCTUnwrap(ToolMenu(tools().map(\.spec)))
        XCTAssertEqual(menu.offered.map(\.name), ["ui.do", "ui.steps", "more"])
        let list = try XCTUnwrap(menu.offered.last?.description)
        XCTAssertTrue(list.contains("browser.click(x, button?: left|right) Click in a page"), list)
        XCTAssertTrue(list.contains("starting with browser.page"))
        XCTAssertFalse(list.contains("ui.click"))
        XCTAssertFalse(list.contains("nobody needs"))
        XCTAssertNil(ToolMenu(Array(tools().map(\.spec).prefix(5))), "a short list is sent as it is")
        XCTAssertNil(ToolMenu(tools().map(\.spec).filter { $0.name != "ui.do" }))
    }

    func testACallThroughTheMenuRunsTheRealTool() async throws {
        let executors = tools(), click = try XCTUnwrap(executors.first { $0.spec.name == "browser.click" })
        func call(_ id: String, _ arguments: [String: JSONValue]) -> [ModelEvent] {
            [.toolCall(ToolCall(id: id, name: "more", arguments: .object(arguments))), .done(.toolUse)]
        }
        let provider = ScriptedProvider(responses: [
            call("1", ["tool": .string("browser.click")]),
            call("2", ["tool": .string("browser.click"), "arguments": .object(["x": .string("far left")])]),
            call("3", ["tool": .string("browser.click"), "arguments": .string("{\"x\": 4}")]),
            call("4", ["tool": .string("nothing.here"), "arguments": .object([:])]),
            [.textDelta("Clicked."), .done(.endTurn)],
        ])
        let loop = AgentLoop(provider: provider, host: PerryToolHost(executors: executors))
        var results: [ToolResult] = [], started: [String] = []
        for await event in loop.run(system: "s", messages: [.user([.text("click it")])], context: ToolContext(surface: .agent)) {
            if case .toolCallFinished(let result) = event { results.append(result) }
            if case .toolCallStarted(let call) = event { started.append(call.name) }
        }
        XCTAssertEqual(click.calls.map(\.arguments), [.object(["x": .number(4)])])
        XCTAssertTrue(started.contains("browser.click"))
        func text(_ index: Int) -> String { if case .text(let text)? = results[index].content.first { text } else { "" } }
        XCTAssertEqual(results.count, 4)
        XCTAssertTrue(text(0).contains("Long story") && text(0).contains("\"button\""), text(0))
        XCTAssertTrue(text(0).contains("{\"arguments\":") && text(0).contains("That ran nothing"), text(0))
        XCTAssertTrue(results[1].isError && text(1).contains("Long story"), text(1))
        XCTAssertFalse(results[2].isError)
        XCTAssertTrue(text(3).contains("no tool called"), text(3))
        XCTAssertEqual(provider.requests.first?.tools.map(\.name), ["ui.do", "ui.steps", "more"])
        guard case .assistant(_, let calls)? = provider.requests[1].messages.dropFirst().first else { return XCTFail() }
        XCTAssertEqual(calls.map(\.name), ["more"], "the model reads back what it wrote")
    }

    func testAToolIsFoundUnderTheNamesModelsUse() throws {
        let menu = try XCTUnwrap(ToolMenu(tools().map(\.spec)))
        func name(_ tool: String) -> String { menu.unwrap(ToolCall(id: "1", name: "more", arguments: .object(["tool": .string(tool)]))).name }
        XCTAssertEqual(name("ui.steps"), "ui.steps", "it already has this one")
        XCTAssertEqual(name("perry_0_browser_page"), "browser.page")
        XCTAssertEqual(name("nothing.here"), "more")
    }
}
