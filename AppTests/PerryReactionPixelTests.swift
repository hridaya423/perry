import CoreVideo
import XCTest
@testable import Perry

private typealias RGB = (r: Int, g: Int, b: Int)

private let magenta: RGB = (255, 0, 255)
private let gray: RGB = (30, 30, 30)

private func makeFrame(
    width: Int, height: Int, scale: Double = 1, paint: (inout [[RGB]]) -> Void
) throws -> PerryReactionFrame {
    var pixels = [[RGB]](repeating: [RGB](repeating: gray, count: width), count: height)
    paint(&pixels)
    var buffer: CVPixelBuffer?
    let attributes = [kCVPixelBufferBytesPerRowAlignmentKey: 64] as CFDictionary
    XCTAssertEqual(CVPixelBufferCreate(nil, width, height, kCVPixelFormatType_32BGRA, attributes, &buffer), kCVReturnSuccess)
    let pb = try XCTUnwrap(buffer)
    CVPixelBufferLockBaseAddress(pb, [])
    let base = CVPixelBufferGetBaseAddress(pb)!.assumingMemoryBound(to: UInt8.self)
    let stride = CVPixelBufferGetBytesPerRow(pb)
    for y in 0..<height {
        for x in 0..<width {
            let c = pixels[y][x]
            let i = y * stride + x * 4
            base[i] = UInt8(c.b); base[i + 1] = UInt8(c.g); base[i + 2] = UInt8(c.r); base[i + 3] = 255
        }
    }
    CVPixelBufferUnlockBaseAddress(pb, [])
    return PerryReactionFrame(
        buffer: pb, sequence: 1, displayTimeNs: nil, receivedNs: 0, scale: scale,
        contentRect: CGRect(x: 0, y: 0, width: Double(width) / scale, height: Double(height) / scale), dirtyRects: nil)
}

private func fill(_ p: inout [[RGB]], x: Int, y: Int, w: Int, h: Int, _ c: RGB = magenta) {
    for yy in y..<y + h { for xx in x..<x + w { p[yy][xx] = c } }
}

final class PerryReactionPixelTests: XCTestCase {
    func testWindowLevelAloneNeverIdentifiesADockOrNotificationOverlay() {
        let dock = Int(CGWindowLevelForKey(.dockWindow))
        for level in [dock, dock + 1, dock + 2] {
            XCTAssertFalse(PerryReactionSession.isSignedShell(processID: getpid(), layer: level))
        }
    }

    // MARK: Template

    // MARK: Blob

    func testMaskOutsideFrameOrNonFiniteNeverMatchesOrTraps() throws {
        let frame = try makeFrame(width: 100, height: 80) { fill(&$0, x: 20, y: 10, w: 40, h: 40) }
        let masks = [
            CGRect(x: 500, y: 500, width: 50, height: 50), CGRect(x: -500, y: -500, width: 50, height: 50),
            CGRect(x: 0, y: 0, width: 0, height: 0), .null, CGRect(x: CGFloat.nan, y: 0, width: 10, height: 10),
        ]
        for mask in masks {
            let matcher = PerryPixelPatterns.uniqueBlob(color: magenta, tolerance: 10, minArea: 1, maxArea: 10_000, mask: mask)
            XCTAssertNil(matcher(frame), "\(mask)")
        }
    }

    func testTwoQualifyingBlobsAreNotUnique() throws {
        let frame = try makeFrame(width: 160, height: 80) {
            fill(&$0, x: 10, y: 10, w: 30, h: 30)
            fill(&$0, x: 100, y: 10, w: 30, h: 30)
        }
        let matcher = PerryPixelPatterns.uniqueBlob(color: magenta, tolerance: 10, minArea: 200, maxArea: 5_000)
        XCTAssertEqual(try XCTUnwrap(matcher(frame)).unique, false)
    }

    func testATargetWithRingsIsFollowedAsOneThing() throws {
        let blue: RGB = (43, 135, 209), light: RGB = (149, 195, 232), white: RGB = (255, 255, 255)
        func target(_ p: inout [[RGB]], x: Int, y: Int) {
            fill(&p, x: 0, y: 0, w: 640, h: 400, blue)
            for (inset, color) in [(0, light), (12, white), (18, light), (30, white), (36, light)] {
                fill(&p, x: x + inset, y: y + inset, w: 90 - inset * 2, h: 90 - inset * 2, color)
            }
        }
        let first = try makeFrame(width: 640, height: 400) { target(&$0, x: 100, y: 100) }
        let image = try XCTUnwrap(first.withBGRA { pixels in
            CGContext(data: UnsafeMutableRawPointer(mutating: pixels.baseAddress), width: 640, height: 400, bitsPerComponent: 8, bytesPerRow: first.bytesPerRow,
                      space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)?.makeImage()
        })
        let chase = try XCTUnwrap(Chase(at: CGPoint(x: 145, y: 145), in: image))
        let next = try makeFrame(width: 640, height: 400) { target(&$0, x: 400, y: 220) }
        let hit = try XCTUnwrap(chase.match(in: CGSize(width: 640, height: 400))(next))
        XCTAssertTrue(hit.unique)
        XCTAssertTrue(CGRect(x: 420, y: 240, width: 50, height: 50).contains(hit.point), "\(hit.point)")
    }
}
