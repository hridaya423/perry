import AppKit
import ImageIO
import PerryBrain
import UniformTypeIdentifiers

/// A new image document. The model supplies pixels, never a path, program or application.
struct Illustration: Sendable {
    struct Request: Equatable, Sendable {
        let app: URL
        let subject: String

        static func parse(_ goal: String) -> Self? {
            OnePartial.answer(.drawing(goal)) { Request(goal) }
        }

        func follows(_ done: [EarlySteps.Done], target: ScreenTargetHint) -> Bool {
            guard done.count == 1, let bundle = Bundle(url: app)?.bundleIdentifier, bundle == target.bundleID else { return false }
            return QuickPick.launch(done[0].step)?.call.arguments["name"]?.stringValue == bundle
        }

        fileprivate init?(_ goal: String) {
            guard QuickPick.languageSupported, goal.utf8.count <= OnePlan.maxGoalBytes, !goal.contains(where: \.isNewline),
                  let parts = QuickPick.spokenGoal(goal).wholeMatch(of: #/(?:open|launch|start) ([\p{L}\p{N} +_-]{1,48}?),? (?:and |then |and then )?(?:draw|sketch|paint|illustrate) (?:me )?(.+)/#),
                  !PreparedText.isSensitive(goal), !PreparedText.isSecret(goal), !SpokenSteps.takesBack(String(parts.1)),
                  let app = QuickPick.appToLaunch("open " + parts.1, installed: QuickPick.installedApps()),
                  [app.deletingPathExtension().lastPathComponent, QuickPick.shownName(app)].contains(where: { PreparedText.key($0) == PreparedText.key(String(parts.1)) }),
                  NSWorkspace.shared.urlsForApplications(toOpen: UTType.png).contains(app) else { return nil }
            let description = String(parts.2)
            guard description.firstMatch(of: #/\b(?:cancel|stop|never mind|nevermind|forget it|skip|undo|don['’]?t|do not|email|export|print|attach|save|replace|move|upload|download|post|write|realistic|photorealistic|watercolou?r|vector|svg|layers?)\b/#) == nil else { return nil }
            let correction = #/\b(?:actually[ ,]+(?:hold on[ ,]+)?|hold on[ ,]+|scratch that[ ,]+|i mean[ ,]+)(?:do|draw|paint|sketch|make) (?:me )?/#
            let subject = String(description[(description.matches(of: correction).last?.range.upperBound ?? description.startIndex)...])
            guard subject.contains(where: \.isLetter),
                  subject.replacing(#/\bnot too (?:little|small|large|big)\b/#, with: "").firstMatch(of: #/\b(?:actually|wait|hold on|no|never|not|instead|scratch that|then|also|open|switch|paste|copy|use|edit|existing|this|that|current|my|here|into|if|unless|before|after)\b/#) == nil else { return nil }
            self.app = app
            self.subject = subject
        }
    }

    let request: Request
    let png: Data
    var receipt: String { "Opened a new pixel drawing in \(QuickPick.shownName(request.app))." }

    private struct Question: Equatable, Sendable {
        let request: Request
        let target: ScreenTargetHint
        let provider: ProviderID
        let model: String?
    }

    private static let early = EarlyAnswers<Question, Illustration?>()
    static func forget() { early.forget() }

    static func resolve(_ request: Request, target: ScreenTargetHint, provider: any ModelProvider, rehearsing: Bool) async -> Illustration? {
        let key = Question(request: request, target: target, provider: provider.id,
                           model: provider.id == .codex ? PerryPreferences.chatGPTModel : nil)
        if !rehearsing, let result = await early.answer(to: key) { return result }
        let ask: @Sendable () async -> Illustration? = {
            let prompt = ModelRequest(system: """
                You are a pixel artist. Draw the requested subject as a recognizable, polished pixel art icon.
                Use the iconic silhouette and colors. For characters, show a front view of the head unless asked otherwise. Position the eyes halfway down the face, mouth near the bottom and a short chin. Include a dark outline, highlights and shading.
                First line: name the distinguishing facial features and colors of the subject in under 18 words. Second line: a palette of 2-10 space-separated letter=hex entries, e.g. K=151828 R=E93927 W=FFFFFF. Choose mnemonic letters for colors. A dot means empty paper.
                Draw 16 rows. Each row starts with the name of the feature being drawn, then a space, then exactly 16 pixels made of letters or dots. Use both left and right sides. Name features as you go so they appear at the right height.
                For example for a cat: ears ..KK........KK.. then forehead .KRRRRRRRRRRRRK. then eyes KRRWWKRRRRKWWRRK on separate lines. For faces, use two separate contrasting eyes on the same line, a mouth and a short chin. Make the silhouette symmetric if the subject is. No tools, markdown or explanations.
                If the request needs anything besides a new drawing or is unclear, reply only no.
                """, messages: [.user([.text(request.subject)])], tier: .fast, maxOutputTokens: 480, minimalReasoning: true)
            guard !Task.isCancelled, let reply = await QuickPick.reply(provider, prompt, limit: .seconds(8), maxBytes: 12_000, requireEnd: true),
                  !Task.isCancelled, let png = render(reply, subject: request.subject) else { return nil }
            return Illustration(request: request, png: png)
        }
        if !rehearsing { return await ask() }
        await early.ask(key, ask)
        return await early.answer(to: key) ?? nil
    }

    private static func render(_ reply: String, subject: String) -> Data? {
        var lines = reply.split(whereSeparator: \.isNewline).map { $0.trimmingCharacters(in: .whitespaces) }
        if lines.count.isMultiple(of: 2), lines.prefix(lines.count / 2).elementsEqual(lines.suffix(lines.count / 2)) {
            lines.removeLast(lines.count / 2)
        }
        if lines.first?.contains("=") == false { lines.removeFirst() }
        guard let header = lines.first?.split(whereSeparator: \.isWhitespace), (2...10).contains(header.count) else { return nil }
        var palette = [Character: CGColor]()
        for token in header {
            let pair = token.split(separator: "=")
            guard pair.count == 2, pair[0].count == 1, let key = pair[0].first, key.isLetter, palette[key] == nil else { return nil }
            let hex = pair[1].drop(while: { $0 == "#" })
            guard hex.count == 6, let rgb = UInt32(hex, radix: 16) else { return nil }
            palette[key] = CGColor(red: CGFloat(rgb >> 16) / 255, green: CGFloat(rgb >> 8 & 255) / 255, blue: CGFloat(rgb & 255) / 255, alpha: 1)
        }
        lines.removeFirst()
        lines = lines.compactMap { $0.split(whereSeparator: \.isWhitespace).last.map(String.init) }
        guard (4...40).contains(lines.count), let width = lines.map(\.count).max(), (2...40).contains(width),
              let canvas = CGContext(data: nil, width: 1600, height: 1600, bitsPerComponent: 8,
                bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue) else { return nil }
        canvas.setFillColor(CGColor(gray: 1, alpha: 1))
        canvas.fill(CGRect(x: 0, y: 0, width: 1600, height: 1600))
        let small = subject.firstMatch(of: #/\b(?:small|tiny|little)\b/#) != nil
        let extent = subject.contains("not too") ? 1080 : small ? 800 : 1280
        let size = extent / max(width, lines.count)
        var ink = Set<Character>()
        for (row, line) in lines.enumerated() {
            guard line.count >= width - 2 else { return nil }
            for (col, pixel) in line.enumerated() where pixel != "." {
                guard let color = palette[pixel] else { return nil }
                ink.insert(pixel)
                canvas.setFillColor(color)
                let x = (1600 - line.count * size) / 2 + col * size
                let y = (1600 + lines.count * size) / 2 - (row + 1) * size
                canvas.fill(CGRect(x: x, y: y, width: size, height: size))
            }
        }
        guard ink.count >= 2 else { return nil }
        let data = NSMutableData()
        guard let image = canvas.makeImage(), let encoder = CGImageDestinationCreateWithData(data, UTType.png.identifier as CFString, 1, nil) else { return nil }
        CGImageDestinationAddImage(encoder, image, nil)
        guard CGImageDestinationFinalize(encoder) else { return nil }
        return data as Data
    }
}

struct IllustrationTool: ToolExecutor {
    static let name = "document.illustrate"
    let observations: AgentObservationStore
    let directory: URL
    let spec = ToolSpec(name: Self.name, description: "Reserved for a drawing Perry has already prepared.",
                        inputSchema: .object(["type": .string("object"), "properties": .object([:]), "additionalProperties": .bool(false)]),
                        tier: .yellow, surfaces: [.agent])

    func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
        let id = context.runID
        guard !context.unattended, let drawing = observations.takeIllustration(call, runID: id),
              drawing.request == Illustration.Request(observations.errand(runID: id).request),
              let bundle = Bundle(url: drawing.request.app)?.bundleIdentifier,
              await Leave.mayUse(bundle, title: "", context: context) else {
            return .text(call.id, "There is no matching drawing request.", isError: true)
        }
        try await context.checkContinuation()
        let file = directory.appendingPathComponent("Drawing-\(UUID().uuidString).png")
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        try drawing.png.write(to: file, options: .withoutOverwriting)
        do {
            try await context.checkContinuation()
            let app = try await NSWorkspace.shared.open([file], withApplicationAt: drawing.request.app, configuration: .init())
            let limit = ContinuousClock.now + .seconds(3)
            while ContinuousClock.now < limit {
                try await context.checkContinuation()
                let front = await EnvironmentProbe.inFront()
                if front.processID == app.processIdentifier, front.bundleID == bundle,
                   front.windowTitle?.contains(file.deletingPathExtension().lastPathComponent) == true {
                    observations.did(drawing.receipt, runID: id)
                    return .text(call.id, drawing.receipt)
                }
                try await Task.sleep(for: .milliseconds(35))
            }
        } catch {
            try await context.checkContinuation()
        }
        var result = ToolResult.text(call.id, "Created \(file.path), but couldn't verify its window. Don't create another copy.", isError: true)
        result.isOver = true
        return result
    }
}
