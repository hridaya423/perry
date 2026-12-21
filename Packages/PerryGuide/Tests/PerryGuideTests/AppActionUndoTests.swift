import XCTest
@testable import PerryGuide

private final class FakeControl: AppUndoTarget, @unchecked Sendable {
    var value: String?
    var ignoresWrites = false
    private(set) var writes: [String] = []

    init(_ value: String?) { self.value = value }

    func currentValue() async -> String? { value }
    func restore(_ new: String) async {
        writes.append(new)
        if !ignoresWrites { value = new }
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

    func testRequestMatching() {
        let cases: [(String, AppUndoRequest?)] = [
            ("undo", request(nil)),
            ("Undo that.", request(nil)),
            ("Hey Perry, undo that please", request(nil)),
            ("can you undo it for me?", request(nil)),
            ("undo what you just did", request(nil)),
            ("undo the last one", request(nil)),
            ("undo the last change", request(nil)),
            ("Undo the calendar one", request("calendar")),
            ("undo the Google Chrome changes", request("google chrome")),
            ("undo the rent reminder task", request("rent reminder")),
            ("undo that in Notes", request("notes")),
            ("undo that and send it again", nil),
            ("how do I undo that", nil),
            ("please write undo that", nil),
            ("The undo button is broken", nil),
            ("undo the last paragraph", nil),
            ("I want to undo that", nil),
            ("don't undo that", nil),
            ("redo that", nil),
            ("undone", nil),
            ("", nil),
        ]
        for (text, expected) in cases {
            XCTAssertEqual(AppUndoRequest(text), expected, text)
        }
    }

    private func request(_ target: String?) -> AppUndoRequest? {
        let text = target.map { "undo the \($0) one" } ?? "undo"
        let result = AppUndoRequest(text)
        XCTAssertEqual(result?.target, target)
        return result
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
    }

    func testAnEditTheUserAlreadyRevertedIsSettledWithoutAWrite() async {
        let field = FakeControl("b")
        let entries = [entry("“Title”", field, "a", "b"), entry("“Title”", field, "b", "c")]
        let report = await undo(entries)

        XCTAssertEqual(field.writes, [])
        XCTAssertEqual(report.leftAlone, ["“Title” in Notes (already as it was)"])
        XCTAssertEqual(report.settled, [entries[1].id])
    }

    func testNamesWhatIsGoneUnconfirmedOrIrreversible() async {
        let gone = FakeControl(nil)
        let stubborn = FakeControl("on")
        stubborn.ignoresWrites = true
        let report = await undo([
            entry("“Gone”", gone, "a", "b"),
            entry("“Stubborn”", stubborn, "off", "on"),
            AppActionEntry(appName: "Mail", summary: "pressed “Send”", change: .irreversible),
        ])

        XCTAssertEqual(report.restored, [])
        XCTAssertEqual(report.notUndoable, ["pressed “Send” in Mail"])
        XCTAssertEqual(report.leftAlone, [
            "“Stubborn” in Notes (I couldn’t confirm it went back)",
            "“Gone” in Notes (it isn’t there any more)",
        ])
    }

    func testStopLeavesTheRestUntouched() async {
        let field = FakeControl("b")
        let run = AppActionRun(id: UUID(), goal: "", entries: [entry("“Title”", field, "a", "b")])
        let report = await AppUndoEngine.undo(run, checkContinuation: { throw CancellationError() })

        XCTAssertTrue(report.stopped)
        XCTAssertEqual(field.writes, [])
    }

    func testJournalSelectsByAppOrGoalAndForgets() {
        let journal = AppActionJournal()
        let first = UUID(), second = UUID()
        journal.begin(run: first, goal: "Move the dentist appointment")
        journal.record(entry("“Title”", FakeControl("b"), "a", "b", app: "Calendar"), run: first)
        journal.begin(run: second, goal: "Rename the groceries note")
        journal.record(entry("“Name”", FakeControl("b"), "a", "b"), run: second)

        XCTAssertEqual(journal.run(matching: nil)?.id, second)
        XCTAssertEqual(journal.run(matching: "calendar")?.id, first)
        XCTAssertEqual(journal.run(matching: "dentist")?.id, first)
        XCTAssertNil(journal.run(matching: "mail"))
        XCTAssertNil(journal.run(matching: "cal"))

        journal.remove(Set(journal.run(matching: nil)!.entries.map(\.id)), run: second)
        XCTAssertEqual(journal.run(matching: nil)?.id, first)
        journal.removeAll()
        XCTAssertNil(journal.run(matching: nil))
    }

    func testJournalIsBoundedAndDropsOversizedValues() {
        let journal = AppActionJournal()
        let run = UUID()
        let long = String(repeating: "x", count: AppActionJournal.maxValueLength + 1)
        journal.record(entry("“Body”", FakeControl(long), "", long), run: run)
        XCTAssertEqual(journal.run(matching: nil)?.entries.first?.isReversible, false)

        for _ in 0..<(AppActionJournal.maxEntries + 5) {
            journal.record(entry("“T”", FakeControl("b"), "a", "b"), run: run)
        }
        XCTAssertEqual(journal.run(matching: nil)?.entries.count, AppActionJournal.maxEntries)

        for _ in 0..<(AppActionJournal.maxRuns + 5) {
            journal.record(entry("“T”", FakeControl("b"), "a", "b"), run: UUID())
        }
        journal.remove(Set(journal.run(matching: nil)!.entries.map(\.id)), run: journal.run(matching: nil)!.id)
        XCTAssertNotEqual(journal.run(matching: nil)?.id, run)
    }
}
