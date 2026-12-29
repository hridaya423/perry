import Accelerate
import AppKit
import os
import PerryBrain
import Vision

/// Finds one thing in a window that accessibility can't describe, by looking at the window, and presses it.
/// Text is read on this Mac first. A picture leaves the Mac only through the provider the user turned on for it.
enum WindowEyes {
    struct SeenText: Equatable, Sendable {
        let text: String
        /// In window points from the top left.
        let box: CGRect
    }

    struct Found: Equatable, Sendable {
        let point: CGPoint
        let name: String?
        let how: String
    }

    enum Look: Equatable, Sendable {
        case at(CGPoint)
        case absent
        case failed
    }

    static let lookEdge = 1366
    static let readEdge = 1700
    static let agreement: CGFloat = 8
    /// A picture of someone's window is not kept around for longer than one request needs.
    static let glimpseLife: Duration = .seconds(30)
    static let lookLimit: Duration = .milliseconds(2600)

    // MARK: Reading text on this Mac

    /// Small print is read far better from half a window at a time, so a wide window is read in two overlapping bands.
    static func readText(_ image: CGImage, size: CGSize, isQuick: Bool = false) -> [SeenText] {
        reading(image, size: size, isQuick: isQuick).text
    }

    /// Only the last two overlapping regions of one authorized window are retained. A
    /// downscaled difference or a missing dirty-rect notification cannot prove equality.
    final class Bands: Sendable {
        fileprivate struct Snapshot: Sendable {
            let image: CGImage
            let size: CGSize
            let careful: Bool
            let text: [[SeenText]?]

            func unchanged(in next: CGImage, size: CGSize, careful: Bool) -> [[SeenText]?] {
                let none: [[SeenText]?] = [nil, nil]
                guard self.size == size, self.careful == careful, image.width == next.width, image.height == next.height,
                      image.bitmapInfo == next.bitmapInfo, image.bytesPerRow == next.bytesPerRow,
                      isBlueFirst(image) != nil, isBlueFirst(next) != nil,
                      image.decode == nil, next.decode == nil, let a = image.colorSpace, let b = next.colorSpace, CFEqual(a, b),
                      let left = image.dataProvider?.data, let right = next.dataProvider?.data,
                      let old = CFDataGetBytePtr(left), let new = CFDataGetBytePtr(right) else { return none }
                let row = image.bytesPerRow, count = row * image.height
                guard CFDataGetLength(left) == count, CFDataGetLength(right) == count else { return none }
                // Keep the seam and the image resampler's neighbouring rows in both comparisons.
                let span = min(image.height, Int(ceil(0.56 * Double(image.height))) + 8) * row
                return [memcmp(old, new, span) == 0 ? text[0] : nil,
                        memcmp(old + (count - span), new + (count - span), span) == 0 ? text[1] : nil]
            }
        }

        fileprivate let last = OSAllocatedUnfairLock<Snapshot?>(initialState: nil)
    }

    static func reading(_ image: CGImage, size: CGSize, isQuick: Bool = false, reusing cache: Bands? = nil) -> (text: [SeenText], complete: Bool) {
        guard image.width > lookEdge, !isQuick else {
            let text = readBand(image, 0...1, size: size, isQuick: isQuick)
            return (text ?? [], text != nil)
        }
        let bands = [0.44...1.0, 0.0...0.56]
        let careful = isCareful
        let previous = cache?.last.withLock { $0 }
        let reused = previous?.unchanged(in: image, size: size, careful: careful) ?? [nil, nil]
        nonisolated(unsafe) var read = reused
        let lock = NSLock()
        let missing = bands.indices.filter { reused[$0] == nil }
        DispatchQueue.concurrentPerform(iterations: missing.count) { offset in
            let index = missing[offset]
            let text = readBand(image, bands[index], size: size, isQuick: false)
            lock.withLock { read[index] = text }
        }
        if careful == isCareful, !Task.isCancelled {
            let next = Bands.Snapshot(image: image, size: size, careful: careful, text: read)
            cache?.last.withLock { $0 = next }
        }
        let text = joined(read[0] ?? [], endingAt: size.height * (1 - bands[0].lowerBound), read[1] ?? [], startingAt: size.height * (1 - bands[1].upperBound))
        return (text, read[0] != nil && read[1] != nil)
    }

    /// A line that a band's edge cuts through is read as other letters, so the band that has all of it is believed.
    static func joined(_ upper: [SeenText], endingAt end: CGFloat, _ lower: [SeenText], startingAt start: CGFloat) -> [SeenText] {
        func isCut(_ seen: SeenText, _ isUpper: Bool) -> Bool { isUpper ? seen.box.maxY > end - 2 : seen.box.minY < start + 2 }
        var all = upper.filter { !isCut($0, true) }
        for seen in lower.filter({ !isCut($0, false) }) where !all.contains(where: { $0.box.contains(CGPoint(x: seen.box.midX, y: seen.box.midY)) }) { all.append(seen) }
        for seen in upper.filter({ isCut($0, true) }) + lower.filter({ isCut($0, false) }) where !all.contains(where: { $0.box.intersects(seen.box) }) { all.append(seen) }
        return all
    }

    /// macOS builds the careful reader for each app the first time, in half a minute and some gigabytes of disk. Without that room it
    /// fails, and stays broken until the app is opened again, so nothing waits for it until `prewarm` has seen it work. The quick one
    /// reads clear print in a few milliseconds.
    private static let carefulReaderWorks = OSAllocatedUnfairLock(initialState: false)
    private static let roomForReader = 3_500_000_000
    static var isCareful: Bool { carefulReaderWorks.withLock { $0 } }

    /// The quick reader muddles letters under about 20 pixels tall, which is all small print is on an ordinary display.
    private static func enlarged(_ image: CGImage) -> CGImage {
        let scale = min(3, 3200 / Double(max(image.width, 1)))
        let width = Int(Double(image.width) * scale), height = Int(Double(image.height) * scale)
        guard scale > 1.1, let context = CGContext(data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0,
                                                   space: CGColorSpaceCreateDeviceGray(), bitmapInfo: CGImageAlphaInfo.none.rawValue) else { return image }
        context.interpolationQuality = .high
        context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
        return context.makeImage() ?? image
    }

    private static func reader(isQuick: Bool) -> VNRecognizeTextRequest {
        let request = VNRecognizeTextRequest()
        request.recognitionLevel = isQuick ? .fast : .accurate
        request.usesLanguageCorrection = false
        request.recognitionLanguages = ["en-US"]
        return request
    }

