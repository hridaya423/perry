import XCTest
@testable import PerryGuide
import PerryCore
import PerryRuntimes

private struct TestMemoryEnvelope: Codable {
    let version: Int
    let configuration: MemoryConfiguration
    let records: [MemoryRecord]
}

private struct TestLegacyMemoryFile: Encodable {
    let configuration: MemoryConfiguration
    let records: [MemoryRecord]
}

final class MemoryStoreTests: XCTestCase {
    private var directory: URL!

    override func setUp() {
        super.setUp()
        directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("perry-memory-tests-\(UUID().uuidString)")
        try! FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    }

    override func tearDown() {
        if let directory {
            try? FileManager.default.removeItem(at: directory)
        }
        directory = nil
        super.tearDown()
    }

    func testOffByDefaultRequiresExplicitOptIn() async {
        let store = MemoryStore(storageDirectory: directory)
        let config = await store.currentConfiguration()
        XCTAssertFalse(config.enabled)

        let accepted = await store.remember(MemoryRecord(category: .preference, summary: "sorts by name"))
        let records = await store.snapshot()

        XCTAssertFalse(accepted)
        XCTAssertTrue(records.isEmpty)
    }

    func testForgettingOneRecordKeepsTheRestAcrossInstances() async {
        let store = MemoryStore(storageDirectory: directory, configuration: MemoryConfiguration(enabled: true))
        let keep = MemoryRecord(category: .preference, summary: "sorts by name")
        let drop = MemoryRecord(category: .appWorkflow, summary: "exports as PDF")
        await store.remember(keep)
        await store.remember(drop)
        let forgotten = await store.forget(drop.id)
        XCTAssertTrue(forgotten)
        let reloaded = MemoryStore(storageDirectory: directory)
        let records = await reloaded.snapshot()
        XCTAssertEqual(records.map(\.id), [keep.id])
    }

    func testLegacyRawFileLoadsAndMigratesOnNextWrite() async throws {
        let fileURL = directory.appendingPathComponent("memory.json")
        let legacyRecord = MemoryRecord(
            id: UUID(uuidString: "10D7F3B8-43C6-46A8-AD8A-11B4D1C57D4C")!,
            category: .pastSession,
            summary: "renamed the notes",
            createdAt: Date(timeIntervalSince1970: 1_700_000_001)
        )
        let legacyData = try JSONEncoder().encode(
            TestLegacyMemoryFile(configuration: MemoryConfiguration(enabled: true), records: [legacyRecord])
        )
        try legacyData.write(to: fileURL)

        let store = MemoryStore(storageDirectory: directory, configuration: MemoryConfiguration(enabled: true))
        let loadedRecords = await store.snapshot()
        XCTAssertEqual(loadedRecords, [legacyRecord])

        let accepted = await store.remember(MemoryRecord(category: .preference, summary: "prefers concise replies"))
        XCTAssertTrue(accepted)
        let migratedData = try Data(contentsOf: fileURL)
        let migratedEnvelope = try JSONDecoder().decode(TestMemoryEnvelope.self, from: migratedData)
        XCTAssertEqual(migratedEnvelope.version, 1)
        XCTAssertEqual(migratedEnvelope.records.map(\.summary), [legacyRecord.summary, "prefers concise replies"])
    }

    func testCorruptPrimaryRestoresTheLastValidMemoryBackup() async throws {
        let first = MemoryRecord(
            category: .preference,
            summary: "first memory",
            createdAt: Date(timeIntervalSince1970: 1_700_000_000)
        )
        let second = MemoryRecord(
            category: .pastSession,
            summary: "second memory",
            createdAt: Date(timeIntervalSince1970: 1_700_000_001)
        )
        let store = MemoryStore(storageDirectory: directory, configuration: MemoryConfiguration(enabled: true))
        let rememberedFirst = await store.remember(first)
        let rememberedSecond = await store.remember(second)
        XCTAssertTrue(rememberedFirst)
        XCTAssertTrue(rememberedSecond)
        let fileURL = directory.appendingPathComponent("memory.json")
        let backupURL = fileURL.appendingPathExtension("backup")
        let backupData = try Data(contentsOf: backupURL)
        let corruptData = Data("truncated-memory".utf8)
        try corruptData.write(to: fileURL)

        let recovered = MemoryStore(storageDirectory: directory)

        let records = await recovered.snapshot()
        XCTAssertEqual(records, [first])
        XCTAssertEqual(try Data(contentsOf: fileURL), backupData)
        guard case .recoveredCorruptFile(_, let quarantinePath, _) = await recovered.lastPersistenceError else {
            return XCTFail("expected primary corruption to remain visible")
        }
        XCTAssertEqual(try Data(contentsOf: URL(fileURLWithPath: quarantinePath)), corruptData)
    }

    func testDisablingCategoryStopsExistingRecordsFromBeingRecalled() async {
        let store = MemoryStore(storageDirectory: nil, configuration: MemoryConfiguration(enabled: true))
        _ = await store.remember(MemoryRecord(category: .preference, summary: "prefers compact windows"))

        var configuration = await store.currentConfiguration()
        configuration.categoryToggles[.preference] = false
        await store.setConfiguration(configuration)

        let recalled = await store.recall(category: .preference, appBundleID: nil)
        let context = await store.promptContext(appBundleID: nil)
        XCTAssertTrue(recalled.isEmpty)
        XCTAssertNil(context)
    }

    func testWipeClearsEverythingIncludingDisk() async {
        let store = MemoryStore(storageDirectory: directory, configuration: MemoryConfiguration(enabled: true))
        _ = await store.remember(MemoryRecord(category: .preference, summary: "dark mode always"))
        await store.wipe()

        let reloaded = MemoryStore(storageDirectory: directory)
        let afterWipe = await reloaded.snapshot()
        XCTAssertTrue(afterWipe.isEmpty)
        XCTAssertFalse(FileManager.default.fileExists(atPath: directory.appendingPathComponent("PROFILE.md").path))
        XCTAssertFalse(FileManager.default.fileExists(atPath: directory.appendingPathComponent("VOLATILE.md").path))
    }
}
