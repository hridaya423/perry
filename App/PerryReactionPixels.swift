import Accelerate
import CoreGraphics
import Foundation

enum PerryPixelPatterns {
    /// Exactly one connected region of near-`color` pixels with area in `minArea...maxArea` (pixels) whose centroid
    /// lies on a matching pixel. More than one qualifying region yields `unique: false`. Scans the frame (or `mask`,
    /// in window points) at stride 2. Invalid limits never match. With `standsOut`, `color` is the background and the
    /// region is whatever isn't it.
    static func uniqueBlob(
        color: (r: Int, g: Int, b: Int), tolerance: Int, minArea: Int, maxArea: Int, mask: CGRect? = nil, standsOut: Bool = false
    ) -> PerryPixelMatcher {
        let channels = [color.r, color.g, color.b]
        guard channels.allSatisfy({ (0...255).contains($0) }), tolerance >= 0, minArea >= 1, maxArea >= minArea,
              mask.map({ !$0.isNull && $0.minX.isFinite && $0.maxX.isFinite && $0.minY.isFinite && $0.maxY.isFinite }) ?? true
        else { return { _ in nil } }
        let scanner = BlobScanner(color: color, tolerance: tolerance, minArea: minArea, maxArea: maxArea, mask: mask, standsOut: standsOut)
        return { scanner.scan($0) }
    }
}

private extension PerryReactionFrame {
    var hasValidGeometry: Bool {
        pixelWidth > 0 && pixelHeight > 0 && bytesPerRow >= pixelWidth * 4 && scale.isFinite && scale > 0
    }

    /// Readable bytes cover every pixel the geometry promises.
    func isCovered(by p: UnsafeBufferPointer<UInt8>) -> Bool {
        p.baseAddress != nil && p.count >= (pixelHeight - 1) * bytesPerRow + pixelWidth * 4
    }

    /// Pixel span of `lo..<hi` points, clamped to `0..<limit`. Nil when empty or not finite.
    func pixelSpan(_ lo: Double, _ hi: Double, limit: Int) -> Range<Int>? {
        guard lo.isFinite, hi.isFinite else { return nil }
        let a = min(max((lo * scale).rounded(.down), 0), Double(limit))
        let b = min(max((hi * scale).rounded(.up), 0), Double(limit))
        return b > a ? Int(a)..<Int(b) : nil
    }
}

private struct RunSet {
    struct Run { var x0: Int32; var x1: Int32; var y: Int32; var parent: Int32 }

    var runs: [Run]
    private var previousStart = 0, previousEnd = 0, currentStart = 0

    init(reusing runs: [Run]) { self.runs = runs }

    mutating func beginRow() { currentStart = runs.count }

    mutating func endRow() { (previousStart, previousEnd) = (currentStart, runs.count) }

    /// Adds a run and joins it to every overlapping run of the previous row.
    mutating func add(x0: Int, x1: Int, y: Int) {
        let index = runs.count
        runs.append(Run(x0: Int32(x0), x1: Int32(x1), y: Int32(y), parent: Int32(index)))
        var k = previousStart
        while k < previousEnd {
            if runs[k].x0 <= Int32(x1) && runs[k].x1 >= Int32(x0) {
                let a = find(index), b = find(k)
                if a != b { runs[a].parent = Int32(b) }
            }
            k += 1
        }
    }

    mutating func find(_ index: Int) -> Int {
        var i = index
        while Int(runs[i].parent) != i {
            runs[i].parent = runs[Int(runs[i].parent)].parent
            i = Int(runs[i].parent)
        }
        return i
    }
}

/// Hit mask by vImage: per-channel table lookups map in-tolerance bytes to 255, then a matrix multiply (sum - 510,
/// saturated) keeps 255 only where blue, green and red all hit, or 765 - sum only where one doesn't. Every other source row is read, so the mask holds
/// exactly the rows the stride-2 scan samples.
private final class BlobScanner: @unchecked Sendable {
    struct Scratch { var runs: [RunSet.Run] = []; var mapped: [UInt8] = []; var hits: [UInt8] = []; var empty: [UInt8] = [] }

    let color: (r: Int, g: Int, b: Int)
    let tolerance: Int, minArea: Int, maxArea: Int
    let mask: CGRect?
    let standsOut: Bool
    private let tables: (b: [UInt8], g: [UInt8], r: [UInt8], a: [UInt8])
    private let lock = NSLock()
    private var spare = Scratch()

    init(color: (r: Int, g: Int, b: Int), tolerance: Int, minArea: Int, maxArea: Int, mask: CGRect?, standsOut: Bool) {
        self.color = color
        self.tolerance = tolerance
        self.minArea = minArea
        self.maxArea = maxArea
        self.mask = mask
        self.standsOut = standsOut
        func table(_ c: Int) -> [UInt8] { (0..<256).map { abs($0 - c) <= tolerance ? 255 : 0 } }
        tables = (table(color.b), table(color.g), table(color.r), [UInt8](repeating: 255, count: 256))
    }

    /// Concurrent calls each get their own scratch; only the spare is shared, under the lock.
    func scan(_ frame: PerryReactionFrame) -> PerryReactionDecision? {
        var scratch = lock.withLock { () -> Scratch in
            defer { spare = Scratch() }
            return spare
        }
        defer {
            scratch.runs.removeAll(keepingCapacity: true)
            lock.withLock { spare = scratch }
        }
        return scan(frame, scratch: &scratch)
    }