    private static func readBand(_ image: CGImage, _ band: ClosedRange<Double>, size: CGSize, isQuick: Bool) -> [SeenText]? {
        let isQuick = isQuick || !carefulReaderWorks.withLock { $0 }
        let request = reader(isQuick: isQuick)
        let tall = band.upperBound - band.lowerBound
        request.regionOfInterest = CGRect(x: 0, y: band.lowerBound, width: 1, height: tall)
        do { try VNImageRequestHandler(cgImage: isQuick ? enlarged(image) : image).perform([request]) } catch {
            guard !isQuick else { return nil }
            carefulReaderWorks.withLock { $0 = false }
            return readBand(image, band, size: size, isQuick: true)
        }
        let ink = Ink(image)
        let across = size.width / Double(image.width), down = size.height / Double(image.height)
        return (request.results ?? []).flatMap { line -> [SeenText] in
            guard let best = line.topCandidates(1).first, best.confidence >= 0.3 else { return [] }
            let box = CGRect(
                x: line.boundingBox.minX * Double(image.width), y: (1 - band.lowerBound - line.boundingBox.maxY * tall) * Double(image.height),
                width: line.boundingBox.width * Double(image.width), height: line.boundingBox.height * tall * Double(image.height)
            )
            let words = best.string.split(separator: " ").map(String.init)
            let runs = words.count > 1 ? ink?.runs(in: box) ?? [] : []
            return zip(split(words, into: runs.map(\.length)), runs.isEmpty ? [box] : runs.map { run in
                CGRect(x: run.start, y: box.minY, width: run.length, height: box.height)
            }).map { text, box in
                SeenText(text: text, box: CGRect(x: box.minX * across, y: box.minY * down, width: box.width * across, height: box.height * down))
            }
        }
    }

    /// Neighbouring labels in a toolbar come back as one line, with word positions guessed from the letter count.
    /// Shares the words out between the stretches of ink so that each stretch gets about as many letters as it has room for.
    static func split(_ words: [String], into widths: [Double]) -> [String] {
        guard widths.count > 1, widths.count <= words.count else { return [words.joined(separator: " ")] }
        let perLetter = widths.reduce(0, +) / Double(words.joined().count)
        let sizes = words.map { Double($0.count) * perLetter }
        var best = [[(cost: Double, from: Int)]](repeating: .init(repeating: (.infinity, 0), count: words.count + 1), count: widths.count + 1)
        best[0][0] = (0, 0)
        for run in 1...widths.count {
            for end in run...words.count {
                for start in (run - 1)..<end {
                    let miss = sizes[start..<end].reduce(0, +) - widths[run - 1]
                    let cost = best[run - 1][start].cost + miss * miss
                    if cost < best[run][end].cost { best[run][end] = (cost, start) }
                }
            }
        }
        var parts: [String] = [], end = words.count
        for run in stride(from: widths.count, through: 1, by: -1) {
            let start = best[run][end].from
            parts.insert(words[start..<end].joined(separator: " "), at: 0)
            end = start
        }
        return parts
    }

    /// Finds the blank gaps between labels that share a line.
    struct Ink {
        let width: Int, height: Int
        let grey: [UInt8]

        init(width: Int, height: Int, grey: [UInt8]) {
            (self.width, self.height, self.grey) = (width, height, grey)
        }

        init?(_ image: CGImage) {
            (width, height) = (image.width, image.height)
            guard let grey = WindowEyes.grey(image, width: image.width, height: image.height) else { return nil }
            self.grey = grey
        }

        /// Stretches of ink with more than a word space between them. A column is blank when its pixels barely differ.
        func runs(in box: CGRect) -> [(start: Double, length: Double)] {
            let area = box.intersection(CGRect(x: 0, y: 0, width: width, height: height)).integral
            guard area.width > 1, area.height > 1 else { return [] }
            let gap = Int((0.7 * box.height).rounded(.up))
            let x0 = Int(area.minX), x1 = min(width, Int(area.maxX)), y0 = Int(area.minY), y1 = min(height, Int(area.maxY))
            var found: [(Int, Int)] = []
            grey.withUnsafeBufferPointer { grey in
                let columns = x1 - x0
                var low = [UInt8](repeating: 0, count: columns), high = [UInt8](repeating: 0, count: columns)
                low.withUnsafeMutableBufferPointer { low in
                    high.withUnsafeMutableBufferPointer { high in
                        guard let low = low.baseAddress, let high = high.baseAddress else { return }
                        let first = grey.baseAddress! + y0 * width + x0
                        for column in 0..<columns { (low[column], high[column]) = (first[column], first[column]) }
                        for y in (y0 + 1)..<y1 {
                            let row = grey.baseAddress! + y * width + x0
                            for column in 0..<columns {
                                let value = row[column]
                                if value < low[column] { low[column] = value }
                                if value > high[column] { high[column] = value }
                            }
                        }
                    }
                }
                for column in 0..<columns where high[column] - low[column] > 32 {
                    let x = x0 + column
                    if let last = found.last, x - last.1 <= gap { found[found.count - 1].1 = x } else { found.append((x, x)) }
                }
            }
            return found.map { (Double($0.0), Double($0.1 - $0.0 + 1)) }
        }
    }

    static func grey(_ image: CGImage, width: Int, height: Int) -> [UInt8]? {
        guard width > 0, height > 0 else { return nil }
        if let isBlueFirst = isBlueFirst(image), let data = image.dataProvider?.data, CFDataGetLength(data) >= image.bytesPerRow * image.height, let bytes = CFDataGetBytePtr(data) {
            return grey(bytes, from: (image.width, image.height, image.bytesPerRow), isBlueFirst: isBlueFirst, width: width, height: height)
        }
        guard let context = CGContext(data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(),
                                      bitmapInfo: CGImageAlphaInfo.noneSkipFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue) else { return nil }
        context.interpolationQuality = .medium
        context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
        guard let bytes = context.data else { return nil }
        return grey(bytes, from: (width, height, context.bytesPerRow), isBlueFirst: true, width: width, height: height)
    }

    /// Every picture goes through here, so that two of them only differ where the window does. Drawing one into a grey context takes 25 times as long.
    static func grey(_ bytes: UnsafeRawPointer, from source: (width: Int, height: Int, rowBytes: Int), isBlueFirst: Bool, width: Int, height: Int) -> [UInt8]? {
        let isWhole = source.width == width && source.height == height, weights: [Int16] = isBlueFirst ? [29, 150, 77, 0] : [77, 150, 29, 0]
        func planar(_ width: Int, _ height: Int, _ fill: (inout vImage_Buffer) -> vImage_Error) -> [UInt8]? {
            var error = kvImageNoError
            let plane = [UInt8](unsafeUninitializedCapacity: width * height) { out, count in
                var buffer = vImage_Buffer(data: out.baseAddress, height: vImagePixelCount(height), width: vImagePixelCount(width), rowBytes: width)
                error = fill(&buffer)
                count = width * height
            }
            return error == kvImageNoError ? plane : nil
        }
        var colored = vImage_Buffer(data: UnsafeMutableRawPointer(mutating: bytes), height: vImagePixelCount(source.height), width: vImagePixelCount(source.width), rowBytes: source.rowBytes)
        guard var full = planar(source.width, source.height, { vImageMatrixMultiply_ARGB8888ToPlanar8(&colored, &$0, weights, 256, nil, 0, vImage_Flags(kvImageNoFlags)) }) else { return nil }
        guard !isWhole else { return full }
        return full.withUnsafeMutableBytes { pixels in
            var large = vImage_Buffer(data: pixels.baseAddress, height: vImagePixelCount(source.height), width: vImagePixelCount(source.width), rowBytes: source.width)
            return planar(width, height) { vImageScale_Planar8(&large, &$0, nil, vImage_Flags(kvImageNoFlags)) }
        }
    }

