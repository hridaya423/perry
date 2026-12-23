import XCTest
@testable import Perry

@MainActor
final class GrantMonitorTests: XCTestCase {
    func testCapturePanesGrantedOnlyInAFreshProcessNeedARelaunch() {
        let cases: [(PrivacyPane, Bool, Bool, GrantMonitor.Status)] = [
            (.screenRecording, false, false, .notGranted),
            (.screenRecording, true, false, .needsRelaunch),
            (.screenRecording, true, true, .granted),
            (.inputMonitoring, true, false, .needsRelaunch),
            (.accessibility, false, false, .notGranted),
            (.accessibility, true, true, .granted),
            (.accessibility, false, true, .granted),
        ]
        for (pane, fresh, inProcess, expected) in cases {
            XCTAssertEqual(GrantMonitor.status(for: pane, grantedInFreshProbe: fresh, grantedInProcess: inProcess), expected, "\(pane) \(fresh) \(inProcess)")
        }
    }

    func testTheRealAppAnswersTheProbeAndExitsWithoutStartingItsUI() throws {
        let executable = try XCTUnwrap(Bundle.main.executableURL)
        XCTAssertEqual(executable.lastPathComponent, "Perry")
        let process = Process()
        let output = Pipe()
        process.executableURL = executable
        process.arguments = ["--check-permission", "screenRecording"]
        process.standardOutput = output
        let started = Date()
        try process.run()
        let data = output.fileHandleForReading.readDataToEndOfFile()
        process.waitUntilExit()
        XCTAssertEqual(process.terminationStatus, 0)
        XCTAssertLessThan(Date().timeIntervalSince(started), 5)
        let reply = try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Bool])
        XCTAssertNotNil(reply["granted"])
    }
}
