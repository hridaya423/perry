import Foundation
import XCTest
@testable import Perry

final class NativeDocumentInputTests: XCTestCase {
    private var directory: URL!

    override func setUpWithError() throws {
        directory = FileManager.default.temporaryDirectory.appendingPathComponent("native-input-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    }

    override func tearDown() {
        try? FileManager.default.removeItem(at: directory)
    }

    private func makeFile(_ text: String = "start") throws -> URL {
        let url = directory.appendingPathComponent("note.txt")
        try Data(text.utf8).write(to: url)
        return url
    }

    func testASymbolicLinkIsNeverWatched() throws {
        let target = try makeFile()
        let link = directory.appendingPathComponent("link.txt")
        try FileManager.default.createSymbolicLink(at: link, withDestinationURL: target)
        XCTAssertNil(FileChangeWatch(url: link))
    }

    // MARK: SettleWait

    func testAChangeThatLandsBeforeTheFirstWaitIsNotLost() async throws {
        let monitor = AXAppChangeMonitor()
        let mark = monitor.changeCount
        monitor.noteSignal()
        let started = ContinuousClock.now
        let landed = try await SettleWait.until(
            signals: monitor, after: mark, limit: .seconds(5), early: .milliseconds(4), late: .milliseconds(16)
        ) { true }
        XCTAssertTrue(landed)
        XCTAssertLessThan(started.duration(to: .now), .milliseconds(500))
    }
}
