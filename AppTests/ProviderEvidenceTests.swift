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
}