    private static func isBlueFirst(_ image: CGImage) -> Bool? {
        guard image.bitsPerPixel == 32, image.bitsPerComponent == 8 else { return nil }
        switch (image.alphaInfo, image.byteOrderInfo) {
        case (.premultipliedFirst, .order32Little), (.noneSkipFirst, .order32Little): return true
        case (.premultipliedLast, .orderDefault), (.noneSkipLast, .orderDefault), (.premultipliedLast, .order32Big), (.noneSkipLast, .order32Big): return false
        default: return nil
        }
    }

    /// The first text read on a Mac loads Apple's model, which can take most of a minute.
    /// False when the disk has no room for it, which is worth asking again later.
    @discardableResult @concurrent static func prewarm() async -> Bool {
        guard (try? URL.homeDirectory.resourceValues(forKeys: [.volumeAvailableCapacityKey]).volumeAvailableCapacity) ?? .max >= roomForReader else { return false }
        _ = prewarmed
        return true
    }

    private static let prewarmed: Void = {
        guard let context = CGContext(data: nil, width: 240, height: 60, bitsPerComponent: 8, bytesPerRow: 0,
                                      space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue) else { return }
        context.setFillColor(.white)
        context.fill(CGRect(x: 0, y: 0, width: 240, height: 60))
        context.textPosition = CGPoint(x: 20, y: 20)
        CTLineDraw(CTLineCreateWithAttributedString(NSAttributedString(string: "Ready", attributes: [.font: NSFont.systemFont(ofSize: 28)])), context)
        guard let image = context.makeImage() else { return }
        let works = (try? VNImageRequestHandler(cgImage: image).perform([reader(isQuick: false)])) != nil
        carefulReaderWorks.withLock { $0 = works }
    }()

    // MARK: Judging what was seen

    private static let confirmations: Set<String> = [
        "ok", "yes", "continue", "allow", "accept", "agree", "done", "next", "proceed", "apply", "save", "enable", "open", "always allow",
    ]

    /// Text can't tell a button from a warning, so a bare "OK" is left alone whenever anything risky is on screen.
    static func isSafe(_ label: String, among text: [SeenText]) -> Bool {
        guard !PreparedText.isSensitive(label) else { return false }
        return !confirmations.contains(PreparedText.key(label)) || !text.contains { PreparedText.isSensitive($0.text) }
    }

    static func named(_ goal: String, in text: [SeenText]) -> SeenText? {
        guard let index = QuickPick.named(goal, labels: text.map(\.text)) ?? misread(goal, in: text), isSafe(text[index].text, among: text) else { return nil }
        return text[index]
    }

    /// Small print loses a stroke now and then, so "Sculptina" is "Sculpting" when nothing else on screen is closer.
    private static func misread(_ goal: String, in text: [SeenText]) -> Int? {
        let labels = text.map { Array(PreparedText.key($0.text)) }
        for wanted in QuickPick.bareNames(goal).map({ Array(PreparedText.key($0)) }) where wanted.count >= 6 {
            guard !labels.contains(wanted) else { return nil }
            let close = labels.indices.filter { index in
                guard labels[index].count == wanted.count else { return false }
                let wrong = zip(labels[index], wanted).filter { $0 != $1 }
                return wrong.count == 1 && wrong[0].0.isLetter && wrong[0].1.isLetter
            }
            if !close.isEmpty { return close.count == 1 ? close[0] : nil }
        }
        return nil
    }

    /// Whatever the models said, a point resting on risky words is never pressed.
    static func isSafe(_ found: Found, in text: [SeenText], size: CGSize) -> Bool {
        guard CGRect(origin: .zero, size: size).insetBy(dx: 2, dy: 2).contains(found.point) else { return false }
        let under = text.filter { $0.box.insetBy(dx: -8, dy: -8).contains(found.point) }.map(\.text)
        return (under + [found.name].compactMap(\.self)).allSatisfy { isSafe($0, among: text) }
    }

    // MARK: Asking a model

    static func strictPrompt(_ goal: String) -> String {
        """
        You are clicking for a Mac user. The user asked for: "\(goal)".
        If the screenshot shows exactly that item, reply with JSON {"x": X, "y": Y}: its center on a 0-1000 scale of the picture's width and height. \
        If it only shows something similar or related, or nothing like it, reply {"x": null}.
        """
    }

    /// Brings out the model's own way of pointing, which goes wrong in different places than the strict question does.
    static func pointPrompt(_ goal: String) -> String {
        "Point to: \(goal). If it is not in the picture, say none."
    }

    static func closeUpPrompt(_ goal: String) -> String {
        """
        This is a zoomed-in part of a Mac window. Someone wants to click: "\(goal)".
        Look at each icon and label here and pick the one that is exactly that. Reply with JSON {"x": X, "y": Y}: its center on a 0-1000 scale \
        of this picture's width and height, or {"x": null} if none is exactly that.
        """
    }

    /// Reads `{"x": 1, "y": 2}`, a point `[[1,2]]` or a box `[[1,2,3,4]]`, all on a 0-1000 scale.
    static func look(_ reply: String?, size: CGSize) -> Look {
        guard let reply else { return .failed }
        func at(_ x: Double, _ y: Double) -> Look {
            x <= 1000 && y <= 1000 ? .at(CGPoint(x: x / 1000 * size.width, y: y / 1000 * size.height)) : .failed
        }
        if let match = reply.firstMatch(of: #/"x":\s*(\d+(?:\.\d+)?)\s*,\s*"y":\s*(\d+(?:\.\d+)?)/#), let x = Double(match.1), let y = Double(match.2) {
            return at(x, y)
        }
        if let match = reply.firstMatch(of: #/\[\[([\d., ]+)\]/#) {
            let numbers = match.1.split(separator: ",").compactMap { Double($0.trimmingCharacters(in: .whitespaces)) }
            if numbers.count == 2 { return at(numbers[0], numbers[1]) }
            if numbers.count == 4 { return at((numbers[0] + numbers[2]) / 2, (numbers[1] + numbers[3]) / 2) }
        }
        let lowered = reply.lowercased()
        return lowered.contains("null") || lowered.contains("none") ? .absent : .failed
    }

