import XCTest
@testable import PerryGuide

private final class FakeControl: AppUndoTarget, @unchecked Sendable {
    var value: String?
    var editInFlight: String?
    var ignoresWrites = false
    private(set) var writes: [String] = []

    init(_ value: String?) { self.value = value }

    func currentValue() async -> String? {
        let seen = value
        if let editInFlight {
            value = editInFlight
            self.editInFlight = nil
        }
        return seen
    }
    func restore(_ new: String, ifCurrent expected: String) async -> Bool {
        guard value == expected else { return false }
        writes.append(new)
        if !ignoresWrites { value = new }
        return true
    }
    func isSameControl(as other: any AppUndoTarget) -> Bool { (other as? FakeControl) === self }
}

final class AppActionUndoTests: XCTestCase {
    private func entry(_ summary: String, _ control: FakeControl, _ before: String, _ after: String, app: String = "Notes") -> AppActionEntry {
        AppActionEntry(appName: app, summary: summary, change: .value(before: before, after: after, target: control))
    }

    private func undo(_ entries: [AppActionEntry]) async -> AppUndoReport {
        await AppUndoEngine.undo(AppActionRun(id: UUID(), goal: "", entries: entries), checkContinuation: {}, readBackDelay: .zero)
    }

    func testRestoresNewestFirst() async {
        let field = FakeControl("c")
        let report = await undo([entry("“Title”", field, "a", "b"), entry("“Title”", field, "b", "c")])

        XCTAssertEqual(field.writes, ["b", "a"])
        XCTAssertEqual(report.restored.count, 2)
        XCTAssertEqual(report.message, "Put back: “Title” in Notes.")
    }

    func testLeavesUserChangesAndOlderEditsOfTheSameControl() async {
        let field = FakeControl("typed by the user")
        let report = await undo([entry("“Title”", field, "a", "b"), entry("“Title”", field, "b", "c")])

        XCTAssertEqual(field.writes, [])
        XCTAssertEqual(report.leftAlone, ["“Title” in Notes (changed since I edited it)"])
        XCTAssertTrue(report.settled.isEmpty)

        let editing = FakeControl("b")
        editing.editInFlight = "typed during undo"
        let pending = await undo([entry("“Title”", editing, "a", "b")])
        XCTAssertEqual(editing.value, "typed during undo")
        XCTAssertTrue(pending.settled.isEmpty)
    }

    func testStopLeavesTheRestUntouched() async {
        let field = FakeControl("b")
        let run = AppActionRun(id: UUID(), goal: "", entries: [entry("“Title”", field, "a", "b")])
        let report = await AppUndoEngine.undo(run, checkContinuation: { throw CancellationError() })

        XCTAssertTrue(report.stopped)
        XCTAssertEqual(field.writes, [])
    }
}
