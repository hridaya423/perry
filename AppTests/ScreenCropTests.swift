import AppKit
import XCTest
@testable import Perry

final class ScreenCropTests: XCTestCase {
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
}
