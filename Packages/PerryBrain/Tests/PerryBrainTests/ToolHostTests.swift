import XCTest
import PerryCore
@testable import PerryBrain

final class ToolHostTests: XCTestCase {
    private func host(_ specs: [(String, TrustTier, Set<ToolSurface>)]) -> (PerryToolHost, [RecordingExecutor]) {
        let executors = specs.map { name, tier, surfaces in
            RecordingExecutor(spec: ToolSpec(
                name: name, description: name,
                inputSchema: toolSchema([:]), tier: tier, surfaces: surfaces
            ))
        }
        return (PerryToolHost(executors: executors), executors)
    }

    private func call(_ name: String, _ args: JSONValue = .object([:])) -> ToolCall {
        ToolCall(id: "c1", name: name, arguments: args)
    }

    func testCancellationDuringApprovalPreventsExecution() async {
        let (host, executors) = host([("files.delete", .orange, [.agent])])
        let request = call("files.delete")
        let task = Task {
            await host.handle(request, context: ToolContext(
                surface: .agent,
                approve: { _, _ in
                    withUnsafeCurrentTask { $0?.cancel() }
                    return .approvedOnce
                }
            ))
        }
        let result = await task.value
        XCTAssertTrue(result.isError)
        XCTAssertEqual(executors[0].callCount, 0)
    }

    func testSuggestionsCannotUseScreenOrWriteToolsEvenIfRegistered() async {
        let (host, executors) = host([
            ("integrations.read", .green, [.agent, .suggestions]),
            ("integrations.write", .orange, [.agent, .suggestions]),
            ("screen.observe", .green, [.agent, .suggestions]),
            ("ui.click", .yellow, [.agent, .suggestions])
        ])
        XCTAssertEqual(host.specs(for: .suggestions).map(\.name), ["integrations.read"])
        for name in ["integrations.write", "screen.observe", "ui.click"] {
            let result = await host.handle(call(name), context: ToolContext(surface: .suggestions))
            XCTAssertTrue(result.isError)
        }
        XCTAssertTrue(executors.allSatisfy { $0.callCount == 0 })
    }

    func testGuideSurfaceRejectsActTool() async {
        let (host, executors) = host([("ui.click", .yellow, [.agent, .guide])])
        let result = await host.handle(call("ui.click"), context: ToolContext(surface: .guide))
        XCTAssertTrue(result.isError)
        XCTAssertEqual(executors[0].callCount, 0)
    }

    func testApprovalDenied() async {
        let (host, executors) = host([("files.delete", .orange, [.agent])])
        let result = await host.handle(call("files.delete"), context: ToolContext(
            surface: .agent, approve: { _, _ in .denied }
        ))
        XCTAssertTrue(result.isError)
        XCTAssertEqual(executors[0].callCount, 0)
    }

    func testRedRequiresTypedConfirmationAndApproval() async {
        let (host, executors) = host([("files.emptyTrash", .red, [.agent])])
        let noTyped = await host.handle(call("files.emptyTrash"), context: ToolContext(
            surface: .agent, approve: { _, _ in .approvedOnce }
        ))
        XCTAssertTrue(noTyped.isError)
        let noApprover = await host.handle(call("files.emptyTrash"), context: ToolContext(
            surface: .agent, redConfirmed: true
        ))
        XCTAssertTrue(noApprover.isError)
        let ok = await host.handle(call("files.emptyTrash"), context: ToolContext(
            surface: .agent, redConfirmed: true, approve: { _, _ in .approvedOnce }
        ))
        XCTAssertFalse(ok.isError)
        XCTAssertEqual(executors[0].callCount, 1)
        let cardPath = await host.handle(call("files.emptyTrash"), context: ToolContext(
            surface: .agent, approve: { _, _ in .approvedTyped }
        ))
        XCTAssertFalse(cardPath.isError)
        XCTAssertEqual(executors[0].callCount, 2)
    }
}
