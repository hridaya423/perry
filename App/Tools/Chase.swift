import CoreGraphics
import Foundation
import os
import PerryBrain

/// Clicks one thing again wherever it turns up next, faster than a model could look. The model says what to click once, with a place in
/// its picture, and Perry knows it again by its color and size.
struct Chase: Sendable {
    /// Nothing to click for this long means the thing is gone for good.
    static let patience: Duration = .seconds(2)
    static let maxClicks = 2000

    let color: (r: Int, g: Int, b: Int)
    /// In pixels of a full-size picture.
    let area: Int
    static let tolerance = 28

    var match: PerryPixelMatcher {
        PerryPixelPatterns.uniqueBlob(color: color, tolerance: Self.tolerance, minArea: max(area * 6 / 10, 40), maxArea: max(area * 16 / 10, 80))
    }

    /// The patch of one color under a point. Nil when it is a speck, or so large that it must be the background.
    init?(at point: CGPoint, in image: CGImage) {
        let width = image.width, height = image.height
        guard let pixels = Self.bgra(image) else { return nil }
        func color(_ x: Int, _ y: Int) -> (r: Int, g: Int, b: Int) {
            let index = (y * width + x) * 4
            return (Int(pixels[index + 2]), Int(pixels[index + 1]), Int(pixels[index]))
        }
        let x = Int(point.x), y = Int(point.y)
        guard (0..<width).contains(x), (0..<height).contains(y) else { return nil }
        let seed = color(x, y), limit = width * height / 20
        var seen = Set([y * width + x]), open = [y * width + x]
        while let index = open.popLast() {
            guard seen.count <= limit else { return nil }
            let (x, y) = (index % width, index / width)
            for (x, y) in [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)] where (0..<width).contains(x) && (0..<height).contains(y) {
                let next = y * width + x
                guard !seen.contains(next) else { continue }
                let other = color(x, y)
                guard abs(other.r - seed.r) <= Self.tolerance, abs(other.g - seed.g) <= Self.tolerance, abs(other.b - seed.b) <= Self.tolerance else { continue }
                seen.insert(next)
                open.append(next)
            }
        }
        guard seen.count >= 64 else { return nil }
        (self.color, area) = (seed, seen.count)
    }

    private static func bgra(_ image: CGImage) -> [UInt8]? {
        var bytes = [UInt8](repeating: 0, count: image.width * image.height * 4)
        let isDrawn = bytes.withUnsafeMutableBytes { buffer in
            guard let context = CGContext(data: buffer.baseAddress, width: image.width, height: image.height, bitsPerComponent: 8, bytesPerRow: image.width * 4,
                                          space: image.colorSpace ?? CGColorSpaceCreateDeviceRGB(),
                                          bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue) else { return false }
            context.draw(image, in: CGRect(x: 0, y: 0, width: image.width, height: image.height))
            return true
        }
        return isDrawn ? bytes : nil
    }

    /// How many clicks went in, and why there were no more if there were fewer than asked for.
    func run(in window: ScreenWindowTarget, times: Int, context: ToolContext, onHit: @escaping @Sendable (CGPoint) -> Void) async throws -> (hits: Int, reason: String?) {
        let runID = context.runID
        // Pause and Stop are asked about from outside the reflex, and it stops by itself when the last yes is too old.
        let allowed = OSAllocatedUnfairLock(initialState: ContinuousClock.now)
        try await context.checkContinuation()
        let tookOver = OSAllocatedUnfairLock(initialState: false)
        let session = try await PerryReactionEngine().arm(PerryReactionPlan(
            runID: runID, window: PerryReactionWindow(processID: window.processID, windowID: CGWindowID(truncatingIfNeeded: window.windowID)), match: match,
            policy: PerryReactionPolicy(maxActions: times, expiresAfter: .seconds(max(60, times)), effectDeadline: .seconds(1), mindsOtherApps: false),
            consent: {
                if VerifiedAXSession.userIsPressing { tookOver.withLock { $0 = true } }
                return allowed.withLock { $0.duration(to: .now) } < .milliseconds(150) && !tookOver.withLock { $0 }
            }
        ), inert: true)
        let hits = OSAllocatedUnfairLock(initialState: (count: 0, last: ContinuousClock.now))
        let events = Task {
            for await event in session.events {
                guard case .hit(let hit) = event else { continue }
                let isFirst = hits.withLock { hits in
                    defer { hits = (hits.count + 1, .now) }
                    return hits.count == 0
                }
                PerfMark.write(isFirst ? "chase.first" : "chase.hit", runID: runID)
                onHit(CGPoint(x: window.x + hit.point.x, y: window.y + hit.point.y))
            }
        }
        var isGone = false
        do {
            allowed.withLock { $0 = .now }
            session.enable()
            while !session.isEnded {
                try await context.checkContinuation()
                allowed.withLock { $0 = .now }
                if hits.withLock({ $0.last.duration(to: .now) }) > Self.patience { isGone = true; break }
                try await Task.sleep(for: .milliseconds(10))
            }
        } catch {
            session.revoke(.userStop)
            _ = await session.finish()
            await events.value
            throw error
        }
        let report = await session.finish()
        await events.value
        let count = report.hits.count
        PerfMark.write("chase.end.\(report.endReason).\(report.refusals)", runID: runID)
        if report.endReason == .refused(.covered), let cover = session.coverDiagnostics.last { PerfMark.write("chase.\(cover)", runID: runID) }
        guard count < times else { return (count, nil) }
        let reason = switch report.endReason {
        case _ where isGone: "Then it was gone."
        case .refused(.unresolved): "Then it stayed where it was after a click."
        case .refused(.geometryChanged), .refused(.windowGone): "Then its window moved or closed."
        case .refused(.covered): "Then something covered it."
        case _ where tookOver.withLock({ $0 }): "Then the user used the mouse, so it stopped."
        default: "Then it stopped."
        }
        return (count, reason)
    }
}