    private func scan(_ frame: PerryReactionFrame, scratch: inout Scratch) -> PerryReactionDecision? {
        guard frame.hasValidGeometry else { return nil }
        let step = 2
        var xs = 0..<frame.pixelWidth, ys = 0..<frame.pixelHeight
        if let mask {
            guard let mx = frame.pixelSpan(mask.minX, mask.maxX, limit: frame.pixelWidth),
                  let my = frame.pixelSpan(mask.minY, mask.maxY, limit: frame.pixelHeight) else { return nil }
            xs = mx
            ys = my
        }
        let xStart = (xs.lowerBound + step - 1) / step * step
        let yStart = (ys.lowerBound + step - 1) / step * step
        let xEnd = xs.upperBound, yEnd = ys.upperBound
        guard xStart < xEnd, yStart < yEnd else { return nil }
        let width = xEnd - xStart, rows = (yEnd - yStart + step - 1) / step
        let hitStride = (width + 7) & ~7
        if scratch.mapped.count != width * 4 * rows { scratch.mapped = [UInt8](repeating: 0, count: width * 4 * rows) }
        if scratch.hits.count != hitStride * rows { scratch.hits = [UInt8](repeating: 0, count: hitStride * rows) }
        var set = RunSet(reusing: scratch.runs)
        defer { scratch.runs = set.runs }

        return frame.withBGRA { p -> PerryReactionDecision? in
            guard frame.isCovered(by: p), let base = p.baseAddress else { return nil }
            let matched = scratch.mapped.withUnsafeMutableBytes { mapped in
                scratch.hits.withUnsafeMutableBytes { hits -> Bool in
                    var src = vImage_Buffer(
                        data: UnsafeMutableRawPointer(mutating: base + yStart * frame.bytesPerRow + xStart * 4),
                        height: vImagePixelCount(rows), width: vImagePixelCount(width), rowBytes: frame.bytesPerRow * step)
                    var mid = vImage_Buffer(
                        data: mapped.baseAddress, height: vImagePixelCount(rows), width: vImagePixelCount(width), rowBytes: width * 4)
                    var out = vImage_Buffer(
                        data: hits.baseAddress, height: vImagePixelCount(rows), width: vImagePixelCount(width), rowBytes: hitStride)
                    let sum: [Int16] = standsOut ? [-1, -1, -1, 0] : [1, 1, 1, 0]
                    // Memory order is B, G, R, A; vImage's ARGB8888 entry points read the four bytes in memory order.
                    return vImageTableLookUp_ARGB8888(&src, &mid, tables.b, tables.g, tables.r, tables.a, vImage_Flags(kvImageNoFlags)) == kvImageNoError
                        && vImageMatrixMultiply_ARGB8888ToPlanar8(&mid, &out, sum, 1, nil, standsOut ? 765 : -510, vImage_Flags(kvImageNoFlags)) == kvImageNoError
                }
            }
            guard matched else { return nil }
            if scratch.empty.count != hitStride { scratch.empty = [UInt8](repeating: 0, count: hitStride) }
            let empty = scratch.empty
            scratch.hits.withUnsafeBufferPointer { hits in
                var y = yStart
                while y < yEnd {
                    set.beginRow()
                    var runStart = -1, runEnd = -1
                    let row = hits.baseAddress! + (y - yStart) / step * hitStride
                    if memcmp(row, empty, hitStride) == 0 {
                        set.endRow()
                        y &+= step
                        continue
                    }
                    let words = UnsafeRawPointer(row).assumingMemoryBound(to: UInt64.self)
                    var block = 0
                    while block < width {
                        if words[block >> 3] == 0 {
                            if runStart >= 0 {
                                set.add(x0: runStart, x1: runEnd, y: y)
                                runStart = -1
                            }
                            repeat { block &+= 8 } while block < width && words[block >> 3] == 0
                            continue
                        }
                        var i = block
                        let end = min(block + 8, width)
                        while i < end {
                            if row[i] == 255 {
                                if runStart < 0 { runStart = xStart + i }
                                runEnd = xStart + i
                            } else if runStart >= 0 {
                                set.add(x0: runStart, x1: runEnd, y: y)
                                runStart = -1
                            }
                            i &+= step
                        }
                        block &+= 8
                    }
                    if runStart >= 0 { set.add(x0: runStart, x1: runEnd, y: y) }
                    set.endRow()
                    y += step
                }
            }
            guard !set.runs.isEmpty else { return nil }

            struct Region { var first = 0; var area = 0; var sx = 0.0; var sy = 0.0 }
            var regions: [Int: Region] = [:]
            for index in set.runs.indices {
                let root = set.find(index), run = set.runs[index]
                let area = (Int(run.x1 - run.x0) / step + 1) * step * step
                var r = regions[root] ?? Region(first: index)
                r.area += area
                r.sx += (Double(run.x0 + run.x1) / 2 + Double(step) / 2) * Double(area)
                r.sy += (Double(run.y) + Double(step) / 2) * Double(area)
                regions[root] = r
            }
            let candidates = regions.values.filter { $0.area >= minArea && $0.area <= maxArea }
            guard let chosen = candidates.min(by: { $0.first < $1.first }) else { return nil }
            let cx = chosen.sx / Double(chosen.area), cy = chosen.sy / Double(chosen.area)
            let unique = candidates.count == 1
            if unique {
                let px = min(max(Int(cx), 0), frame.pixelWidth - 1), py = min(max(Int(cy), 0), frame.pixelHeight - 1)
                let i = py * frame.bytesPerRow + px * 4
                let isColor = abs(Int(p[i + 2]) - color.r) <= tolerance && abs(Int(p[i + 1]) - color.g) <= tolerance && abs(Int(p[i]) - color.b) <= tolerance
                guard isColor != standsOut else { return nil }
            }
            return PerryReactionDecision(point: CGPoint(x: cx / frame.scale, y: cy / frame.scale), unique: unique)
        }
    }
}
