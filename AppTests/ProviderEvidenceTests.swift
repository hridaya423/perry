import AppKit
import Foundation
import ImageIO
import PerryBrain
import XCTest
@testable import Perry

final class ProviderEvidenceTests: XCTestCase {
    private func image(width: Int, height: Int, type: NSBitmapImageRep.FileType = .png) throws -> Data {
        let bitmap = try XCTUnwrap(NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: width, pixelsHigh: height, bitsPerSample: 8, samplesPerPixel: 4,
            hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0
        ))
        return try XCTUnwrap(bitmap.representation(using: type, properties: [:]))
    }

    private func size(_ data: Data) throws -> CGSize {
        let source = try XCTUnwrap(CGImageSourceCreateWithData(data as CFData, nil))
        let properties = try XCTUnwrap(CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any])
        return CGSize(
            width: try XCTUnwrap(properties[kCGImagePropertyPixelWidth] as? Int),
            height: try XCTUnwrap(properties[kCGImagePropertyPixelHeight] as? Int)
        )
    }

    func testZoomCropsTheSourceCaptureSoSmallTextKeepsItsDetail() throws {
        let source = try image(width: 3136, height: 2000)
        let fitted = ModelImage.fitting(source, mimeType: "image/png")
        XCTAssertEqual(fitted.size, CGSize(width: 1568, height: 1000))

        let crop = try XCTUnwrap(ScreenCrop.modelJPEG(source, rect: CGRect(x: 100, y: 100, width: 200, height: 150)))
        XCTAssertEqual(try size(crop), CGSize(width: 400, height: 300), "the crop keeps source pixels instead of the fitted 200 by 150")

        let fromFitted = try XCTUnwrap(ScreenCrop.modelJPEG(fitted.data, rect: CGRect(x: 100, y: 100, width: 200, height: 150), fittedSize: fitted.size))
        XCTAssertEqual(try size(fromFitted), CGSize(width: 200, height: 150))

        let whole = try XCTUnwrap(ScreenCrop.modelJPEG(source, rect: CGRect(x: 0, y: 0, width: 1568, height: 1000)))
        XCTAssertEqual(max(try size(whole).width, try size(whole).height), 1568, "a large crop is still sent at the model's size limit")
    }

    func testAnImageThatAlreadyFitsPassesThroughUnchanged() throws {
        let small = try image(width: 800, height: 500)
        let result = ModelImage.fitting(small, mimeType: "image/png")
        XCTAssertEqual(result.data, small)
        XCTAssertEqual(result.mimeType, "image/png")
        XCTAssertEqual(result.size, CGSize(width: 800, height: 500))
        XCTAssertEqual(result.sourceWidth, 800)
    }

    func testControlListSendsOnlyDifferencesForTheSameWindow() throws {
        let rows = (0..<80).map { "- button \"Item \($0)\" at \($0 * 20)" }
        let previous = rows.joined(separator: "\n")
        var next = rows
        next[40] = "- button \"Item 40 (selected)\" at 800"
        let current = next.joined(separator: "\n")

        let delta = try XCTUnwrap(LiveToolRoute.OutlineDelta(previous: previous, current: current, fresh: true))
        XCTAssertEqual(delta.unchanged, 79)
        XCTAssertEqual(delta.changed, "- button \"Item 40 (selected)\" at 800")
        XCTAssertEqual(delta.removed, "- button \"Item 40\" at 800")

        XCTAssertNil(LiveToolRoute.OutlineDelta(previous: previous, current: current, fresh: false), "a changed window sends the whole list")
        XCTAssertNil(LiveToolRoute.OutlineDelta(previous: nil, current: current, fresh: true))
        XCTAssertNil(LiveToolRoute.OutlineDelta(previous: "- button \"Other\"", current: current, fresh: true), "a mostly different list is sent whole")
        XCTAssertNil(LiveToolRoute.OutlineDelta(previous: "- a\n- b", current: "- a\n- c", fresh: true), "short lists are not worth abbreviating")
    }

    func testOutcomeNeverCallsAnUnconfirmedSendAConfirmedOne() throws {
        func turn(_ outcome: ScreenLiveOutcome, unconfirmed: Bool, receipts: [ScreenLiveReceipt], completed: Int, attempted: Int) -> ScreenLiveTurn {
            ScreenLiveTurn(
                outcome: outcome, requested: 3, attempted: attempted, completed: completed, receipts: receipts,
                sentUnconfirmed: unconfirmed, messages: [], next: nil, durationMilliseconds: nil, timeline: nil
            )
        }
        let confirmed = LiveToolRoute.outcomeSummary(
            turn(.completed, unconfirmed: false, receipts: [], completed: 3, attempted: 3), next: nil, presented: true
        )
        XCTAssertEqual(confirmed["status"], .string("confirmed"))
        XCTAssertEqual(confirmed["confirmed"], .bool(true))
        XCTAssertEqual(confirmed["steps"]?["remaining"], .number(0))

        let receipt = ScreenLiveReceipt(index: 1, action: "click", status: .sentUnconfirmed, detail: "")
        let unconfirmed = LiveToolRoute.outcomeSummary(
            turn(.completed, unconfirmed: true, receipts: [receipt], completed: 3, attempted: 3), next: nil, presented: false
        )
        XCTAssertEqual(unconfirmed["status"], .string("sentUnconfirmed"))
        XCTAssertEqual(unconfirmed["confirmed"], .bool(false))
        XCTAssertEqual(unconfirmed["uncertain"], .bool(true))
        XCTAssertEqual(unconfirmed["retrySafe"], .bool(false))
        XCTAssertEqual(unconfirmed["unconfirmedSteps"], .array([.number(1)]))

        let stopped = LiveToolRoute.outcomeSummary(
            turn(.stoppedBeforeNext, unconfirmed: false, receipts: [], completed: 1, attempted: 1), next: nil, presented: true
        )
        XCTAssertEqual(stopped["confirmed"], .bool(false))
        XCTAssertEqual(stopped["steps"]?["remaining"], .number(2))
    }
}
