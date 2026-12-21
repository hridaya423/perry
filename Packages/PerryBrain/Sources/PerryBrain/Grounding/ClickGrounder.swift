import CoreGraphics
import CoreImage
import CoreImage.CIFilterBuiltins
import Foundation
import ImageIO
import PerryCore
import UniformTypeIdentifiers

public struct ClickGrounder: Sendable {
    public struct Endpoint: Sendable {
        public var baseURL: URL
        public var apiKey: String?

        public init(baseURL: URL, apiKey: String?) {
            self.baseURL = baseURL
            self.apiKey = apiKey
        }
    }

    public struct Located: Equatable, Sendable {
        public var point: CGPoint
        public var confident: Bool
        /// Set when the point is the centre of one known control, resolved without a vision call.
        public var candidateID: String? = nil
    }

    /// One known on-screen control. `frame` is in window points, the same space as `Located.point`.
    public struct Candidate: Equatable, Sendable {
        public var id: String
        public var role: String
        public var label: String
        public var frame: CGRect

        public init(id: String, role: String, label: String, frame: CGRect) {
            self.id = id
            self.role = role
            self.label = label
            self.frame = frame
        }
    }

    public enum GroundingError: Error, Equatable, LocalizedError {
        case unreadableScreenshot
        case noPoint(String)

        public var errorDescription: String? {
            switch self {
            case .unreadableScreenshot: "The screenshot could not be read."
            case .noPoint(let reply): "The local model gave no click point: \(reply.prefix(120))"
            }
        }
    }

    static let firstPassPixels = 1280 * 720
    static let zoomPassPixels = 1920 * 1088
    static let samples = 2
    static let agreement = 0.03
    static let zoomFraction = 0.5
    static let shortlistLimit = 12

    private let endpoint: @Sendable () async throws -> Endpoint
    private let send: @Sendable (URLRequest) async throws -> Data

    public init(
        endpoint: @escaping @Sendable () async throws -> Endpoint,
        send: @escaping @Sendable (URLRequest) async throws -> Data = ClickGrounder.post
    ) {
        self.endpoint = endpoint
        self.send = send
    }

    public func locate(
        _ description: String, screenshot: Data, windowSize: CGSize,
        accepts: (@Sendable (CGPoint) -> Bool)? = nil,
        candidates: [Candidate] = []
    ) async throws -> Located {
        let known = Self.usable(candidates, windowSize: windowSize)
        if let exact = Self.exactMatch(description, in: known) {
            return Located(point: CGPoint(x: exact.frame.midX, y: exact.frame.midY), confident: true, candidateID: exact.id)
        }
        let shortlist = Self.shortlist(description, in: known)
        if !shortlist.isEmpty {
            let server = try await endpoint()
            if let chosen = try await choose(description, among: shortlist, all: known, windowSize: windowSize, server: server) {
                return Located(point: CGPoint(x: chosen.frame.midX, y: chosen.frame.midY), confident: true, candidateID: chosen.id)
            }
        }
        guard let image = Self.decode(screenshot) else { throw GroundingError.unreadableScreenshot }
        let server = try await endpoint()
        let whole = CGRect(x: 0, y: 0, width: image.width, height: image.height)
        guard let overview = Self.jpeg(image, region: whole, maxPixels: Self.firstPassPixels) else { throw GroundingError.unreadableScreenshot }
        let first = try await ask(description, jpeg: overview, temperature: 0, server: server)
        if accepts?(Self.windowPoint(first, in: windowSize)) == true {
            return Located(point: Self.windowPoint(first, in: windowSize), confident: true)
        }
        var points = [first]
        for _ in 0..<Self.samples {
            points.append(try await ask(description, jpeg: overview, temperature: 0.7, server: server))
            if Self.spread(points) > Self.agreement { break }
        }
        if Self.spread(points) <= Self.agreement {
            return Located(point: Self.windowPoint(first, in: windowSize), confident: true)
        }
        let region = Self.zoomRegion(around: first, imageSize: CGSize(width: image.width, height: image.height))
        guard let detail = Self.jpeg(image, region: region, maxPixels: Self.zoomPassPixels) else { throw GroundingError.unreadableScreenshot }
        let zoomed = try await ask(description, jpeg: detail, temperature: 0, server: server)
        let mapped = CGPoint(
            x: (region.minX + zoomed.x * region.width) / CGFloat(image.width),
            y: (region.minY + zoomed.y * region.height) / CGFloat(image.height)
        )
        return Located(point: Self.windowPoint(mapped, in: windowSize), confident: false)
    }

