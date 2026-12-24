import CoreGraphics
import Foundation
import os
import PerryBrain

/// Clicks one thing again wherever it turns up next, faster than a model could look. The model says what to click once, with a place in
/// its picture, and Perry knows it again by how it stands out from the background, or else by its own color, and by its size.
struct Chase: Sendable {
    /// Nothing to click for this long means the thing is gone for good.
    static let patience: Duration = .seconds(2)
    static let maxClicks = 2000
    static let tolerance = 28

    /// The background when `standsOut`, else the thing's own.
    let color: (r: Int, g: Int, b: Int)
    let standsOut: Bool
    /// In pixels of a full-size picture.
    let area: Int
    /// As far as the background reaches, in parts of the picture.
    let field: CGRect

    func match(in size: CGSize) -> PerryPixelMatcher {
        PerryPixelPatterns.uniqueBlob(
            color: color, tolerance: Self.tolerance, minArea: max(area * 6 / 10, 40), maxArea: max(area * 16 / 10, 80),
            mask: CGRect(x: field.minX * size.width, y: field.minY * size.height, width: field.width * size.width, height: field.height * size.height), standsOut: standsOut
        )
    }

    /// The thing under a point. Nil when it is a speck, or so large that it must be the background.
    init?(at point: CGPoint, in image: CGImage) {
        let width = image.width, height = image.height, x = Int(point.x), y = Int(point.y)
        guard (0..<width).contains(x), (0..<height).contains(y), let pixels = Self.bgra(image) else { return nil }
        typealias Color = (r: Int, g: Int, b: Int)
        func color(_ index: Int) -> Color { (Int(pixels[index * 4 + 2]), Int(pixels[index * 4 + 1]), Int(pixels[index * 4])) }
        func isLike(_ one: Color, _ other: Color) -> Bool {
            abs(one.r - other.r) <= Self.tolerance && abs(one.g - other.g) <= Self.tolerance && abs(one.b - other.b) <= Self.tolerance
        }
        /// Everything joined to a place that passes, one pixel in `step` each way. Nil past the limit.
        func patch(from start: (x: Int, y: Int), step: Int = 1, limit: Int, where passes: (Color) -> Bool) -> (count: Int, box: CGRect, touchesEdge: Bool)? {
            let across = width / step, down = height / step
            var seen = [Bool](repeating: false, count: across * down), open = [(start.y / step) * across + start.x / step]
            guard open[0] < seen.count else { return nil }
            seen[open[0]] = true
            var count = 0, low = (x: across, y: down), high = (x: 0, y: 0)
            while let index = open.popLast() {
                count += 1
                guard count <= limit else { return nil }
                let (x, y) = (index % across, index / across)
                (low, high) = ((min(low.x, x), min(low.y, y)), (max(high.x, x), max(high.y, y)))
                for (x, y) in [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)] where (0..<across).contains(x) && (0..<down).contains(y) {
                    let next = y * across + x
                    guard !seen[next], passes(color(y * step * width + x * step)) else { continue }
                    seen[next] = true
                    open.append(next)
                }
            }
            return (count, CGRect(x: low.x * step, y: low.y * step, width: (high.x - low.x + 1) * step, height: (high.y - low.y + 1) * step),
                    low.x == 0 || low.y == 0 || high.x == across - 1 || high.y == down - 1)
        }
        let seed = color(y * width + x), limit = width * height / 20
        // What the thing lies on is the color there is most of around it, and a target with rings has several of its own.
        var tally: [Int: (count: Int, index: Int)] = [:]
        let reach = min(width, height) / 5
        for row in stride(from: max(0, y - reach), to: min(height, y + reach), by: 4) {
            for column in stride(from: max(0, x - reach), to: min(width, x + reach), by: 4) {
                let index = row * width + column, (r, g, b) = color(index)
                tally[(r >> 4) << 8 | (g >> 4) << 4 | b >> 4, default: (0, index)].count += 1
            }
        }
        for (_, index) in tally.values.sorted(by: { ($0.count, $1.index) > ($1.count, $0.index) }).prefix(3) {
            let background = color(index)
            guard !isLike(seed, background), let thing = patch(from: (x, y), limit: limit, where: { !isLike($0, background) }), !thing.touchesEdge, thing.count >= 64,
                  let field = patch(from: (index % width, index / width), step: 4, limit: .max, where: { isLike($0, background) })?.box, field.contains(thing.box) else { continue }
            (self.color, standsOut, area) = (background, true, thing.count)
            self.field = CGRect(x: field.minX / CGFloat(width), y: field.minY / CGFloat(height), width: field.width / CGFloat(width), height: field.height / CGFloat(height))
            return
        }
        guard let thing = patch(from: (x, y), limit: limit, where: { isLike($0, seed) }), thing.count >= 64 else { return nil }
        (self.color, standsOut, area, field) = (seed, false, thing.count, CGRect(x: 0, y: 0, width: 1, height: 1))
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
            runID: runID, window: PerryReactionWindow(processID: window.processID, windowID: CGWindowID(truncatingIfNeeded: window.windowID)), match: match(in: window.frame.size),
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
