import XCTest
@testable import Perry

@MainActor
final class WakeWordRetryTests: XCTestCase {
    private struct StartFailure: LocalizedError {
        var errorDescription: String? { "mic busy" }
    }

    func testStoppingCancelsPendingRetries() async {
        var attempts = 0
        let listener = WakeWordListener(onWake: { _ in })
        listener.retryDelays = [0.05, 0.05, 0.05]
        listener.beginListening = {
            attempts += 1
            throw StartFailure()
        }

        listener.start()
        listener.stop()
        try? await Task.sleep(for: .milliseconds(300))

        XCTAssertEqual(attempts, 1)
    }
}
