import Foundation
import XCTest
@testable import PerryRuntimes

final class StrictActionDecodingTests: XCTestCase {
    private let workspace = URL(fileURLWithPath: "/private/tmp/perry-strict-plan", isDirectory: true)

    func testStrictOperationMatchesSynthesizedShapeAcrossNestedFamilies() throws {
        let operations: [ExecutableAction.Operation] = [
            .computer(
                window: .init(bundleID: "com.apple.TextEdit", processID: 11, windowID: 22, connectionGeneration: 3),
                command: .hotkey(key: "s", modifiers: [.command, .shift], target: nil)
            ),
            .integration(
                accountID: "slack-account",
                command: .slackSendMessage(channelID: "C123", text: "Keep this exact text")
            ),
            .shell(
                workspace: workspace,
                executable: .init(
                    path: URL(fileURLWithPath: "/opt/perry/codex"),
                    version: "fixture-1",
                    sha256: String(repeating: "a", count: 64)
                ),
                confinement: .workspaceReadWrite,
                command: .codingTask(runtimeID: "codex", prompt: "Inspect the workspace")
            ),
            .transform(
                workspace: workspace,
                command: .createUTF8File(path: "report.txt", contents: "e\u{301}\r\n🍐")
            ),
            .askUser(prompt: "Choose a report", choices: ["Monthly", "Annual"]),
        ]

        for operation in operations {
            let data = try JSONEncoder().encode(OperationEnvelope(operation: operation))
            let decoded = try JSONDecoder().decode(StrictOperationEnvelope.self, from: data).operation
            XCTAssertEqual(decoded, operation)
        }
    }
}

private struct OperationEnvelope: Encodable {
    let operation: ExecutableAction.Operation
}

private struct StrictOperationEnvelope: Decodable {
    let operation: ExecutableAction.Operation

    init(from decoder: Decoder) throws {
        let fields = try PlanDecodingFields(decoder, allowed: ["operation"])
        operation = try ExecutableAction.Operation.decodeStrict(from: fields.decoder("operation"))
    }
}