    private func ask(_ description: String, jpeg: Data, temperature: Double, server: Endpoint) async throws -> CGPoint {
        let body = Self.requestBody(description: description, jpeg: jpeg, temperature: temperature)
        var request = URLRequest(url: server.baseURL.appendingPathComponent("chat/completions"))
        request.httpMethod = "POST"
        request.timeoutInterval = 60
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        if let key = server.apiKey { request.setValue("Bearer \(key)", forHTTPHeaderField: "Authorization") }
        request.httpBody = try body.data()
        var lastReply = ""
        for _ in 0..<2 {
            let reply = try JSONValue(parsing: try await send(request))
            lastReply = reply["choices"]?.arrayValue?.first?["message"]?["content"]?.stringValue ?? ""
            if let point = Self.parsePoint(lastReply) { return point }
        }
        throw GroundingError.noPoint(lastReply)
    }

    static let choosePrompt = """
        You pick one control for a Mac user from a numbered list. Reply with one JSON object only: {"choice": n}. \
        n is the number of the one control that matches the goal. Use 0 if none clearly matches or two could.
        """

    private func choose(
        _ description: String, among shortlist: [Candidate], all: [Candidate], windowSize: CGSize, server: Endpoint
    ) async throws -> Candidate? {
        var request = URLRequest(url: server.baseURL.appendingPathComponent("chat/completions"))
        request.httpMethod = "POST"
        request.timeoutInterval = 20
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        if let key = server.apiKey { request.setValue("Bearer \(key)", forHTTPHeaderField: "Authorization") }
        request.httpBody = try Self.chooseBody(description: description, shortlist: shortlist, windowSize: windowSize).data()
        let reply: String
        do {
            let data = try JSONValue(parsing: try await send(request))
            reply = data["choices"]?.arrayValue?.first?["message"]?["content"]?.stringValue ?? ""
        } catch is CancellationError {
            throw CancellationError()
        } catch {
            return nil
        }
        guard let index = Self.parseChoice(reply), (1...shortlist.count).contains(index) else { return nil }
        let chosen = shortlist[index - 1]
        let key = Self.normalized(chosen.label)
        guard all.filter({ Self.normalized($0.label) == key }).count == 1 else { return nil }
        return chosen
    }

    static func chooseBody(description: String, shortlist: [Candidate], windowSize: CGSize) -> JSONValue {
        let lines = shortlist.enumerated().map { offset, candidate in
            let label = candidate.label.prefix(80).map { $0.isNewline ? " " : $0 }
            let x = Int((candidate.frame.midX / max(windowSize.width, 1) * 100).rounded())
            let y = Int((candidate.frame.midY / max(windowSize.height, 1) * 100).rounded())
            return "\(offset + 1). \(candidate.role) \"\(String(label))\" (x \(x)%, y \(y)%)"
        }
        return .object([
            "model": .string("local"),
            "temperature": .number(0),
            "max_tokens": .number(12),
            "chat_template_kwargs": .object(["enable_thinking": .bool(false)]),
            "response_format": .object([
                "type": .string("json_schema"),
                "json_schema": .object([
                    "name": .string("choice"),
                    "schema": .object([
                        "type": .string("object"),
                        "properties": .object(["choice": .object(["type": .string("integer")])]),
                        "required": .array([.string("choice")]),
                        "additionalProperties": .bool(false),
                    ]),
                ]),
            ]),
            "messages": .array([
                .object(["role": .string("system"), "content": .string(choosePrompt)]),
                .object(["role": .string("user"), "content": .string("Goal: \(description.prefix(300))\nControls:\n" + lines.joined(separator: "\n"))]),
            ]),
        ])
    }

    static func parseChoice(_ text: String) -> Int? {
        guard let object = try? JSONDecoder().decode([String: Int].self, from: Data(text.utf8)),
              object.count == 1 else { return nil }
        return object["choice"]
    }

