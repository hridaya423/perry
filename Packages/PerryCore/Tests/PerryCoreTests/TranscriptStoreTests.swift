import XCTest
@testable import PerryCore

final class TranscriptStoreTests: XCTestCase {
    private var directory: URL!

    override func setUp() {
        super.setUp()
        directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("perry-transcript-tests-\(UUID().uuidString)")
        try! FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    }

    override func tearDown() {
        if let directory {
            try? FileManager.default.removeItem(at: directory)
        }
        directory = nil
        super.tearDown()
    }

    func testRemovesWhatIsPastTheLimitAndNothingFromBeforeIt() async throws {
        let store = TranscriptStore(directory: directory), day: TimeInterval = 86_400, now = Date(timeIntervalSince1970: 1_800_000_000)
        for age in [90.0, 40, 5] {
            let date = now - age * day
            await store.append(TranscriptEntry(sessionID: UUID(), request: "\(Int(age)) days old", appBundleID: nil, summary: "", outcome: .completed, startedAt: date, finishedAt: date + 1, steps: [], verified: nil))
        }
        let removed = await store.removeEntries(startedAfter: now - 60 * day, finishedBefore: now - 30 * day)
        XCTAssertTrue(removed)
        let kept = await TranscriptStore(directory: directory).snapshot().map(\.request)
        XCTAssertEqual(kept, ["5 days old", "90 days old"])
        let days = try FileManager.default.contentsOfDirectory(atPath: directory.appendingPathComponent("Transcripts").path).filter { $0.hasSuffix(".md") }
        XCTAssertEqual(days.count, 2, "the day's own file goes too")
    }

    func testCorruptPrimaryRestoresTheLastValidTranscriptBackup() async throws {
        let first = TranscriptEntry(
            request: "first transcript",
            appBundleID: nil,
            summary: "First.",
            outcome: .completed,
            startedAt: Date(timeIntervalSince1970: 1_724_700_000),
            finishedAt: Date(timeIntervalSince1970: 1_724_700_001),
            steps: [],
            verified: nil
        )
        let second = TranscriptEntry(
            request: "second transcript",
            appBundleID: nil,
            summary: "Second.",
            outcome: .completed,
            startedAt: Date(timeIntervalSince1970: 1_724_700_002),
            finishedAt: Date(timeIntervalSince1970: 1_724_700_003),
            steps: [],
            verified: nil
        )
        let store = TranscriptStore(directory: directory)
        let appendedFirst = await store.append(first)
        let appendedSecond = await store.append(second)
        XCTAssertTrue(appendedFirst)
        XCTAssertTrue(appendedSecond)
        let indexURL = directory.appendingPathComponent("Transcripts/index.json")
        let backupURL = indexURL.appendingPathExtension("backup")
        let backupData = try Data(contentsOf: backupURL)
        let corruptData = Data("truncated-transcript".utf8)
        try corruptData.write(to: indexURL)

        let recovered = TranscriptStore(directory: directory)

        let entries = await recovered.snapshot()
        XCTAssertEqual(entries, [first])
        XCTAssertEqual(try Data(contentsOf: indexURL), backupData)
        guard case .recoveredCorruptFile(_, let quarantinePath, _) = await recovered.lastPersistenceError else {
            return XCTFail("expected primary corruption to remain visible")
        }
        XCTAssertEqual(try Data(contentsOf: URL(fileURLWithPath: quarantinePath)), corruptData)
    }

