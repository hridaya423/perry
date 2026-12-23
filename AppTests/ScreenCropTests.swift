import AppKit
import XCTest
@testable import Perry

final class ScreenCropTests: XCTestCase {
    func testModelFrameIsNeverLargerThanTheOriginalAndReportsActualPortraitSize() throws {
        let data = try fixturePNG(width: 601, height: 999)
        let full = ModelImage.fitting(data, mimeType: "image/png")
        XCTAssertLessThanOrEqual(full.data.count, data.count)
        XCTAssertEqual(full.size, CGSize(width: 601, height: 999))
        XCTAssertEqual(full.mimeType, full.data == data ? "image/png" : "image/jpeg")
        let fit = ModelImage.fitting(data, mimeType: "image/png", maxWidth: 300)
        let decoded = try XCTUnwrap(NSBitmapImageRep(data: fit.data))
        XCTAssertEqual(fit.sourceWidth, 601)
        XCTAssertEqual(fit.size, CGSize(width: decoded.pixelsWide, height: decoded.pixelsHigh))
        XCTAssertEqual(fit.size.width, 300, accuracy: 1)
        XCTAssertEqual(fit.mimeType, "image/jpeg")
    }

    private func fixturePNG(width: Int, height: Int) throws -> Data {
        let rep = NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: width, pixelsHigh: height,
            bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
            colorSpaceName: .deviceRGB, bytesPerRow: width * 4, bitsPerPixel: 32
        )!
        let ctx = NSGraphicsContext(bitmapImageRep: rep)!
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = ctx
        NSColor.blue.setFill()
        NSRect(x: 0, y: 0, width: width, height: height).fill()
        NSColor.red.setFill()
        NSRect(x: 0, y: 0, width: width / 2, height: height / 2).fill()
        NSGraphicsContext.restoreGraphicsState()
        return try XCTUnwrap(rep.representation(using: .png, properties: [:]))
    }

    func testZoomUsesFittedCoordinatesAndOnlyEncodesTheCrop() throws {
        let source = try fixturePNG(width: 3200, height: 1600)
        let crop = try XCTUnwrap(ScreenCrop.modelJPEG(source, rect: CGRect(x: 10, y: 500, width: 80, height: 64)))
        let rep = try XCTUnwrap(NSBitmapImageRep(data: crop))
        let scale = 3200.0 / 1568
        let pixels = CGRect(x: 10 * scale, y: 500 * scale, width: 80 * scale, height: 64 * scale).integral
        XCTAssertEqual(rep.pixelsWide, Int(pixels.width))
        XCTAssertEqual(rep.pixelsHigh, Int(pixels.height))
        let color = try XCTUnwrap(rep.colorAt(x: rep.pixelsWide / 2, y: rep.pixelsHigh / 2)?.usingColorSpace(.deviceRGB))
        XCTAssertGreaterThan(color.redComponent, 0.8)
        XCTAssertLessThan(color.greenComponent, 0.2)
    }

    func testCropScalesWindowPointsToCapturePixels() throws {
        let png = try fixturePNG(width: 400, height: 200)
        let cropped = try XCTUnwrap(
            ScreenCrop.jpeg(png, rectInWindowPoints: CGRect(x: 0, y: 0, width: 100, height: 50),
                            windowSizePoints: CGSize(width: 200, height: 100))
        )
        let rep = try XCTUnwrap(NSBitmapImageRep(data: cropped))
        XCTAssertEqual(rep.pixelsWide, 200)
        XCTAssertEqual(rep.pixelsHigh, 100)
    }

    func testCropWithoutWindowSizeFallsBackToRawPixels() throws {
        let png = try fixturePNG(width: 400, height: 200)
        let cropped = try XCTUnwrap(
            ScreenCrop.jpeg(png, rectInWindowPoints: CGRect(x: 10, y: 10, width: 50, height: 40),
                            windowSizePoints: .zero)
        )
        let rep = try XCTUnwrap(NSBitmapImageRep(data: cropped))
        XCTAssertEqual(rep.pixelsWide, 50)
        XCTAssertEqual(rep.pixelsHigh, 40)
    }

    func testDegenerateAndOutsideCropsReturnNil() throws {
        let png = try fixturePNG(width: 100, height: 100)
        XCTAssertNil(ScreenCrop.jpeg(png, rectInWindowPoints: CGRect(x: 0, y: 0, width: 0, height: 10),
                                     windowSizePoints: CGSize(width: 100, height: 100)))
        XCTAssertNil(ScreenCrop.jpeg(Data("not an image".utf8), rectInWindowPoints: CGRect(x: 0, y: 0, width: 10, height: 10),
                                     windowSizePoints: CGSize(width: 100, height: 100)))
    }
}
