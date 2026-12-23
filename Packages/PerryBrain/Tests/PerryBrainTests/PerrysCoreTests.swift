import XCTest
@testable import PerryBrain

final class PerryStoreTests: XCTestCase {
    private var dir: URL!
    private var store: PerryStore!

    override func setUp() async throws {
        dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        store = PerryStore(directory: dir)
    }

    override func tearDown() {
        try? FileManager.default.removeItem(at: dir)
    }

    func testLateRunCannotUndoAnEditOrRecreateADeletedRoutine() async throws {
        var scheduled = try await store.create(job: "Check mail")
        scheduled.schedule = .init(kind: .interval(120))
        try await store.update(scheduled)
        var edited = scheduled
        edited.schedule?.paused = true
        try await store.update(edited)
        try await store.recordRun(of: scheduled, succeeded: true, ranAt: Date())
        let saved = await store.perry(id: scheduled.id)
        XCTAssertEqual(saved, edited)
        try await store.remove(id: scheduled.id)
        try await store.recordRun(of: edited, succeeded: false, ranAt: Date())
        let deleted = await store.perry(id: scheduled.id)
        XCTAssertNil(deleted)
    }
}

final class RoutineDecisionsTests: XCTestCase {
    private let cal = Calendar.current
    private func day(_ h: Int, _ m: Int = 0, offset: Int = 0) -> Date {
        var c = cal.dateComponents([.year, .month, .day], from: Date())
        c.hour = h; c.minute = m; c.second = 0
        return cal.date(byAdding: .day, value: offset, to: cal.date(from: c)!)!
    }

    func testThreeFailuresPause() {
        var s = RoutineSchedule(kind: .interval(60))
        for _ in 0..<2 {
            s = RoutineDecisions.record(s, succeeded: false, ranAt: Date())
        }
        XCTAssertFalse(s.paused)
        s = RoutineDecisions.record(s, succeeded: false, ranAt: Date())
        XCTAssertTrue(s.paused)
    }

    func testOnceRunsOnce() {
        let s = RoutineSchedule(kind: .once(Date().addingTimeInterval(-60)))
        XCTAssertTrue(RoutineDecisions.shouldRun(s, now: Date(), isAwake: true, hasNetwork: true))
        let ran = RoutineDecisions.record(s, succeeded: true, ranAt: Date())
        XCTAssertFalse(RoutineDecisions.shouldRun(ran, now: Date(), isAwake: true, hasNetwork: true))
    }
}

final class MemoryFilesTests: XCTestCase {
    private var dir: URL!
    private var files: MemoryFiles!

    override func setUp() {
        dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        files = MemoryFiles(directory: dir)
    }

    override func tearDown() {
        try? FileManager.default.removeItem(at: dir)
    }

    func testProfileFieldsUpsertOneLineEach() throws {
        XCTAssertNil(files.profileField("Name"))
        try files.writeProfile("prefers terse answers")
        try files.setProfileField("Name", "Ada")
        XCTAssertEqual(files.profile(), "prefers terse answers\n- Name: Ada\n")
        try files.setProfileField("Name", "  Ada Lovelace ")
        try files.setProfileField("Work", "Designer")
        XCTAssertEqual(files.profile(), "prefers terse answers\n- Name: Ada Lovelace\n- Work: Designer\n")
        XCTAssertEqual(files.profileField("name"), "Ada Lovelace")
        try files.setProfileField("Name", "")
        XCTAssertNil(files.profileField("Name"))
        XCTAssertEqual(files.profile(), "prefers terse answers\n- Work: Designer\n")
    }
}
