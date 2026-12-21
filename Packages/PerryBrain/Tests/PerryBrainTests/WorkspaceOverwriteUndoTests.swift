import Darwin
import XCTest
@testable import PerryBrain

final class WorkspaceOverwriteUndoTests: XCTestCase {
    private var root: URL!
    private var backend: LocalWorkspaceFiles!

    override func setUpWithError() throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        backend = try LocalWorkspaceFiles(root: root)
    }

    override func tearDown() {
        try? FileManager.default.removeItem(at: root)
    }

    private func identity(_ name: String) throws -> (inode: ino_t, seconds: Int, nanos: Int) {
        var info = Darwin.stat()
        XCTAssertEqual(lstat(root.appendingPathComponent(name).path, &info), 0)
        return (info.st_ino, info.st_mtimespec.tv_sec, info.st_mtimespec.tv_nsec)
    }

    func testOverwriteWithIdenticalBytesLeavesTheFileUntouchedAndStillReturnsUndo() async throws {
        try await backend.write(path: "a.txt", contents: "same")
        let before = try identity("a.txt")
        try await Task.sleep(for: .milliseconds(20))
        let previous = try await backend.overwrite(path: "a.txt", contents: "same")
        let after = try identity("a.txt")
        XCTAssertEqual(previous, "same")
        XCTAssertEqual(before.inode, after.inode)
        XCTAssertEqual(before.seconds, after.seconds)
        XCTAssertEqual(before.nanos, after.nanos)
    }

    func testOverwriteReturnsTheExactReplacedTextAndLeavesNoTempFile() async throws {
        try await backend.write(path: "a.txt", contents: "héllo 🌍\nline two")
        let previous = try await backend.overwrite(path: "a.txt", contents: "new")
        XCTAssertEqual(previous, "héllo 🌍\nline two")
        let restored = try await backend.overwrite(path: "a.txt", contents: try XCTUnwrap(previous))
        XCTAssertEqual(restored, "new")
        let back = try await backend.read(path: "a.txt", maxBytes: 1_024)
        XCTAssertEqual(back.text, "héllo 🌍\nline two")
        let names = try FileManager.default.contentsOfDirectory(atPath: root.path)
        XCTAssertEqual(names, ["a.txt"])
    }

    func testOverwriteOfAMissingFileCreatesItWithNoUndo() async throws {
        let previous = try await backend.overwrite(path: "fresh.txt", contents: "x")
        XCTAssertNil(previous)
        let made = try await backend.read(path: "fresh.txt", maxBytes: 10)
        XCTAssertEqual(made.text, "x")
    }

    func testOverwriteRefusesAFolderInsteadOfReplacingIt() async throws {
        try await backend.makeDirectory(path: "Docs")
        try await backend.write(path: "Docs/keep.txt", contents: "k")
        do {
            _ = try await backend.overwrite(path: "Docs", contents: "x")
            XCTFail("a folder must not be replaced by a file")
        } catch {
            XCTAssertTrue(error.localizedDescription.contains("folder"))
        }
        let kept = try await backend.read(path: "Docs/keep.txt", maxBytes: 10)
        XCTAssertEqual(kept.text, "k")
    }

    func testOverwriteOfANonTextFileReplacesItButOffersNoUndo() async throws {
        try Data([0xFF, 0xFE, 0x00, 0x80]).write(to: root.appendingPathComponent("blob.bin"))
        let previous = try await backend.overwrite(path: "blob.bin", contents: "text")
        XCTAssertNil(previous)
    }

    func testOverwriteOfAFileOverTheWriteCapOffersNoUndo() async throws {
        let big = Data(repeating: 0x61, count: LocalWorkspaceFiles.maximumWriteBytes + 1)
        try big.write(to: root.appendingPathComponent("big.txt"))
        let previous = try await backend.overwrite(path: "big.txt", contents: "small")
        XCTAssertNil(previous)
        let now = try await backend.read(path: "big.txt", maxBytes: 10)
        XCTAssertEqual(now.text, "small")
    }

    func testWriteStillRefusesAnExistingFileWithTheOverwriteHint() async throws {
        try await backend.write(path: "a.txt", contents: "1")
        do {
            try await backend.write(path: "a.txt", contents: "2")
            XCTFail("write must not replace")
        } catch let error as WorkspaceFileError {
            XCTAssertTrue(error.message.contains("files.overwrite"))
        }
        let kept = try await backend.read(path: "a.txt", maxBytes: 10)
        XCTAssertEqual(kept.text, "1")
    }
}