    private enum Step: Sendable {
        case looked(Look)
        case aimed(Look, in: CGRect)
        case outOfTime
    }

    /// Three looks at once, each followed by a close-up of wherever it pointed. A small icon is often mistaken for its neighbour
    /// from afar, even by looks that agree, so only two close-ups that land on the same spot count.
    @concurrent static func find(_ goal: String, in image: CGImage, size: CGSize, provider: any ModelProvider) async -> Found? {
        guard let picture = ModelImage.jpeg(resized(image, longEdge: lookEdge), quality: 0.85) else { return nil }
        return await withTaskGroup(of: Step.self) { group in
            for (tier, prompt) in [(ModelTier.fast, strictPrompt(goal)), (.deep, strictPrompt(goal)), (.fast, pointPrompt(goal))] {
                group.addTask { .looked(look(await ask(provider, tier: tier, picture: picture, prompt: prompt), size: size)) }
            }
            group.addTask {
                try? await Task.sleep(for: lookLimit)
                return .outOfTime
            }
            defer { group.cancelAll() }
            var aims: [CGPoint] = [], looking = 3, aiming = 0
            for await step in group {
                switch step {
                case .looked(let look):
                    looking -= 1
                    PerfMark.mark(look == .absent ? "eyes.look.absent" : look == .failed ? "eyes.look.failed" : "eyes.look.point")
                    if case .at(let point) = look, let (crop, area) = closeUp(image, size: size, at: point) {
                        aiming += 1
                        group.addTask {
                            .aimed(self.look(await ask(provider, tier: .fast, picture: crop, prompt: closeUpPrompt(goal)), size: area.size), in: area)
                        }
                    }
                case .aimed(let look, let area):
                    aiming -= 1
                    PerfMark.mark(look == .absent ? "eyes.aim.absent" : look == .failed ? "eyes.aim.failed" : "eyes.aim.point")
                    if case .at(let inside) = look {
                        let point = CGPoint(x: area.minX + inside.x, y: area.minY + inside.y)
                        if let same = aims.first(where: { abs($0.x - point.x) <= agreement && abs($0.y - point.y) <= agreement }) {
                            return Found(point: CGPoint(x: (same.x + point.x) / 2, y: (same.y + point.y) / 2), name: nil, how: "agreed")
                        }
                        aims.append(point)
                    }
                case .outOfTime:
                    return nil
                }
                if looking + aiming == 0 || aims.isEmpty && looking + aiming < 2 { return nil }
            }
            return nil
        }
    }

    private static func ask(_ provider: any ModelProvider, tier: ModelTier, picture: Data, prompt: String) async -> String? {
        await QuickPick.reply(provider, ModelRequest(
            messages: [.user([.image(data: picture, mimeType: "image/jpeg"), .text(prompt)])],
            tier: tier, maxOutputTokens: 64, minimalReasoning: true
        ))
    }

    static func resized(_ image: CGImage, longEdge: Int) -> CGImage {
        let scale = Double(longEdge) / Double(max(image.width, image.height))
        guard scale < 1 else { return image }
        return draw(image, in: CGSize(width: Double(image.width) * scale, height: Double(image.height) * scale)) ?? image
    }

    private static func draw(_ image: CGImage, in size: CGSize) -> CGImage? {
        guard let context = CGContext(data: nil, width: Int(size.width), height: Int(size.height), bitsPerComponent: 8, bytesPerRow: 0,
                                      space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue) else { return nil }
        context.interpolationQuality = .high
        context.draw(image, in: CGRect(origin: .zero, size: CGSize(width: context.width, height: context.height)))
        return context.makeImage()
    }

    /// Up to 340 points around a spot, enlarged, and which part of the window that is.
    static func closeUp(_ image: CGImage, size: CGSize, at point: CGPoint) -> (picture: Data, area: CGRect)? {
        let side = 340.0, edge = 800.0, scale = Double(image.width) / size.width
        let width = min(side, size.width), height = min(side, size.height)
        let area = CGRect(
            x: min(max(point.x - width / 2, 0), size.width - width), y: min(max(point.y - height / 2, 0), size.height - height), width: width, height: height
        )
        guard let crop = image.cropping(to: CGRect(x: area.minX * scale, y: area.minY * scale, width: width * scale, height: height * scale).integral) else { return nil }
        let grow = edge / Double(max(crop.width, crop.height))
        return draw(crop, in: CGSize(width: Double(crop.width) * grow, height: Double(crop.height) * grow)).flatMap { ModelImage.jpeg($0, quality: 0.88) }.map { ($0, area) }
    }

    // MARK: The whole path

    /// One look at a window: the picture, a small copy to spot later changes with, and the text, which arrives a moment later.
    struct Glimpse: @unchecked Sendable {
        let camera: WindowCamera
        let revision: WindowRevision
        let image: CGImage
        let small: Pixels
        let text: Task<[SeenText], Never>
        /// Set once accessibility has been asked and had nothing to add. True for as long as the window looks exactly the same.
        var nothingToRead: VerifiedAXSession?

        var isUnchanged: Bool {
            get async {
                guard camera.frameRevision != nil, revision.isCurrent, let now = await camera.pixels() else { return false }
                return now.countOfChanges(from: small) == 0 && revision.isCurrent
            }
        }

        func shows(_ window: ScreenWindowTarget) -> Bool {
            let seen = camera.target
            return seen == window
        }
    }

    private struct Memory {
        /// Apps that described nothing the last time they were asked. Forgotten when Perry quits.
        var blind = Set<String>()
        /// Apps that did.
        var sighted = Set<String>()
        var glimpse: Glimpse?
        var reading: (id: UUID, window: ScreenWindowTarget, pieces: Bool, bands: Bands)?
    }

    private static let memory = OSAllocatedUnfairLock(uncheckedState: Memory())

    static func isBlind(_ bundleID: String?) -> Bool { bundleID.map { id in memory.withLockUnchecked { $0.blind.contains(id) } } ?? false }

    static func remember(_ bundleID: String, isBlind: Bool) {
        memory.withLockUnchecked {
            if isBlind { $0.blind.insert(bundleID); $0.sighted.remove(bundleID) } else { $0.blind.remove(bundleID); $0.sighted.insert(bundleID) }
        }
    }

    /// Looks ahead while the user is still talking. Nothing leaves this Mac.
    @concurrent static func prepare(_ hint: ScreenTargetHint) async {
        guard let bundleID = hint.bundleID else { return }
        guard !memory.withLockUnchecked({ $0.sighted.contains(bundleID) }),
              case .controls(let controls, let session, let window, false) = await SharedLook.open(hint, runID: UUID()),
              !Task.isCancelled, !(await session.isPartial), !(await session.isWorking) else { return }
        let blind = QuickPick.isBlind(controls, in: window)
        remember(bundleID, isBlind: blind)
        guard blind, let seen = await glimpse(window), !Task.isCancelled, seen.shows(window) else { return }
        memory.withLockUnchecked { if $0.glimpse?.image === seen.image { $0.glimpse?.nothingToRead = session } }
    }