    private static let leadingWords: Set<String> = ["the", "a", "an"]
    private static let trailingWords: Set<String> = ["button", "icon", "link", "tab", "checkbox", "field", "item", "menu"]
    private static let fillerWords: Set<String> = ["the", "a", "an", "in", "on", "of", "to", "for", "and", "at", "with"]

    static func words(_ text: String) -> [String] {
        text.lowercased().split { !$0.isLetter && !$0.isNumber }.map(String.init)
    }

    /// Lower-cased words with one leading article and trailing control nouns dropped, unless that would leave nothing.
    static func normalized(_ text: String) -> String {
        var core = words(text)
        while core.count > 1, let first = core.first, leadingWords.contains(first) { core.removeFirst() }
        while core.count > 1, let last = core.last, trailingWords.contains(last) { core.removeLast() }
        return core.joined(separator: " ")
    }

    /// Clickable, labelled, window-sized-or-smaller controls whose centre lies inside the window.
    static func usable(_ candidates: [Candidate], windowSize: CGSize) -> [Candidate] {
        let window = CGRect(origin: .zero, size: windowSize)
        let limit = windowSize.width * windowSize.height / 4
        return candidates.filter {
            let f = $0.frame
            return snappableRoles.contains($0.role) && f.width > 0 && f.height > 0 && f.minX.isFinite && f.minY.isFinite
                && f.width * f.height < limit && window.contains(CGPoint(x: f.midX, y: f.midY))
                && !words($0.label).isEmpty
        }
    }

    /// The one control whose whole label is the description, and which no other control shares a label with.
    static func exactMatch(_ description: String, in known: [Candidate]) -> Candidate? {
        let wanted = normalized(description)
        guard !wanted.isEmpty else { return nil }
        let matches = known.filter { normalized($0.label) == wanted }
        return matches.count == 1 ? matches[0] : nil
    }

    static func shortlist(_ description: String, in known: [Candidate]) -> [Candidate] {
        let wanted = Set(words(description).filter { !fillerWords.contains($0) && !trailingWords.contains($0) })
        guard !wanted.isEmpty else { return [] }
        let scored = known.compactMap { candidate -> (Candidate, Int)? in
            let overlap = Set(words(candidate.label)).intersection(wanted).count
            return overlap > 0 ? (candidate, overlap) : nil
        }
        let ordered = scored.sorted { a, b in
            if a.1 != b.1 { return a.1 > b.1 }
            if a.0.frame.minY != b.0.frame.minY { return a.0.frame.minY < b.0.frame.minY }
            return a.0.frame.minX < b.0.frame.minX
        }
        return ordered.prefix(shortlistLimit).map(\.0)
    }

    static let systemPrompt = """
        You control a Mac. Reply with one JSON object only: {"action": "click", "x": int, "y": int}. \
        x and y are relative coordinates from 0 to 1000, where (0,0) is the top left and (1000,1000) the bottom right.
        """

    static func requestBody(description: String, jpeg: Data, temperature: Double) -> JSONValue {
        let integer: JSONValue = .object(["type": .string("integer")])
        return .object([
            "model": .string("local"),
            "temperature": .number(temperature),
            "max_tokens": .number(40),
            "chat_template_kwargs": .object(["enable_thinking": .bool(false)]),
            "response_format": .object([
                "type": .string("json_schema"),
                "json_schema": .object([
                    "name": .string("click"),
                    "schema": .object([
                        "type": .string("object"),
                        "properties": .object(["action": .object(["const": .string("click")]), "x": integer, "y": integer]),
                        "required": .array([.string("action"), .string("x"), .string("y")]),
                        "additionalProperties": .bool(false),
                    ]),
                ]),
            ]),
            "messages": .array([
                .object(["role": .string("system"), "content": .string(systemPrompt)]),
                .object(["role": .string("user"), "content": .array([
                    .object(["type": .string("text"), "text": .string("Goal: \(description)")]),
                    .object(["type": .string("image_url"), "image_url": .object([
                        "url": .string("data:image/jpeg;base64,\(jpeg.base64EncodedString())"),
                    ])]),
                ])]),
            ]),
        ])
    }