    func testFailedQuarantineBlocksOverwriteOfCorruptIndex() async throws {
        let transcriptsDirectory = directory.appendingPathComponent("Transcripts", isDirectory: true)
        try FileManager.default.createDirectory(at: transcriptsDirectory, withIntermediateDirectories: true)
        let indexURL = transcriptsDirectory.appendingPathComponent("index.json")
        let corruptData = Data("{ not valid json".utf8)
        try corruptData.write(to: indexURL)

        let store = TranscriptStore(directory: directory, fileManager: RejectingMoveFileManager())
        let initialEntries = await store.snapshot()
        XCTAssertTrue(initialEntries.isEmpty)
        guard case .quarantineFailed(let path, _) = await store.lastPersistenceError else {
            return XCTFail("expected quarantine failure")
        }
        XCTAssertEqual(path, indexURL.path)

        let entry = TranscriptEntry(
            request: "must not overwrite",
            appBundleID: nil,
            summary: "Blocked.",
            outcome: .completed,
            startedAt: Date(timeIntervalSince1970: 1_724_700_000),
            finishedAt: Date(timeIntervalSince1970: 1_724_700_001),
            steps: [],
            verified: nil
        )
        let appended = await store.append(entry)
        XCTAssertFalse(appended)
        let entries = await store.snapshot()
        XCTAssertTrue(entries.isEmpty)
        XCTAssertEqual(try Data(contentsOf: indexURL), corruptData)
    }

    func testDeleteRemovesEntryFromIndexAndDayFile() async throws {
        let day = Date(timeIntervalSince1970: 1_724_700_000)
        let doomed = TranscriptEntry(
            request: "delete this transcript",
            appBundleID: nil,
            summary: "Doomed.",
            outcome: .failed,
            startedAt: day,
            finishedAt: day.addingTimeInterval(1),
            steps: ["secret step"],
            verified: nil
        )
        let survivor = TranscriptEntry(
            request: "keep this transcript",
            appBundleID: nil,
            summary: "Survives.",
            outcome: .completed,
            startedAt: day,
            finishedAt: day.addingTimeInterval(2),
            steps: [],
            verified: true
        )
        let store = TranscriptStore(directory: directory)
        await store.append(doomed)
        await store.append(survivor)

        let deleted = await store.delete([doomed.id])
        XCTAssertTrue(deleted)
        let remaining = await store.snapshot()
        XCTAssertEqual(remaining, [survivor])

        let transcriptsDirectory = directory.appendingPathComponent("Transcripts")
        let files = try FileManager.default.contentsOfDirectory(atPath: transcriptsDirectory.path)
            .filter { $0.hasSuffix(".md") }
        XCTAssertEqual(files.count, 1)
        let markdown = try String(
            contentsOf: transcriptsDirectory.appendingPathComponent(files[0]), encoding: .utf8
        )
        XCTAssertFalse(markdown.contains("delete this transcript"))
        XCTAssertFalse(markdown.contains("secret step"))
        XCTAssertFalse(markdown.contains(doomed.id.uuidString))
        XCTAssertTrue(markdown.contains("keep this transcript"))

        let reloaded = TranscriptStore(directory: directory)
        let reloadedEntries = await reloaded.snapshot()
        XCTAssertEqual(reloadedEntries, [survivor])
    }

    func testDeleteFailureKeepsEntriesVisibleForRetry() async throws {
        let entry = TranscriptEntry(
            request: "cannot delete yet",
            appBundleID: nil,
            summary: "Persisted.",
            outcome: .completed,
            startedAt: Date(timeIntervalSince1970: 1_724_700_000),
            finishedAt: Date(timeIntervalSince1970: 1_724_700_001),
            steps: [],
            verified: nil
        )
        let store = TranscriptStore(directory: directory)
        await store.append(entry)

        let transcriptsDirectory = directory.appendingPathComponent("Transcripts")
        try FileManager.default.setAttributes([.posixPermissions: 0o555], ofItemAtPath: transcriptsDirectory.path)
        defer {
            try? FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: transcriptsDirectory.path)
        }

        let deleted = await store.delete([entry.id])
        XCTAssertFalse(deleted)
        let snapshot = await store.snapshot()
        XCTAssertEqual(snapshot, [entry])
        let issue = await store.lastPersistenceError
        XCTAssertNotNil(issue)

        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: transcriptsDirectory.path)
        let retried = await store.delete([entry.id])
        XCTAssertTrue(retried)
        let retriedSnapshot = await store.snapshot()
        XCTAssertTrue(retriedSnapshot.isEmpty)
    }
}

private final class RejectingMoveFileManager: FileManager {
    override func moveItem(at srcURL: URL, to dstURL: URL) throws {
        throw NSError(domain: "TranscriptStoreTests", code: 1)
    }
}
