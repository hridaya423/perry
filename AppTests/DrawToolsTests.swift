import AppKit
import PerryBrain
import PerryGuide
import PerryOverlay
import XCTest
@testable import Perry

@MainActor
final class DrawToolsTests: XCTestCase {
    func testMarksAtPointsLandWhereTheScreenshotShowsThem() async throws {
        let overlay = PerryCursorState()
        let observations = AgentObservationStore()
        let context = ToolContext(surface: .agent, runID: UUID())
        observations.store(AgentObservationStore.Snapshot(
            index: ElementIndex(elements: []), window: nil, screenshotData: nil,
            windowBoundsAX: CGRect(x: 100, y: 200, width: 400, height: 300),
            imageSize: CGSize(width: 800, height: 600)
        ), runID: context.runID)
        let tools = DrawTools(overlayState: overlay, observations: observations).executors
        func run(_ name: String, _ arguments: [String: JSONValue]) async throws {
            let tool = try XCTUnwrap(tools.first { $0.spec.name == name })
            _ = try await tool.run(ToolCall(id: name, name: name, arguments: .object(arguments)), context: context)
        }
        let primaryMaxY = NSScreen.screens.first?.frame.maxY ?? 0

        try await run("ring", ["x": .number(200), "y": .number(100)])
        let ring = try XCTUnwrap(overlay.visualGuidanceOverlays.last).geometry
        let rect = try XCTUnwrap(ring["rect"] as? [String: Double])
        XCTAssertEqual(rect["x"]! + rect["width"]! / 2, 200, accuracy: 0.5)
        XCTAssertEqual(rect["y"]! + rect["height"]! / 2, primaryMaxY - 250, accuracy: 0.5)

        try await run("path", ["points": .array([
            .object(["x": .number(0), "y": .number(0)]),
            .object(["x": .number(800), "y": .number(600)]),
        ])])
        let stroke = try XCTUnwrap(overlay.visualGuidanceOverlays.last?.geometry["points"] as? [[String: Double]])
        XCTAssertEqual(stroke.map { $0["x"] }, [100, 500])
        XCTAssertEqual(stroke.map { $0["y"] }, [primaryMaxY - 200, primaryMaxY - 500])
    }

    func testRetinaFramePreparationLatency() throws {
        guard ProcessInfo.processInfo.environment["PERRY_FRAME_BENCH"] == "1" else {
            throw XCTSkip("Opt in with TEST_RUNNER_PERRY_FRAME_BENCH=1")
        }
        let rep = try XCTUnwrap(NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: 2880, pixelsHigh: 1800, bitsPerSample: 8, samplesPerPixel: 3,
            hasAlpha: false, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0
        ))
        let bytes = try XCTUnwrap(rep.bitmapData)
        for row in 0..<rep.pixelsHigh {
            memset(bytes + row * rep.bytesPerRow, Int32(row % 256), rep.bytesPerRow)
        }
        let jpeg = try XCTUnwrap(rep.representation(using: .jpeg, properties: [:]))
        measure {
            let fitted = ModelImage.fitting(jpeg, mimeType: "image/jpeg", maxWidth: 1440)
            XCTAssertEqual(fitted.size, CGSize(width: 1440, height: 900))
        }
    }

    func testARetinaWindowShotReachesTheModelAtOnePixelPerPoint() throws {
        let rep = try XCTUnwrap(NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: 800, pixelsHigh: 600, bitsPerSample: 8, samplesPerPixel: 4,
            hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0
        ))
        let png = try XCTUnwrap(rep.representation(using: .png, properties: [:]))
        let fitted = ModelImage.fitting(png, mimeType: "image/png", maxWidth: 400)
        XCTAssertEqual(fitted.size, CGSize(width: 400, height: 300))
        XCTAssertEqual(NSImage(data: fitted.data)?.representations.first?.pixelsWide, 400)
    }
}

private extension PerryGuidanceOverlay {
    var geometry: [String: Any] {
        (try? JSONSerialization.jsonObject(with: JSONEncoder().encode(self))) as? [String: Any] ?? [:]
    }
}
