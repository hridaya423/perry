import XCTest
@testable import PerryCore

final class ActivityLogTests: XCTestCase {
    private var tempDirectory: URL!

    override func setUp() {
        super.setUp()
        tempDirectory = FileManager.default.temporaryDirectory
            .appendingPathComponent("perry-activity-tests-\(UUID().uuidString)")
        try! FileManager.default.createDirectory(at: tempDirectory, withIntermediateDirectories: true)
    }

    override func tearDown() {
        if let tempDirectory {
            try? FileManager.default.removeItem(at: tempDirectory)
        }
        tempDirectory = nil
        super.tearDown()
    }

    func testLegacyArrayLoadsAndMigratesOnNextWrite() async throws {
        let fileURL = tempDirectory.appendingPathComponent("activity-log.json")
        let legacyEntry = ActivityEntry(
            actionSummary: "legacy entry",
            targetAppBundleID: nil,
            tier: .green,
            outcome: .allowed,
            reversible: true
        )
        let encoder = JSONEncoder()
        encoder.dateEncodingStrategy = .iso8601
        try encoder.encode([legacyEntry]).write(to: fileURL)

        let log = ActivityLog(storageDirectory: tempDirectory)
        let loaded = await log.snapshot()
        XCTAssertEqual(loaded.map(\.actionSummary), [legacyEntry.actionSummary])
        XCTAssertEqual(loaded.map(\.tier), [legacyEntry.tier])
        let recorded = await log.record(
            ActivityEntry(
                actionSummary: "new entry",
                targetAppBundleID: nil,
                tier: .green,
                outcome: .allowed,
                reversible: true
            )
        )
        XCTAssertTrue(recorded)

        let object = try XCTUnwrap(
            JSONSerialization.jsonObject(with: Data(contentsOf: fileURL)) as? [String: Any]
        )
        XCTAssertEqual(object["version"] as? Int, 1)
        XCTAssertEqual((object["entries"] as? [[String: Any]])?.count, 2)
    }

    func testCorruptPrimaryRestoresTheLastValidActivityBackup() async throws {
        let first = ActivityEntry(
            actionSummary: "first activity",
            targetAppBundleID: nil,
            tier: .green,
            outcome: .allowed,
            reversible: true
        )
        let second = ActivityEntry(
            actionSummary: "second activity",
            targetAppBundleID: nil,
            tier: .green,
            outcome: .allowed,
            reversible: true
        )
        let log = ActivityLog(storageDirectory: tempDirectory)
        let recordedFirst = await log.record(first)
        let recordedSecond = await log.record(second)
        XCTAssertTrue(recordedFirst)
        XCTAssertTrue(recordedSecond)
        let fileURL = tempDirectory.appendingPathComponent("activity-log.json")
        let backupURL = fileURL.appendingPathExtension("backup")
        let backupData = try Data(contentsOf: backupURL)
        let corruptData = Data("truncated-activity".utf8)
        try corruptData.write(to: fileURL)

        let recovered = ActivityLog(storageDirectory: tempDirectory)

        let entries = await recovered.snapshot()
        XCTAssertEqual(entries.map(\.actionSummary), [first.actionSummary])
        XCTAssertEqual(try Data(contentsOf: fileURL), backupData)
        guard case .recoveredCorruptFile(_, let quarantinePath, _) = await recovered.lastPersistenceError else {
            return XCTFail("expected primary corruption to remain visible")
        }
        XCTAssertEqual(try Data(contentsOf: URL(fileURLWithPath: quarantinePath)), corruptData)
    }

    func testFailedQuarantineBlocksOverwriteOfCorruptFile() async throws {
        let fileURL = tempDirectory.appendingPathComponent("activity-log.json")
        let corruptData = Data("not valid activity log".utf8)
        try corruptData.write(to: fileURL)

        let log = ActivityLog(storageDirectory: tempDirectory, fileManager: RejectingMoveFileManager())
        let initialEntries = await log.snapshot()
        XCTAssertTrue(initialEntries.isEmpty)
        guard case .quarantineFailed(let path, _) = await log.lastPersistenceError else {
            return XCTFail("expected activity log quarantine failure")
        }
        XCTAssertEqual(path, fileURL.path)

        let recorded = await log.record(
            ActivityEntry(
                actionSummary: "must not overwrite",
                targetAppBundleID: nil,
                tier: .green,
                outcome: .allowed,
                reversible: true
            )
        )
        XCTAssertFalse(recorded)
        let entries = await log.snapshot()
        XCTAssertTrue(entries.isEmpty)
        XCTAssertEqual(try Data(contentsOf: fileURL), corruptData)
    }
}

private final class RejectingMoveFileManager: FileManager {
    override func moveItem(at srcURL: URL, to dstURL: URL) throws {
        throw NSError(domain: "ActivityLogTests", code: 1)
    }
}