    @concurrent static func frontGlimpse(_ hint: ScreenTargetHint) async -> Glimpse? {
        guard isBlind(hint.bundleID), let window = VerifiedAXSession.frontTarget(hint) else { return nil }
        return await glimpse(window)
    }

    /// What was prepared while the user talked, if the window is still in front and looks exactly the same.
    @concurrent static func prepared(for hint: ScreenTargetHint) async -> (glimpse: Glimpse, session: VerifiedAXSession)? {
        guard let last = memory.withLockUnchecked({ $0.glimpse }), let session = last.nothingToRead,
              last.camera.target.hint == hint,
              NSWorkspace.shared.frontmostApplication?.processIdentifier == hint.processID,
              VerifiedAXSession.isFrontWindow(pid: last.camera.target.processID, windowID: last.camera.target.windowID),
              await last.isUnchanged else { return nil }
        return (last, session)
    }

    /// The last look is used again if not one pixel of the small copy has changed since.
    @concurrent static func glimpse(_ window: ScreenWindowTarget) async -> Glimpse? {
        let last = memory.withLockUnchecked { $0.glimpse }
        if let last, last.shows(window), await last.isUnchanged { return last }
        guard let camera = try? await WindowCamera.open(window) else { return nil }
        // The press must compare against the very frame that provided the text.
        var revision = WindowRevision(pid: window.processID)
        var shot = await camera.shot()
        if !revision.isCurrent, !Task.isCancelled {
            revision = WindowRevision(pid: window.processID)
            shot = await camera.shot()
        }
        guard let image = shot, let small = Pixels(image), revision.isCurrent, !Task.isCancelled else { return nil }
        let size = CGSize(width: window.width, height: window.height), id = UUID()
        let fresh = memory.withLockUnchecked { state in
            let bands = state.reading.flatMap { $0.window == window && $0.pieces == camera.hasPieces ? $0.bands : nil } ?? Bands()
            let task = Task.detached(priority: .userInitiated) {
                reading(resized(image, longEdge: readEdge), size: size, reusing: bands).text
            }
            let view = Glimpse(camera: camera, revision: revision, image: image, small: small, text: task)
            state.reading = (id, window, camera.hasPieces, bands)
            state.glimpse = view
            return view
        }
        Task.detached {
            try? await Task.sleep(for: glimpseLife)
            memory.withLockUnchecked { state in
                if state.reading?.id == id { state.glimpse = nil; state.reading = nil }
            }
        }
        return fresh
    }

    static func discard(_ glimpse: Glimpse) {
        memory.withLockUnchecked { state in
            if state.glimpse?.image === glimpse.image { state.glimpse = nil; state.reading = nil }
        }
    }

    static func forgetGlimpse() { memory.withLockUnchecked { $0.glimpse = nil } }

    /// `provider` is nil unless the user allowed pictures and the app describes nothing itself.
    @concurrent static func target(_ goal: String, in glimpse: Glimpse, checked: ContinuousClock.Instant, runID: UUID, provider: (any ModelProvider)?) async -> Target? {
        let window = glimpse.camera.target
        PerfMark.mark("eyes.shot", runID: runID)
        guard glimpse.revision.isCurrent, let found = await search(goal, in: glimpse.image, text: glimpse.text, size: CGSize(width: window.width, height: window.height), provider: provider),
              !Task.isCancelled, glimpse.revision.isCurrent else {
            PerfMark.mark("eyes.not_found", runID: runID)
            return nil
        }
        PerfMark.write("eyes.\(found.how)", runID: runID)
        return Target(camera: glimpse.camera, small: glimpse.small, checked: checked, point: found.point, label: String((found.name ?? QuickPick.bareNames(goal)[0]).prefix(60)))
    }

    private struct Sight: Equatable, @unchecked Sendable {
        let goal: String
        let image: CGImage
        static func == (one: Self, other: Self) -> Bool { one.goal == other.goal && one.image === other.image }
    }

    private static let early = EarlyAnswers<Sight, Found?>()

    static func forgetRehearsal() { early.forget() }

    /// Looks while the user is still talking. The answer counts only for the same words about the same picture.
    static func rehearse(_ heard: String, in glimpse: Glimpse, provider: any ModelProvider) async {
        guard named(heard, in: await glimpse.text.value) == nil, !Task.isCancelled else { return }
        let sight = Sight(goal: QuickPick.spokenGoal(heard), image: glimpse.image)
        let size = CGSize(width: glimpse.camera.target.width, height: glimpse.camera.target.height)
        await early.ask(sight) { await find(sight.goal, in: sight.image, size: size, provider: provider) }
    }

    private static func see(_ goal: String, in image: CGImage, size: CGSize, provider: any ModelProvider) async -> Found? {
        let sight = Sight(goal: QuickPick.spokenGoal(goal), image: image)
        if let found = await early.answer(to: sight) {
            PerfMark.mark("eyes.early")
            return found
        }
        return await find(sight.goal, in: image, size: size, provider: provider)
    }

    private static let readLimit: Duration = .milliseconds(800)

    /// The picture stays on this Mac when its text already identifies the target.
    static func search(_ goal: String, in image: CGImage, text: Task<[SeenText], Never>, size: CGSize, provider: (any ModelProvider)?) async -> Found? {
        // Where macOS can't read the picture it takes many seconds to say so, and nothing found by eye is safe to press unread.
        guard let text = await within(readLimit, { await text.value }) else { return nil }
        if let match = named(goal, in: text) {
            return Found(point: CGPoint(x: match.box.midX, y: match.box.midY), name: match.text, how: "named")
        }
        guard let provider, !Task.isCancelled, let found = await see(goal, in: image, size: size, provider: provider),
              isSafe(found, in: text, size: size) else { return nil }
        return found
    }

    // MARK: Pressing

    struct Wheel: Equatable, Sendable {
        let direction: ComputerAction.Direction
        let lines: Int

        var step: (x: Int32, y: Int32) {
            switch direction { case .up: (0, 1); case .down: (0, -1); case .left: (1, 0); case .right: (-1, 0) }
        }
    }

    struct Target: @unchecked Sendable {
        let camera: WindowCamera
        let small: Pixels
        /// When the window last matched `small`.
        let checked: ContinuousClock.Instant
        /// In window points from the top left.
        let point: CGPoint
        let label: String

        var screenPoint: CGPoint { CGPoint(x: camera.target.x + point.x, y: camera.target.y + point.y) }
        var control: VerifiedControl {
            VerifiedControl(id: "seen", role: "AXButton", label: label, value: nil, enabled: true, frame: CGRect(origin: screenPoint, size: .zero))
        }

