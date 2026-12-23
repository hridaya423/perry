import XCTest
import Darwin
@testable import PerryRuntimes

final class CLIProcessLifetimeTests: XCTestCase {
    func testTimeoutCannotBecomeSuccessWhenTerminationHandlerExitsZero() async {
        do {
            let result = try await CLIRuntime.runProcess(
                executable: URL(fileURLWithPath: "/bin/sh"),
                arguments: ["-c", "trap 'exit 0' TERM; while :; do /bin/sleep 1; done"],
                timeout: 0.2
            )
            XCTFail("A timed-out command returned exit code \(result.exitCode)")
        } catch {
            XCTAssertTrue(String(describing: error).contains("timeout"))
        }
    }

    func testOutputOverflowOnEitherStreamFailsInsteadOfReturningPartialOutput() async {
        for redirect in ["", " >&2"] {
            do {
                _ = try await CLIRuntime.runProcess(
                    executable: URL(fileURLWithPath: "/bin/sh"),
                    arguments: ["-c", "/usr/bin/head -c 16384 /dev/zero\(redirect)"],
                    timeout: 1, maximumOutputBytes: 4096
                )
                XCTFail("Oversized output must fail")
            } catch {
                XCTAssertTrue(String(describing: error).contains("output exceeded its byte limit"))
            }
        }
    }

    func testCancellationEscalatesWhenTheWorkerDescendantIgnoresTermination() async throws {
        try await assertDescendantStops(ignoringTermination: true)
    }

    private func assertDescendantStops(ignoringTermination: Bool) async throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        addTeardownBlock { try FileManager.default.removeItem(at: directory) }
        let marker = directory.appendingPathComponent("pids")
        let trap = ignoringTermination ? #"trap "" TERM; "# : ""
        let script = #"/bin/sh -c '\#(trap)printf "%s %s" "$PPID" "$$" > "$1.tmp"; /bin/mv "$1.tmp" "$1"; exec /bin/sleep 30' fixture "$1" & wait"#
        let task = Task {
            try await CLIRuntime.runProcess(
                executable: URL(fileURLWithPath: "/bin/sh"),
                arguments: ["-c", script, "fixture", marker.path],
                timeout: 5
            )
        }
        addTeardownBlock {
            task.cancel()
            do { _ = try await task.value }
            catch is CancellationError {}
            catch { XCTFail("Worker cleanup failed: \(error)") }
        }
        let clock = ContinuousClock()
        let deadline = clock.now.advanced(by: .seconds(2))
        while !FileManager.default.fileExists(atPath: marker.path), clock.now < deadline {
            try await Task.sleep(for: .milliseconds(5))
        }
        let identifiers = try String(contentsOf: marker, encoding: .utf8)
            .split(separator: " ").compactMap { Int32($0) }
        XCTAssertEqual(identifiers.count, 2)
        let parent = try XCTUnwrap(identifiers.first)
        let child = try XCTUnwrap(identifiers.last)
        XCTAssertEqual(getpgid(child), parent)
        defer {
            if getpgid(child) == parent {
                let status = kill(child, SIGKILL)
                XCTAssertTrue(status == 0 || errno == ESRCH)
            }
        }
        let canceled = clock.now
        task.cancel()
        do {
            _ = try await task.value
            XCTFail("Cancellation must propagate")
        } catch is CancellationError {
        }
        let reapDeadline = canceled.advanced(by: .milliseconds(500))
        while kill(child, 0) == 0, clock.now < reapDeadline {
            try await Task.sleep(for: .milliseconds(5))
        }
        XCTAssertEqual(kill(child, 0), -1)
        XCTAssertEqual(errno, ESRCH)
        XCTAssertLessThan(canceled.duration(to: clock.now), .milliseconds(500))
    }
}
