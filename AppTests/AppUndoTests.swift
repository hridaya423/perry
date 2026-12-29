import PerryBrain
import PerryGuide
import XCTest
@testable import Perry

private final class UndoControl: AppUndoTarget, @unchecked Sendable {
    var value = "after"

    func currentValue() async -> String? { value }
    func restore(_ new: String, ifCurrent expected: String) async -> Bool {
        guard value == expected else { return false }
        value = new
        return true
    }
    func isSameControl(as other: any AppUndoTarget) -> Bool { (other as? UndoControl) === self }
}

final class AppUndoTests: XCTestCase {
    private let journal = AppActionJournal()
    private let control = UndoControl()

    private func recordedRun() throws -> AppActionRun {
        let id = UUID()
        journal.record(AppActionEntry(appName: "Mail", summary: "clicked “Send”", change: .irreversible), run: id)
        journal.record(AppActionEntry(
            appName: "Notes", summary: "“Title”",
            change: .value(before: "before", after: "after", target: control)
        ), run: id)
        return try XCTUnwrap(journal.run(matching: nil))
    }

    private func answer(
        _ run: AppActionRun, unattended: Bool = false,
        approve: @escaping @Sendable (ToolCall, ToolSpec) async -> ToolApproval
    ) async -> String {
        let loop = AgentLoop(provider: AppUndoProvider(), host: AppUndoTurn.host(for: run, journal: journal))
        let context = ToolContext(surface: .talk, approve: approve, unattended: unattended)
        var text = ""
        for await event in loop.run(system: "", messages: [.user([.text("undo that")])], context: context) {
            if case .textDelta(let delta) = event { text += delta }
        }
        return text
    }

    func testDeniedUndoWritesNothing() async throws {
        let text = try await answer(recordedRun()) { _, _ in .denied }

        XCTAssertEqual(control.value, "after")
        XCTAssertEqual(text, "I didn’t undo anything.")
        XCTAssertEqual(journal.run(matching: nil)?.entries.count, 2)
    }

    func testUnattendedUndoWritesNothing() async throws {
        _ = try await answer(recordedRun(), unattended: true) { _, _ in .approvedOnce }

        XCTAssertEqual(control.value, "after")
    }
}
