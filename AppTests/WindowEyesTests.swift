import AppKit
import CoreGraphics
import PerryBrain
import PerryOverlay
import XCTest
@testable import Perry

final class WindowEyesTests: XCTestCase {
    private func word(_ text: String, x: CGFloat, width: CGFloat = 40, y: CGFloat = 10) -> WindowEyes.SeenText {
        .init(text: text, box: CGRect(x: x, y: y, width: width, height: 14))
    }

    private struct Scripted: ModelProvider {
        let id = ProviderID(rawValue: "scripted"), displayName = "Scripted", capabilities: ModelCapabilities = [.streaming]
        let answers: @Sendable (_ prompt: String) -> (String, Duration)
        func warm() async {}
        func stream(_ request: ModelRequest) -> AsyncThrowingStream<ModelEvent, Error> {
            guard case .user(let parts) = request.messages.first, case .text(let prompt) = parts.last else { return .init { $0.finish() } }
            let (text, wait) = answers(prompt)
            return AsyncThrowingStream { continuation in
                Task {
                    try? await Task.sleep(for: wait)
                    continuation.yield(.textDelta(text))
                    continuation.finish()
                }
            }
        }
    }

    private let size = CGSize(width: 1000, height: 1000)

    private func blank() throws -> CGImage {
        let context = try XCTUnwrap(CGContext(data: nil, width: 1000, height: 1000, bitsPerComponent: 8, bytesPerRow: 0,
                                              space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue))
        return try XCTUnwrap(context.makeImage())
    }

    private func find(strict: String, point: String, closeUp: String) async throws -> WindowEyes.Found? {
        let image = try blank()
        return await WindowEyes.find("the memory tab", in: image, size: size, provider: Scripted { prompt in
            prompt.contains("zoomed-in") ? (closeUp, .milliseconds(10)) : prompt.hasPrefix("You are clicking") ? (strict, .milliseconds(5)) : (point, .milliseconds(20))
        })
    }

    func testTextMustMatchOnceAndBeHarmless() {
        XCTAssertEqual(WindowEyes.named("go to the memory tab", in: [word("CPU", x: 0), word("Memory", x: 90)])?.text, "Memory")
        XCTAssertNil(WindowEyes.named("go to the memory tab", in: [word("Memory", x: 0), word("Memory", x: 90)]))
        XCTAssertNil(WindowEyes.named("go to the memory tab", in: [word("Memory Used", x: 0)]))
        XCTAssertNil(WindowEyes.named("click delete", in: [word("Delete", x: 0)]))
        XCTAssertEqual(WindowEyes.named("click ok", in: [word("OK", x: 0), word("Export finished", x: 90)])?.text, "OK")
        XCTAssertNil(WindowEyes.named("click ok", in: [word("OK", x: 0), word("This will erase the disk", x: 90)]))
    }

    func testOneMisreadLetterStillMatchesButADigitNeverDoes() {
        XCTAssertEqual(WindowEyes.named("sculpting", in: [word("Sculptina", x: 0), word("Modeling", x: 90)])?.text, "Sculptina")
        XCTAssertNil(WindowEyes.named("sculpting", in: [word("Sculptina", x: 0), word("Sculptinq", x: 90)]))
        XCTAssertNil(WindowEyes.named("column 2", in: [word("Column 1", x: 0)]))
        XCTAssertNil(WindowEyes.named("import", in: [word("Export", x: 0)]))
    }

    func testCloseUpsInDifferentPlacesAreRefused() async throws {
        let refused = try await find(strict: "sorry", point: "[[500,500]]", closeUp: #"{"x": 500, "y": 500}"#)
        XCTAssertNil(refused, "one close-up alone")
    }

    func testAPointOnRiskyWordsIsRefused() {
        let text = [word("Delete account", x: 480, width: 60, y: 490)]
        XCTAssertFalse(WindowEyes.isSafe(.init(point: CGPoint(x: 500, y: 500), name: nil, how: "agreed"), in: text, size: size))
        XCTAssertFalse(WindowEyes.isSafe(.init(point: CGPoint(x: 100, y: 100), name: "Trash can", how: "agreed"), in: text, size: size))
        XCTAssertFalse(WindowEyes.isSafe(.init(point: CGPoint(x: 1000, y: 100), name: nil, how: "agreed"), in: text, size: size))
        XCTAssertTrue(WindowEyes.isSafe(.init(point: CGPoint(x: 100, y: 100), name: "Memory tab", how: "agreed"), in: text, size: size))
    }

    func testLocalMatchKeepsThePictureOnTheMac() async throws {
        let words = [word("Memory", x: 50)]
        let text = Task { words }
        _ = await text.value
        let found = await WindowEyes.search("click Memory", in: try blank(), text: text, size: size, provider: Scripted { _ in
            XCTFail("Sent a window picture for a label the Mac already found")
            return ("none", .zero)
        })
        XCTAssertEqual(found?.point, CGPoint(x: 70, y: 17))
    }
}
