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

    func testBlobFindsSolidSquareAtItsCenter() throws {
        let frame = try makeFrame(width: 100, height: 80) { fill(&$0, x: 20, y: 10, w: 40, h: 40) }
        let matcher = PerryPixelPatterns.uniqueBlob(color: magenta, tolerance: 10, minArea: 200, maxArea: 5_000)
        let decision = try XCTUnwrap(matcher(frame))
        XCTAssertTrue(decision.unique)
        XCTAssertEqual(decision.point.x, 40, accuracy: 1)
        XCTAssertEqual(decision.point.y, 30, accuracy: 1)
    }

    func testBlobTouchingRightEdgeOfOddWidthFrameIsFlushed() throws {
        let frame = try makeFrame(width: 101, height: 81) { fill(&$0, x: 61, y: 10, w: 40, h: 40) }
        let matcher = PerryPixelPatterns.uniqueBlob(color: magenta, tolerance: 10, minArea: 200, maxArea: 5_000)
        let decision = try XCTUnwrap(matcher(frame))
        XCTAssertTrue(decision.unique)
        XCTAssertEqual(decision.point.x, 81, accuracy: 2)
    }

    func testMaskStartingOnOddPixelExcludesColumnsOutsideIt() throws {
        let frame = try makeFrame(width: 100, height: 80) { fill(&$0, x: 28, y: 0, w: 3, h: 60) }
        let masked = PerryPixelPatterns.uniqueBlob(
            color: magenta, tolerance: 10, minArea: 1, maxArea: 10_000, mask: CGRect(x: 31, y: 0, width: 69, height: 80))
        XCTAssertNil(masked(frame))
        let open = PerryPixelPatterns.uniqueBlob(
            color: magenta, tolerance: 10, minArea: 1, maxArea: 10_000, mask: CGRect(x: 28, y: 0, width: 72, height: 80))
        XCTAssertNotNil(open(frame))
    }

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

    func testBlobWhoseCentroidIsOffTargetIsRejected() throws {
        let frame = try makeFrame(width: 120, height: 120) {
            fill(&$0, x: 20, y: 20, w: 80, h: 80)
            fill(&$0, x: 30, y: 30, w: 60, h: 60, gray)
        }
        let matcher = PerryPixelPatterns.uniqueBlob(color: magenta, tolerance: 10, minArea: 200, maxArea: 20_000)
        XCTAssertNil(matcher(frame))
    }

    func testTwoQualifyingBlobsAreNotUnique() throws {
        let frame = try makeFrame(width: 160, height: 80) {
            fill(&$0, x: 10, y: 10, w: 30, h: 30)
            fill(&$0, x: 100, y: 10, w: 30, h: 30)
        }
        let matcher = PerryPixelPatterns.uniqueBlob(color: magenta, tolerance: 10, minArea: 200, maxArea: 5_000)
        XCTAssertEqual(try XCTUnwrap(matcher(frame)).unique, false)
    }

    func testBlobSelectionIsDeterministic() throws {
        let frame = try makeFrame(width: 160, height: 80) {
            fill(&$0, x: 10, y: 10, w: 30, h: 30)
            fill(&$0, x: 100, y: 10, w: 30, h: 30)
        }
        let matcher = PerryPixelPatterns.uniqueBlob(color: magenta, tolerance: 10, minArea: 200, maxArea: 5_000)
        let points = try (0..<20).map { _ in try XCTUnwrap(matcher(frame)).point.x }
        XCTAssertEqual(Set(points).count, 1)
    }

    func testBlobNeedsEveryChannelWithinToleranceAndIgnoresAlphaOnly() throws {
        let frame = try makeFrame(width: 100, height: 80) {
            fill(&$0, x: 20, y: 10, w: 40, h: 40, (255, 120, 255))
            fill(&$0, x: 70, y: 10, w: 20, h: 20, (255, 0, 100))
        }
        let strict = PerryPixelPatterns.uniqueBlob(color: magenta, tolerance: 10, minArea: 1, maxArea: 10_000)
        XCTAssertNil(strict(frame))
        let loose = PerryPixelPatterns.uniqueBlob(color: magenta, tolerance: 130, minArea: 1000, maxArea: 10_000)
        XCTAssertEqual(try XCTUnwrap(loose(frame)).unique, true)
    }

    func testBlobOutsideAreaLimitsIsIgnored() throws {
        let frame = try makeFrame(width: 100, height: 80) { fill(&$0, x: 20, y: 10, w: 40, h: 40) }
        XCTAssertNil(PerryPixelPatterns.uniqueBlob(color: magenta, tolerance: 10, minArea: 5_000, maxArea: 9_000)(frame))
        XCTAssertNil(PerryPixelPatterns.uniqueBlob(color: magenta, tolerance: 10, minArea: 1, maxArea: 100)(frame))
    }

    func testInvalidBlobLimitsNeverMatch() throws {
        let frame = try makeFrame(width: 100, height: 80) { fill(&$0, x: 20, y: 10, w: 40, h: 40) }
        let matchers = [
            PerryPixelPatterns.uniqueBlob(color: magenta, tolerance: -1, minArea: 1, maxArea: 5_000),
            PerryPixelPatterns.uniqueBlob(color: magenta, tolerance: 10, minArea: 0, maxArea: 5_000),
            PerryPixelPatterns.uniqueBlob(color: magenta, tolerance: 10, minArea: 500, maxArea: 100),
            PerryPixelPatterns.uniqueBlob(color: (300, 0, 255), tolerance: 10, minArea: 1, maxArea: 5_000),
        ]
        for matcher in matchers { XCTAssertNil(matcher(frame)) }
    }

    func testSharedBlobMatcherIsRaceFreeAcrossThreads() throws {
        let matcher = PerryPixelPatterns.uniqueBlob(color: magenta, tolerance: 10, minArea: 200, maxArea: 5_000)
        let frames = try (0..<8).map { n in
            try makeFrame(width: 200, height: 100) { fill(&$0, x: 10 + n * 20, y: 20, w: 20, h: 20) }
        }
        let failures = NSLock()
        nonisolated(unsafe) var bad = 0
        DispatchQueue.concurrentPerform(iterations: 400) { n in
            let index = n % frames.count
            let decision = matcher(frames[index])
            let expected = Double(10 + index * 20 + 10)
            if decision?.unique != true || abs((decision?.point.x ?? -1) - expected) > 1 {
                failures.withLock { bad += 1 }
            }
        }
        XCTAssertEqual(bad, 0)
    }

    func testContentRectMustFillTheWindowInPixelsOrPoints() {
        let window = CGSize(width: 400, height: 300)
        let pixels = (width: 800, height: 600)
        XCTAssertTrue(PerryReactionSession.contentFills(.zero, pixels: pixels, window: window))
        XCTAssertTrue(PerryReactionSession.contentFills(CGRect(x: 0, y: 0, width: 800, height: 600), pixels: pixels, window: window))
        XCTAssertTrue(PerryReactionSession.contentFills(CGRect(x: 0, y: 0, width: 400, height: 300), pixels: pixels, window: window))
        XCTAssertTrue(PerryReactionSession.contentFills(CGRect(x: 0.5, y: 0, width: 799, height: 600), pixels: pixels, window: window))
        XCTAssertFalse(PerryReactionSession.contentFills(CGRect(x: 0, y: 0, width: 640, height: 600), pixels: pixels, window: window))
        XCTAssertFalse(PerryReactionSession.contentFills(CGRect(x: 40, y: 0, width: 760, height: 600), pixels: pixels, window: window))
        XCTAssertFalse(PerryReactionSession.contentFills(CGRect(x: 0, y: 0, width: CGFloat.nan, height: 600), pixels: pixels, window: window))
    }
}