    static func parsePoint(_ text: String) -> CGPoint? {
        func number(_ key: String) -> Double? {
            guard let match = text.firstMatch(of: try! Regex("\"\(key)\"\\s*:\\s*(-?[0-9]+(?:\\.[0-9]+)?)")),
                  let value = match.output[1].substring.flatMap({ Double($0) }), value.isFinite else { return nil }
            return min(max(value, 0), 1000) / 1000
        }
        guard let x = number("x"), let y = number("y") else { return nil }
        return CGPoint(x: x, y: y)
    }

    static func spread(_ points: [CGPoint]) -> Double {
        guard let first = points.first else { return 0 }
        return points.map { max(abs($0.x - first.x), abs($0.y - first.y)) }.max() ?? 0
    }

    static func zoomRegion(around center: CGPoint, imageSize: CGSize) -> CGRect {
        let width = imageSize.width * zoomFraction
        let height = imageSize.height * zoomFraction
        let x = min(max(center.x * imageSize.width - width / 2, 0), imageSize.width - width)
        let y = min(max(center.y * imageSize.height - height / 2, 0), imageSize.height - height)
        return CGRect(x: x, y: y, width: width, height: height).integral
    }

    static let snappableRoles: Set<String> = [
        "AXButton", "AXCheckBox", "AXRadioButton", "AXPopUpButton", "AXMenuButton", "AXMenuItem",
        "AXMenuBarItem", "AXLink", "AXTab", "AXTextField", "AXSearchField", "AXComboBox",
        "AXDisclosureTriangle", "AXIncrementor", "AXSlider", "AXSegment", "AXCell", "AXRow",
    ]

    public static func snapTarget(_ point: CGPoint, elements: [ObservedElement], window: CGRect) -> ObservedElement? {
        let limit = window.width * window.height / 4
        return elements
            .filter { snappableRoles.contains($0.role) && $0.frame.contains(point) && $0.frame.width * $0.frame.height < limit }
            .min { $0.frame.width * $0.frame.height < $1.frame.width * $1.frame.height }
    }

    static func windowPoint(_ fraction: CGPoint, in windowSize: CGSize) -> CGPoint {
        CGPoint(x: fraction.x * windowSize.width, y: fraction.y * windowSize.height)
    }

    static func decode(_ data: Data) -> CGImage? {
        guard let source = CGImageSourceCreateWithData(data as CFData, nil) else { return nil }
        return CGImageSourceCreateImageAtIndex(source, 0, nil)
    }

    private static let rendering = CIContext(options: [.workingColorSpace: NSNull(), .outputColorSpace: NSNull()])

    static func jpeg(_ image: CGImage, region: CGRect, maxPixels: Int) -> Data? {
        guard let cropped = image.cropping(to: region) else { return nil }
        let scale = min(1, (Double(maxPixels) / Double(cropped.width * cropped.height)).squareRoot())
        let width = max(1, Int((Double(cropped.width) * scale).rounded()))
        let height = max(1, Int((Double(cropped.height) * scale).rounded()))
        let filter = CIFilter.lanczosScaleTransform()
        filter.inputImage = CIImage(cgImage: cropped).clampedToExtent()
        filter.scale = Float(Double(height) / Double(cropped.height))
        filter.aspectRatio = Float((Double(width) / Double(cropped.width)) / (Double(height) / Double(cropped.height)))
        guard let output = filter.outputImage,
              let scaled = rendering.createCGImage(output, from: CGRect(x: 0, y: 0, width: width, height: height)) else { return nil }
        let encoded = NSMutableData()
        guard let destination = CGImageDestinationCreateWithData(encoded, UTType.jpeg.identifier as CFString, 1, nil) else { return nil }
        CGImageDestinationAddImage(destination, scaled, [kCGImageDestinationLossyCompressionQuality: 0.9] as CFDictionary)
        guard CGImageDestinationFinalize(destination) else { return nil }
        return encoded as Data
    }

    public static let post: @Sendable (URLRequest) async throws -> Data = { request in
        let (data, response) = try await URLSession.shared.data(for: request)
        guard let http = response as? HTTPURLResponse, (200..<300).contains(http.statusCode) else {
            throw URLError(.badServerResponse)
        }
        return data
    }
}
