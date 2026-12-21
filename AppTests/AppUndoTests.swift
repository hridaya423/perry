import PerryBrain
import PerryGuide
import XCTest
@testable import Perry

private final class UndoControl: AppUndoTarget, @unchecked Sendable {
    var value = "after"

    func currentValue() async -> String? { value }
    func restore(_ new: String) async { value = new }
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

    func testApprovedUndoRestoresAndForgetsOnlyWhatItRestored() async throws {
        let text = try await answer(recordedRun()) { _, _ in .approvedOnce }

        XCTAssertEqual(control.value, "before")
        XCTAssertEqual(text, "Put back: “Title” in Notes.\nCan’t undo: clicked “Send” in Mail.")
        XCTAssertEqual(journal.run(matching: nil)?.entries.map(\.summary), ["clicked “Send”"])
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

    func testTurnAnswersWithoutAnActionWhenNothingIsReversible() throws {
        let request = try XCTUnwrap(AppUndoRequest("undo that"))
        guard case .answer(let empty) = AppUndoTurn(request, journal: journal) else { return XCTFail("ran") }
        XCTAssertTrue(empty.hasPrefix("I have no app changes"))

        journal.record(AppActionEntry(appName: "Mail", summary: "clicked “Send”", change: .irreversible), run: UUID())
        guard case .answer(let text) = AppUndoTurn(request, journal: journal) else { return XCTFail("ran") }
        XCTAssertEqual(text, "I didn’t put anything back.\nCan’t undo: clicked “Send” in Mail.")
    }

    func testActionsWithoutAReadableControlAreNamedAsNotUndoable() {
        let run = UUID()
        let steps = [
            AppUndoCapture.Step(operation: .click(.label("Send", point: nil)), point: nil, label: "Send"),
            AppUndoCapture.Step(operation: .hotkey(keys: ["cmd", "a"], target: nil), point: nil, label: nil),
            AppUndoCapture.Step(operation: .pressKey(key: "return", modifiers: nil, target: nil), point: nil, label: nil),
            AppUndoCapture.Step(operation: .typeText(text: "private words", target: nil), point: nil, label: nil),
        ]
        AppUndoCapture(steps, pid: nil).record(runID: run, succeeded: true, journal: journal)

        XCTAssertEqual(
            journal.run(matching: nil)?.entries.map(\.summary),
            ["clicked “Send”", "pressed return", "typed into a field"]
        )
    }
}