        /// A spot the model picked from a picture. Nil when the window is no longer the one in the picture, or looks different there.
        @concurrent static func spot(_ point: CGPoint, in window: ScreenWindowTarget, asSeenIn picture: Data?, _ known: Pixels? = nil) async -> Target? {
            guard (0..<window.width).contains(point.x), (0..<window.height).contains(point.y),
                  let camera = try? await WindowCamera.open(window), let now = await camera.pixels() else { return nil }
            if known != nil || picture != nil {
                guard let old = known ?? picture.flatMap({ CGImageSourceCreateWithData($0 as CFData, nil) }).flatMap({ CGImageSourceCreateImageAtIndex($0, 0, nil) }).flatMap(Pixels.init),
                      now.looksSame(as: old, around: point, in: window) else { return nil }
            }
            return Target(camera: camera, small: now, checked: .now, point: point, label: "")
        }

        /// Most clicks that do something show it by then.
        private static let usualReply: Duration = .milliseconds(130)

        /// Presses once, after proving the window still looks the same around the point. Returns once the press visibly does something.
        /// An app that draws itself often needs a moment to notice the pointer first, and what the pointer alone changes proves nothing.
        @concurrent func press(clicks: Int = 1, held: CGEventFlags = [], button: CGMouseButton = .left, wheel: Wheel? = nil, on panelItem: PanelItem? = nil, isLastTry: Bool = false, within limit: Duration = .milliseconds(1500), mayContinue: @Sendable () async throws -> Void, didPress: @Sendable () -> Void) async throws {
            PerfMark.mark("eyes.press.check")
            let window = camera.target
            async let uncovered = Self.isUncovered(screenPoint, in: window)
            var moving = Set<Int>()
            if camera.frameRevision != nil || checked.duration(to: .now) > .milliseconds(120) {
                guard let now = await camera.pixels() else { throw VerifiedAXSession.Failure.windowChanged }
                moving = small.changes(from: now)
                guard isLastTry || !moving.contains(where: { now.isNear($0, point, in: window, within: 16) }) else {
                    PerfMark.mark("eyes.press.moving")
                    throw VerifiedAXSession.Failure.controlChanged
                }
            }
            guard NSWorkspace.shared.frontmostApplication?.processIdentifier == window.processID,
                  VerifiedAXSession.isFrontWindow(pid: window.processID, windowID: window.windowID) else { throw VerifiedAXSession.Failure.notFrontmost }
            let frame = CGRect(x: window.x, y: window.y, width: window.width, height: window.height)
            guard let events = VerifiedAXSession.clickEvents(at: screenPoint, in: window, window: frame, hoverFirst: true, clicks: clicks, held: held, button: button, wheel: wheel) else {
                throw VerifiedAXSession.Failure.unsupported
            }
            PerfMark.mark("eyes.press.hover")
            let hover = camera.frameRevision
            events[0].sendInput(to: window.processID)
            try await camera.waitForDraw(after: hover, within: .milliseconds(18))
            guard let before = await camera.pixels() else { throw VerifiedAXSession.Failure.windowChanged }
            moving.formUnion(small.changes(from: before))
            guard await uncovered else {
                PerfMark.mark("eyes.press.covered")
                throw VerifiedAXSession.Failure.controlChanged
            }
            PerfMark.mark("eyes.press.ready")
            try await mayContinue()
            await VerifiedAXSession.userLetsGo()
            guard !VerifiedAXSession.userIsPressing else { throw VerifiedAXSession.Failure.controlChanged }
            guard !Self.isInBackground(window.processID),
                  VerifiedAXSession.isFrontWindow(pid: window.processID, windowID: window.windowID),
                  WindowCamera.isShareable(window) else { throw VerifiedAXSession.Failure.notFrontmost }
            try await mayContinue()
            try ToolContext.requireDispatch()
            WindowEyes.forgetGlimpse()
            PerfMark.mark("eyes.press.down")
            // Never left held down, even if the task is cancelled here.
            let isPressed = wheel == nil && held.isEmpty && panelItem?.press(clicks: clicks, button: button) == true
            if isPressed { PerfMark.mark("eyes.press.panel") }
            for (index, event) in (isPressed ? [] : events.dropFirst()).enumerated() {
                if index > 0, wheel == nil { try? await Task.sleep(for: .milliseconds(8)) }
                event.sendInput(to: window.processID)
            }
            didPress()
            let start = ContinuousClock.now, deadline = start.advanced(by: limit)
            var isUnsure = false
            while ContinuousClock.now < deadline {
                if !isUnsure, start.duration(to: .now) >= Self.usualReply {
                    isUnsure = true
                    if !camera.hasPieces, FloatingPiece.hangs(over: window) { return }
                }
                let mark = camera.frameRevision
                guard let after = await camera.pixels() else {
                    try Task.checkCancellation()
                    // A press that closes or swaps the window is a visible change too.
                    if !VerifiedAXSession.isFrontWindow(pid: window.processID, windowID: window.windowID) {
                        guard NSWorkspace.shared.frontmostApplication?.processIdentifier == window.processID,
                              !Self.isInBackground(window.processID) else { break }
                        return
                    }
                    try await camera.waitForDraw(after: mark, within: min(deadline - .now, .milliseconds(25)))
                    continue
                }
                let changed = moving.isEmpty ? after.countOfChanges(from: before) : after.changes(from: before).subtracting(moving).count
                // A tooltip can turn up by itself later on, so a late change must be bigger than one.
                let area = Double(changed) / Double(after.bytes.count) * window.width * window.height
                if changed >= 4, start.duration(to: .now) < .milliseconds(400) || area >= 20_000 {
                    // A window also changes when another app takes over, and then the press may have gone astray.
                    guard NSWorkspace.shared.frontmostApplication?.processIdentifier == window.processID,
                          !Self.isInBackground(window.processID) else { break }
                    return
                }
                try await camera.waitForDraw(after: mark, within: min(deadline - .now, .milliseconds(25)))
            }
            throw VerifiedPlanError(reason: .nothingChanged, step: 0, verified: 0, possibleSideEffect: true, detail: nil)
        }

        /// Asks the app itself: NSWorkspace still names the old front app for a moment while another one takes over.
        private static func isInBackground(_ pid: pid_t) -> Bool {
            let app = AXUIElementCreateApplication(pid)
            AXUIElementSetMessagingTimeout(app, 0.05)
            return AXQuery.raw(app, kAXFrontmostAttribute) as? Bool == false
        }

        /// An app's own menus and panels can float above its window without being the front window. The press is addressed to the
        /// window, so what belongs to another app, like Perry's notch or a notification, never gets it.
        @concurrent static func isUncovered(_ point: CGPoint, in window: ScreenWindowTarget) async -> Bool {
            guard let hit = AXQuery.hit(AXUIElementCreateApplication(window.processID), at: point) else { return isOnTop(at: point, window: window) }
            return !["AXMenu", "AXMenuItem"].contains(AXQuery.string(hit, kAXRoleAttribute) ?? "")
        }

