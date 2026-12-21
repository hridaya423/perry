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

    func testAnInPlaceWriteWakesTheWatch() async throws {
        let url = try makeFile()
        let watch = try XCTUnwrap(FileChangeWatch(url: url))
        let mark = watch.mark
        Task.detached {
            try? await Task.sleep(for: .milliseconds(30))
            let handle = try? FileHandle(forWritingTo: url)
            try? handle?.write(contentsOf: Data("more".utf8))
            try? handle?.close()
        }
        let started = ContinuousClock.now
        let woke = await watch.wait(after: mark, within: .seconds(3))
        XCTAssertTrue(woke)
        XCTAssertLessThan(started.duration(to: .now), .seconds(1))
    }

    func testAnAtomicReplacementWakesTheWatchThroughTheDirectory() async throws {
        let url = try makeFile()
        let watch = try XCTUnwrap(FileChangeWatch(url: url))
        let mark = watch.mark
        try Data("replaced".utf8).write(to: url, options: .atomic)
        let woke = await watch.wait(after: mark, within: .seconds(3))
        XCTAssertTrue(woke)
        XCTAssertEqual(try String(contentsOf: url, encoding: .utf8), "replaced")
    }

    func testAChangeThatLandsBeforeTheWaitStillEndsIt() async throws {
        let url = try makeFile()
        let watch = try XCTUnwrap(FileChangeWatch(url: url))
        let mark = watch.mark
        try Data("early".utf8).write(to: url, options: .atomic)
        try await Task.sleep(for: .milliseconds(100))
        let started = ContinuousClock.now
        let woke = await watch.wait(after: mark, within: .seconds(3))
        XCTAssertTrue(woke)
        XCTAssertLessThan(started.duration(to: .now), .milliseconds(500), "the earlier change was counted, not waited for")
    }

    func testASilentFileTimesOutInsteadOfWakingTheCaller() async throws {
        let watch = try XCTUnwrap(FileChangeWatch(url: try makeFile()))
        let woke = await watch.wait(after: watch.mark, within: .milliseconds(60))
        XCTAssertFalse(woke)
    }

    func testASymbolicLinkIsNeverWatched() throws {
        let target = try makeFile()
        let link = directory.appendingPathComponent("link.txt")
        try FileManager.default.createSymbolicLink(at: link, withDestinationURL: target)
        XCTAssertNil(FileChangeWatch(url: link))
    }

    func testAMissingFileCannotBeWatched() {
        XCTAssertNil(FileChangeWatch(url: directory.appendingPathComponent("absent.txt")))
    }

    func testCancellingTheWaitReturnsAtOnce() async throws {
        let watch = try XCTUnwrap(FileChangeWatch(url: try makeFile()))
        let mark = watch.mark
        let waiting = Task { await watch.wait(after: mark, within: .seconds(20)) }
        try await Task.sleep(for: .milliseconds(30))
        waiting.cancel()
        let started = ContinuousClock.now
        let woke = await waiting.value
        XCTAssertFalse(woke)
        XCTAssertLessThan(started.duration(to: .now), .seconds(1))
    }

    func testAMonitorWaitEndsAtOnceForASignalAlreadyPastTheMark() async {
        let monitor = AXAppChangeMonitor()
        let mark = monitor.changeCount
        monitor.noteSignal()
        let started = ContinuousClock.now
        let woke = await monitor.wait(after: mark, within: .seconds(5))
        XCTAssertTrue(woke)
        XCTAssertLessThan(started.duration(to: .now), .milliseconds(500))
        let quiet = await monitor.wait(after: monitor.changeCount, within: .milliseconds(40))
        XCTAssertFalse(quiet)
    }

    // MARK: SettleWait

    private final class FakeSignal: ChangeSignal, @unchecked Sendable {
        private let lock = NSLock()
        private var count = 0
        private var marks: [Int] = []
        private var gate: CheckedContinuation<Void, Never>?
        private let blocks: Bool

        init(blocks: Bool = false) { self.blocks = blocks }

        var changeMark: Int { lock.withLock { count } }
        var waitedAfter: [Int] { lock.withLock { marks } }
        func bump() { lock.withLock { count += 1 } }

        func release() {
            let waiting = lock.withLock { () -> CheckedContinuation<Void, Never>? in
                defer { gate = nil }
                return gate
            }
            waiting?.resume()
        }

        func wait(after mark: Int, within: Duration) async -> Bool {
            let ready = lock.withLock { () -> Bool in
                marks.append(mark)
                return count > mark
            }
            if ready || !blocks { return ready }
            await withCheckedContinuation { continuation in lock.withLock { gate = continuation } }
            return true
        }
    }

    private final class Counter: @unchecked Sendable {
        private let lock = NSLock()
        private var value = 0
        var count: Int { lock.withLock { value } }
        func next() -> Int { lock.withLock { value += 1; return value } }
    }

    func testTheDelayDoublesToTheEarlyCapAndRelaxesWhenTheEditorIsSlow() {
        let early = Duration.milliseconds(4), late = Duration.milliseconds(16)
        func next(_ delay: Int, elapsed: Int) -> Int {
            let result = SettleWait.nextDelay(
                after: .milliseconds(delay), elapsed: .milliseconds(elapsed), early: early, late: late
            )
            return Int(result / .milliseconds(1))
        }
        XCTAssertEqual(next(1, elapsed: 0), 2)
        XCTAssertEqual(next(2, elapsed: 3), 4)
        XCTAssertEqual(next(4, elapsed: 10), 4)
        XCTAssertEqual(next(4, elapsed: 60), 8)
        XCTAssertEqual(next(8, elapsed: 70), 16)
        XCTAssertEqual(next(16, elapsed: 200), 16)
    }

    func testTheFirstReadWaitsForTheEditorInsteadOfSpendingARoundTrip() async throws {
        let signal = FakeSignal(blocks: true)
        let reads = Counter()
        let waiting = Task {
            try await SettleWait.until(
                signals: signal, after: signal.changeMark, limit: .seconds(5), early: .milliseconds(4), late: .milliseconds(16)
            ) { reads.next() >= 1 }
        }
        try await Task.sleep(for: .milliseconds(40))
        XCTAssertEqual(reads.count, 0)
        signal.release()
        let landed = try await waiting.value
        XCTAssertTrue(landed)
        XCTAssertEqual(reads.count, 1)
    }

    func testAChangeDuringAReadWakesTheNextWaitAtOnce() async throws {
        let signal = FakeSignal()
        let reads = Counter()
        let landed = try await SettleWait.until(
            signals: signal, after: signal.changeMark, limit: .seconds(5), early: .milliseconds(4), late: .milliseconds(16)
        ) {
            if reads.next() == 1 { signal.bump(); return false }
            return true
        }
        XCTAssertTrue(landed)
        XCTAssertEqual(signal.waitedAfter, [0, 0])
    }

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

    func testASilentEditorEndsAtTheLimitWithoutSignals() async throws {
        let reads = Counter()
        let started = ContinuousClock.now
        let landed = try await SettleWait.until(
            signals: nil, after: 0, limit: .milliseconds(80), early: .milliseconds(4), late: .milliseconds(16)
        ) { _ = reads.next(); return false }
        XCTAssertFalse(landed)
        XCTAssertGreaterThanOrEqual(started.duration(to: .now), .milliseconds(80))
        XCTAssertLessThan(started.duration(to: .now), .seconds(1))
        XCTAssertGreaterThan(reads.count, 1)
    }

    func testCancellationEndsTheWaitWithoutAnotherRead() async throws {
        let reads = Counter()
        let waiting = Task {
            try await SettleWait.until(
                signals: nil, after: 0, limit: .seconds(30), early: .milliseconds(4), late: .milliseconds(16)
            ) { _ = reads.next(); return false }
        }
        try await Task.sleep(for: .milliseconds(30))
        waiting.cancel()
        let settled = reads.count
        let started = ContinuousClock.now
        do {
            _ = try await waiting.value
            XCTFail("A cancelled wait must throw")
        } catch is CancellationError {}
        XCTAssertLessThan(started.duration(to: .now), .seconds(1))
        XCTAssertLessThanOrEqual(reads.count, settled + 1)
    }
}