        /// What the app calls the control at this place. Web pages answer with the words on a button instead of the button.
        @concurrent static func name(at point: CGPoint, in window: ScreenWindowTarget) async -> String? {
            let app = AXUIElementCreateApplication(window.processID)
            AXUIElementSetMessagingTimeout(app, 0.1)
            guard let hit = AXQuery.hit(app, at: point) else { return nil }
            func name(_ element: AXUIElement) -> String? { [kAXTitleAttribute, kAXDescriptionAttribute].lazy.compactMap { AXQuery.string(element, $0) }.first { !$0.isEmpty } }
            guard AXQuery.string(hit, kAXRoleAttribute) == kAXStaticTextRole else { return name(hit) }
            guard let parent = AXQuery.element(hit, kAXParentAttribute), [kAXButtonRole, "AXLink", kAXMenuItemRole].contains(AXQuery.string(parent, kAXRoleAttribute) ?? "") else { return nil }
            return name(parent) ?? AXQuery.string(hit, kAXValueAttribute)
        }
    }

    /// Whether this is the app's highest window at a point. Asked of macOS itself, for when the app is too busy to say.
    static func isOnTop(at point: CGPoint, window: ScreenWindowTarget) -> Bool {
        let top = WindowList.copy([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)?.first { info in
            guard !EnvironmentProbe.isAdornment(info), info[kCGWindowOwnerPID as String] as? pid_t == window.processID, info[kCGWindowAlpha as String] as? Double ?? 1 > 0,
                  let bounds = (info[kCGWindowBounds as String] as? NSDictionary).flatMap({ CGRect(dictionaryRepresentation: $0) }) else { return false }
            return bounds.contains(point)
        }
        return top?[kCGWindowNumber as String] as? Int64 == window.windowID
    }

    /// Sees whether a command changed how a window looks, for commands that change no name: a colour, a zoom, a style.
    struct Watch {
        let camera: WindowCamera
        let before: Pixels

        @concurrent static func begin(_ window: ScreenWindowTarget, ifReady: Bool = false) async -> Watch? {
            guard let camera = try? await WindowCamera.open(window, ifReady: ifReady), let before = await camera.pixels() else { return nil }
            return Watch(camera: camera, before: before)
        }

        /// More than a cursor blinking or a button lighting up.
        @concurrent func sawChange(within limit: Duration = .milliseconds(300)) async -> Bool {
            let deadline = ContinuousClock.now.advanced(by: limit)
            repeat {
                guard let after = await camera.pixels() else { return false }
                if isChange(to: after) { return true }
                try? await Task.sleep(for: .milliseconds(20))
            } while ContinuousClock.now < deadline && !Task.isCancelled
            return !camera.hasPieces && FloatingPiece.hangs(over: camera.target)
        }

        /// What is dragged can follow the pointer and then jump back, so only what is left once the window has come to rest counts, and only along
        /// the way, since a scroll bar can fade anywhere. A toolbar that floats by a selected shape was there before.
        @concurrent func sawLastingChange(along way: CGRect, besides hadPiece: Bool, within limit: Duration = .milliseconds(300)) async -> Bool {
            let start = ContinuousClock.now
            var last = await camera.pixels(), since = start, hasChanged = false
            while !Task.isCancelled, start.duration(to: .now) < .milliseconds(900) {
                try? await Task.sleep(for: .milliseconds(25))
                guard let now = await camera.pixels() else { return false }
                if last.map({ now.countOfChanges(from: $0) > 0 }) != false { (last, since) = (now, .now) }
                hasChanged = area(ofChangesIn: now, along: way) >= 300
                if since.duration(to: .now) >= .milliseconds(180), hasChanged || start.duration(to: .now) >= limit { break }
            }
            return hasChanged || !hadPiece && !camera.hasPieces && FloatingPiece.hangs(over: camera.target)
        }

        private func area(ofChangesIn now: Pixels, along way: CGRect) -> Double {
            guard now.rows == before.rows, now.rows > 0 else { return .infinity }
            let columns = now.bytes.count / now.rows, target = camera.target
            let (wide, high) = (target.width / Double(columns), target.height / Double(now.rows))
            let near = way.offsetBy(dx: -target.x, dy: -target.y)
            return Double(now.changes(from: before).count { near.contains(CGPoint(x: (Double($0 % columns) + 0.5) * wide, y: (Double($0 / columns) + 0.5) * high)) }) * wide * high
        }

        @concurrent func hasChanged(least area: Double = 600) async -> Bool { await camera.pixels().map { isChange(to: $0, least: area) } ?? false }

        /// Set once the window looks different and has stopped changing. A page that is still loading keeps moving.
        final class Settling: @unchecked Sendable {
            private let watch: Watch
            private var last: (pixels: Pixels, since: ContinuousClock.Instant)?

            init(_ watch: Watch) { self.watch = watch }

            func isDone() async -> Bool {
                guard let now = await watch.camera.pixels(), watch.isChange(to: now) else { return false }
                if let last, now.countOfChanges(from: last.pixels) == 0 { return last.since.duration(to: .now) >= .milliseconds(100) }
                last = (now, .now)
                return false
            }
        }

        func isChange(to after: Pixels, least area: Double = 600) -> Bool { Self.isChange(from: before, to: after, width: camera.target.width, height: camera.target.height, least: area) }

        static func isChange(from before: Pixels, to after: Pixels, width: Double, height: Double, least area: Double = 600) -> Bool {
            Double(after.countOfChanges(from: before)) / Double(after.bytes.count) * width * height >= area
        }
    }

    /// Reads typed words off the window, for apps that say nothing about what they hold.
    struct Writing: @unchecked Sendable {
        let camera: WindowCamera
        let before: CGImage

        /// Whether every line is on screen once more than it was before the typing.
        @concurrent func shows(_ text: String, within limit: Duration = .milliseconds(700)) async -> Bool {
            let lines = Self.lines(text)
            guard !lines.isEmpty else { return false }
            let deadline = ContinuousClock.now.advanced(by: limit)
            var last: (pixels: Pixels, since: ContinuousClock.Instant, hasChanged: Bool)?
            repeat {
                if let after = await camera.shot(), let pixels = Pixels(after) {
                    if let still = last, pixels.countOfChanges(from: still.pixels) == 0 {
                        // The same picture reads the same, so once the words are drawn and still there is nothing to wait for.
                        if still.hasChanged, ContinuousClock.now - still.since > .milliseconds(150) { return false }
                    } else {
                        let now = ContinuousClock.now
                        let area = Self.changed(from: before, to: after)
                        if let area, Self.isNew(lines, from: before, to: after, in: area) { return true }
                        last = (pixels, now, area != nil)
                    }
                }
                try? await Task.sleep(for: .milliseconds(30))
            } while ContinuousClock.now < deadline && !Task.isCancelled
            return false
        }

        static func isNew(_ lines: [String], from before: CGImage, to after: CGImage, in area: CGRect) -> Bool {
            let now = read(after, area)
            guard lines.allSatisfy({ holds($0, in: now) }) else { return false }
            let was = read(before, area)
            return lines.allSatisfy { now.ranges(of: $0).count > was.ranges(of: $0).count || !holds($0, in: was) }
        }

        /// The reader takes an odd letter for another, so one in eight may be wrong.
        static func holds(_ line: String, in print: String) -> Bool {
            let line = Array(line), allowed = line.count / 8
            if print.contains(String(line)) { return true }
            guard allowed > 0 else { return false }
            var row = Array(0...line.count), best = line.count
            for letter in print {
                var corner = row[0]
                for index in 1...line.count {
                    (corner, row[index]) = (row[index], min(corner + (line[index - 1] == letter ? 0 : 1), row[index] + 1, row[index - 1] + 1))
                }
                best = min(best, row[line.count])
            }
            return best <= allowed
        }

        /// Letters and digits only, since a reader is unsure of spaces and dots. A few short lines, such as numbers down a column,
        /// have to be there one right after the other. Empty when even that is too short to be sure of.
        static func lines(_ text: String) -> [String] {
            let lines = text.split(whereSeparator: \.isNewline).map { bare(String($0)) }.filter { !$0.isEmpty }
            if lines.allSatisfy({ $0.count >= 4 }) { return lines }
            let run = lines.joined()
            return run.count >= 4 ? [run] : []
        }

        static func bare(_ text: String) -> String { String(text.lowercased().filter { $0.isLetter || $0.isNumber }) }

        /// All the print run together, for words that wrapped.
        private static func read(_ image: CGImage, _ area: CGRect) -> String {
            guard let part = image.cropping(to: area) else { return "" }
            return readText(part, size: area.size, isQuick: true).sorted { $0.box.midY < $1.box.midY }.map { bare($0.text) }.joined()
        }

        /// The box around everything that differs, with room for the words that were only partly redrawn.
        private static func changed(from before: CGImage, to after: CGImage) -> CGRect? {
            guard before.width == after.width, before.height == after.height, let old = Pixels(before), let new = Pixels(after) else { return nil }
            guard new.bytes != old.bytes else { return nil }
            var left = Pixels.columns, right = -1, top = new.rows, bottom = -1
            for row in 0..<new.rows {
                let start = row * Pixels.columns
                let indices = start..<(start + Pixels.columns)
                func differs(_ index: Int) -> Bool {
                    abs(Int(new.bytes[index]) - Int(old.bytes[index])) > 8
                }
                guard let first = indices.first(where: differs) else { continue }
                left = min(left, first - start)
                right = max(right, (indices.last(where: differs) ?? first) - start)
                top = min(top, row)
                bottom = row
            }
            guard bottom >= 0 else { return nil }
            let scale = Double(after.width) / Double(Pixels.columns)
            return CGRect(x: Double(left) * scale, y: Double(top) * scale,
                          width: Double(right - left + 1) * scale, height: Double(bottom - top + 1) * scale)
                .insetBy(dx: -scale * 8, dy: -scale * 8).intersection(CGRect(x: 0, y: 0, width: after.width, height: after.height)).integral
        }
    }

    /// A small grey copy of a window, cheap enough to compare many times a second.
    struct Pixels: Equatable {
        static let columns = 480
        let rows: Int
        let bytes: [UInt8]

        init(rows: Int, bytes: [UInt8]) {
            (self.rows, self.bytes) = (rows, bytes)
        }

        init?(_ image: CGImage) {
            rows = max(1, image.height * Self.columns / image.width)
            guard let bytes = WindowEyes.grey(image, width: Self.columns, height: rows) else { return nil }
            self.bytes = bytes
        }

        /// Read where macOS drew it, without a copy of the whole picture first.
        init?(_ buffer: CVPixelBuffer) {
            guard CVPixelBufferLockBaseAddress(buffer, .readOnly) == kCVReturnSuccess else { return nil }
            defer { CVPixelBufferUnlockBaseAddress(buffer, .readOnly) }
            let (width, height) = (CVPixelBufferGetWidth(buffer), CVPixelBufferGetHeight(buffer))
            guard width > 0, let base = CVPixelBufferGetBaseAddress(buffer) else { return nil }
            rows = max(1, height * Self.columns / width)
            guard let bytes = WindowEyes.grey(base, from: (width, height, CVPixelBufferGetBytesPerRow(buffer)), isBlueFirst: true, width: Self.columns, height: rows) else { return nil }
            self.bytes = bytes
        }

        func changes(from other: Pixels) -> Set<Int> {
            guard rows == other.rows else { return Set(bytes.indices) }
            if bytes == other.bytes { return [] }
            return Set(bytes.indices.filter { abs(Int(bytes[$0]) - Int(other.bytes[$0])) > 8 })
        }

        /// Nothing but a cursor that came or went.
        func isSame(as other: Pixels, in window: ScreenWindowTarget) -> Bool {
            Double(countOfChanges(from: other)) / Double(bytes.count) * window.width * window.height <= 80
        }

        func countOfChanges(from other: Pixels) -> Int {
            guard rows == other.rows else { return bytes.count }
            return bytes.withUnsafeBufferPointer { new in
                other.bytes.withUnsafeBufferPointer { old in
                    guard memcmp(new.baseAddress!, old.baseAddress!, new.count) != 0 else { return 0 }
                    var count = 0, index = 0
                    while index < new.count {
                        let (a, b) = (new[index], old[index])
                        if (a > b ? a - b : b - a) > 8 { count += 1 }
                        index += 1
                    }
                    return count
                }
            }
        }

        /// The model's picture was shrunk and compressed, so a few squares always differ, as they do under a blinking cursor.
        func looksSame(as old: Pixels, around point: CGPoint, in window: ScreenWindowTarget) -> Bool {
            guard abs(rows - old.rows) <= 1 else { return false }
            let near = (0..<min(bytes.count, old.bytes.count)).filter { isNear($0, point, in: window, within: 16) }
            return near.count { abs(Int(bytes[$0]) - Int(old.bytes[$0])) > 24 } * 4 <= near.count
        }

        func isNear(_ index: Int, _ point: CGPoint, in window: ScreenWindowTarget, within limit: CGFloat) -> Bool {
            let x = (Double(index % Self.columns) + 0.5) / Double(Self.columns) * window.width
            let y = (Double(index / Self.columns) + 0.5) / Double(rows) * window.height
            return abs(x - point.x) <= limit && abs(y - point.y) <= limit
        }
    }
}
