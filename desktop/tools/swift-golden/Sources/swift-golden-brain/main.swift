import Foundation
import PerryCore
@testable import PerryBrain

if CommandLine.arguments.dropFirst().first == "--describe-reset-times" {
    FileHandle.standardOutput.write(try JSONSerialization.data(withJSONObject: describedResetTimes()))
    exit(0)
}

let out = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
let sseFixtures = URL(fileURLWithPath: CommandLine.arguments[2], isDirectory: true)
let fm = FileManager.default
try? fm.removeItem(at: out)
try fm.createDirectory(at: out, withIntermediateDirectories: true)

func write(_ name: String, _ object: Any) throws {
    let data = try JSONSerialization.data(withJSONObject: object, options: [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes])
    try data.write(to: out.appendingPathComponent(name))
}

func kindName(_ kind: ModelProviderError.Kind) -> String {
    switch kind {
    case .notConfigured: "notConfigured"
    case .unauthenticated: "unauthenticated"
    case .rateLimited: "rateLimited"
    case .http(let status): "http(\(status))"
    case .network: "network"
    case .malformed: "malformed"
    case .unavailable: "unavailable"
    case .cancelled: "cancelled"
    }
}

func stopName(_ reason: ModelStopReason) -> String {
    switch reason {
    case .endTurn: "endTurn"
    case .toolUse: "toolUse"
    case .maxTokens: "maxTokens"
    case .cancelled: "cancelled"
    case .other(let text): "other(\(text))"
    }
}

func eventLine(_ event: ModelEvent) -> String {
    switch event {
    case .textDelta(let text): "text:\(text)"
    case .toolCall(let call): "tool:\(call.id)|\(call.name)|\(String(decoding: try! call.arguments.data(), as: UTF8.self))"
    case .usage(let input, let output): "usage:\(input),\(output)"
    case .done(let reason): "done:\(stopName(reason))"
    }
}

func errorLine(_ error: Error) -> String {
    if let error = error as? ModelProviderError { return "error:\(kindName(error.kind))|\(error.provider.rawValue)|\(error.message)" }
    if let error = error as? ModelContextError { return "context:\(error.localizedDescription)" }
    return "other:\(error.localizedDescription)"
}

final class Capture: HTTPLineStreaming, @unchecked Sendable {
    private let lock = NSLock()
    private var captured: [URLRequest] = []
    let status: Int
    let body: String

    init(status: Int = 200, body: String = "") {
        self.status = status
        self.body = body
    }

    var requests: [URLRequest] { lock.withLock { captured } }

    func lines(for request: URLRequest) async throws -> (HTTPURLResponse, AsyncThrowingStream<String, Error>) {
        lock.withLock { captured.append(request) }
        let response = HTTPURLResponse(url: request.url!, statusCode: status, httpVersion: "HTTP/1.1", headerFields: [:])!
        let lines = body.components(separatedBy: "\n").dropLast()
        return (response, AsyncThrowingStream { continuation in
            for line in lines { continuation.yield(line) }
            continuation.finish()
        })
    }
}

func provider(_ presetID: String, _ transport: Capture) -> HTTPModelProvider {
    let preset = ProviderPreset.preset(id: presetID)!
    return HTTPModelProvider(
        wire: preset.wire, id: ProviderID(rawValue: presetID), displayName: preset.name,
        baseURL: preset.baseURL!, apiKeyProvider: { "test-key" }, models: preset.suggested ?? BrainModelDefaults(fast: "local-fast", deep: "local-deep"), transport: transport
    )
}

func run(_ provider: HTTPModelProvider, _ request: ModelRequest) async -> [String] {
    var lines: [String] = []
    do {
        for try await event in provider.stream(request) { lines.append(eventLine(event)) }
    } catch {
        lines.append(errorLine(error))
    }
    return lines
}

let weather = ToolSpec(
    name: "get_weather", description: "Look up weather",
    inputSchema: .object([
        "type": .string("object"),
        "properties": .object(["city": .object(["type": .string("string")])]),
        "required": .array([.string("city")]),
    ])
)
let read = ToolSpec(name: "files.read", description: "Read a file", inputSchema: .object(["type": .string("object")]))
let call = ToolCall(id: "call_1", name: "get_weather", arguments: .object(["city": .string("Paris /é \"q\""), "days": .number(3)]))
let wireRequest = ModelRequest(
    system: "Be brief. ✓",
    messages: [
        .user([.text("Weather in Paris? 😀"), .image(data: Data([0x89, 0x50, 0x4E, 0x47, 1, 2, 3]), mimeType: "image/png")]),
        .assistant(text: "Checking.", toolCalls: [call]),
        .toolResult(callID: "call_1", content: [.text("sunny, 21°C")], isError: false),
        .user([.text("And tomorrow?")]),
    ],
    tools: [weather, read], tier: .deep, maxOutputTokens: 1000
)
let presets = ["openai", "anthropic", "gemini", "openrouter", "ollama"]

var requests: [String: Any] = [:]
for presetID in presets {
    for (label, request) in [("deep", wireRequest), ("fast", ModelRequest(messages: [.user([.text("hi")])]))] {
        let capture = Capture()
        _ = await run(provider(presetID, capture), request)
        guard let sent = capture.requests.first else { continue }
        requests["\(presetID)-\(label)"] = [
            "url": sent.url!.absoluteString,
            "method": sent.httpMethod ?? "",
            "headers": sent.allHTTPHeaderFields ?? [:],
            "body": String(decoding: sent.httpBody ?? Data(), as: UTF8.self),
        ]
    }
}
try write("requests.json", requests)

let fixtureWire = ["anthropic": "anthropic", "chat": "openrouter", "gemini": "gemini", "openai": "openai"]
var streams: [String: Any] = [:]
for file in try fm.contentsOfDirectory(atPath: sseFixtures.path).sorted() where file.hasSuffix(".txt") {
    let name = String(file.dropLast(4))
    guard let presetID = fixtureWire[String(name.split(separator: "-")[0])] else { continue }
    let body = try String(contentsOf: sseFixtures.appendingPathComponent(file), encoding: .utf8)
    streams[name] = await run(provider(presetID, Capture(body: body)), ModelRequest(messages: [.user([.text("hi")])], tools: [weather]))
}
for presetID in presets {
    for (status, body) in [(401, #"{"error":{"message":"bad key"}}"#), (429, #"{"error":{"message":"slow down"}}"#), (500, "upstream broke"), (400, #"{"error":{"message":"model not found"}}"#)] {
        streams["\(presetID)-status-\(status)"] = await run(provider(presetID, Capture(status: status, body: body + "\n")), ModelRequest(messages: [.user([.text("hi")])]))
    }
}
try write("streams.json", streams)

let sseCases: [[String]] = [
    ["data: one", ""],
    ["event: message", "data: a", "data: b", "", "data: c"],
    [": comment", "id: 7", "data:no space", "", ""],
    ["data", "", "event: x", "", "data:  two spaces", ""],
    ["retry: 10", "data: {\"x\":1}", "unknown: y"],
]
var sse: [[Any]] = []
for lines in sseCases {
    var parser = SSEParser()
    var events: [Any] = []
    for line in lines {
        if let event = parser.feed(line: line) { events.append(["event": (event.event.map { $0 as Any } ?? NSNull()), "data": event.data]) }
    }
    if let event = parser.finish() { events.append(["event": (event.event.map { $0 as Any } ?? NSNull()), "data": event.data, "finish": true]) }
    sse.append(events)
}

func commandObject(_ command: DrawCommand) -> [String: Any] {
    ["verb": command.verb.rawValue, "elementID": command.elementID.map { $0 as Any } ?? NSNull(), "label": command.label.map { $0 as Any } ?? NSNull()]
}

let markupCases: [[String]] = [
    ["Look ⟦point:e1⟧here", " and ⟦circle:e2|Save⟧ there."],
    ["Broken ⟦point:e9⟧ id", " ⟦unknown:e1⟧ verb"],
    ["Split ⟦cir", "cle:e1|La", "bel⟧ done"],
    ["Unclosed ⟦point:e1"],
    ["Plain text only."],
]
var markup: [[Any]] = []
for chunks in markupCases {
    var parser = InlineMarkupParser(validElementIDs: ["e1", "e2"])
    var steps: [Any] = []
    for chunk in chunks {
        let (text, commands) = parser.feed(chunk)
        steps.append(["text": text, "commands": commands.map(commandObject)])
    }
    let (text, commands) = parser.finish()
    steps.append(["text": text, "commands": commands.map(commandObject), "finish": true])
    markup.append(steps)
}

let chunkCases: [[String]] = [
    ["Hello there. How are", " you? I'm fine! Thanks"],
    ["Dr. Smith went to Washington. He said hi."],
    ["Numbers like 3.14 stay whole. Yes.", ""],
    ["No terminal punctuation"],
    ["Line one\nLine two\n\nLine three. ", "Next…"],
]
var chunks: [[Any]] = []
for pieces in chunkCases {
    var chunker = SentenceChunker()
    var result: [Any] = []
    for piece in pieces { result.append(chunker.feed(piece)) }
    result.append(chunker.finish().map { $0 as Any } ?? NSNull())
    chunks.append(result)
}

let speechInputs = [
    "Visit https://www.example.com/path?q=1 now.",
    "It costs $3.50 and 12% more in 2024.",
    "**Bold** and _italic_ with `code` and # Heading",
    "- item one\n- item two\n1. first",
    "Call 555-123-4567 or email ada@example.com.",
    "The year 1999 and 2005 and 10:30 AM.",
    "Version 2.0.1 of file.txt",
    "Pay $3.5x or $5k. or $1,200.50M today; v1.2 and 3.14 and 1,000,000 and 12,34.",
    "Use e.g. this, i.e. that, etc. but not x.e.g. or 4etc. or 2e.g. here",
    "In 1999.5 or 2024a or a2024 or 2024_x or 07:45 or 3/4 or 1.5.",
    "Numbers ５ and ٣ and 10th and 3rd place.",
]
var speech: [String: Any] = [:]
for (index, input) in speechInputs.enumerated() {
    speech["\(index)-plain"] = SpeechText.prepare(input)
    speech["\(index)-spelled"] = SpeechText.prepare(input, spellNumbers: true)
}
let secretInputs = [
    "my key is sk-abcdefghijklmnop", "xsk-abcdefghijklmnop", "sk_ABCDEFGHIJKL1234", "a.sk-abcdefghijklmnop",
    "card 4111 1111 1111 1111", "card 4111-1111-1111-1111x", "4111111111111111", "a4111111111111111",
    "4111.1111111111111", "1234567890123", "ref 12345678901234567890123", "Just some prose.", "The password is hunter2",
]
var stream = SpeechText.Stream()
speech["stream"] = ["**Hel", "lo** wor", "ld. 42 items"].map { stream.next($0) }

let redactor = Redactor(knownNames: ["Ada Lovelace"])
let redactInputs = [
    "Email ada@example.com or ada.l+x@mail.example.org today.",
    "Call +1 (555) 123-4567 or 020 7946 0958.",
    "Ada Lovelace met Ada Lovelace again.",
    "Card 4111 1111 1111 1111 and IBAN GB82 WEST 1234 5698 7654 32.",
    "Nothing personal here.",
]
var redaction: [String: Any] = [:]
for (index, input) in redactInputs.enumerated() {
    let hidden = redactor.redact(input)
    redaction["\(index)"] = ["redacted": hidden, "restored": redactor.restore(hidden)]
}
redaction["value"] = String(decoding: try redactor.redact(JSONValue.object(["to": .string("ada@example.com"), "n": .number(1)])).data(), as: UTF8.self)
redaction["hiddenCount"] = redactor.hiddenCount
redaction["note"] = PersonalDetails.note

let jsonValues: [JSONValue] = [
    .string("a/b \"q\" \\ tab\t nl\n cr\r \u{1} \u{7f} \u{2028} é 😀"),
    .number(1), .number(1.5), .number(-0.25), .number(1e20), .number(123456789012), .number(0.1),
    .bool(true), .null,
    .array([.number(1), .string("x"), .object([:]), .array([])]),
    .object(["b": .number(2), "a": .object(["z": .null, "y": .array([.bool(false)])]), "A": .string("upper")]),
]
let jsonEncoded = try jsonValues.map { String(decoding: try $0.data(), as: UTF8.self) }

let errorCases: [(String, ModelProviderError.Kind)] = [
    ("openai", .unauthenticated), ("codex", .unauthenticated), ("anthropic", .network), ("gemini", .http(503)),
    ("openrouter", .http(404)), ("openai", .rateLimited(resetAt: nil)), ("local", .malformed), ("claude-code", .unavailable),
    ("apple", .notConfigured), ("ollama", .cancelled),
]
var described: [String: Any] = [:]
for (provider, kind) in errorCases {
    described["\(provider)-\(kindName(kind))"] = AgentLoop.describe(ModelProviderError(kind: kind, provider: ProviderID(rawValue: provider), message: "raw message"))
}
let authErrors: [MCPAuthError] = [
    .discoveryFailed, .pkceUnsupported, .noClientRegistration, .registrationFailed, .stateMismatch,
    .issuerMismatch, .denied, .tokenExchangeFailed, .signInRequired, .credentialNotSaved, .browserUnavailable, .timedOut,
]

let prompts: [String: Any] = [
    "memory": MemoryExtraction.prompt(question: "What do you do?", answer: "I teach piano / music theory.", known: ["Lives in Paris", "Likes tea"]),
    "memoryNoKnown": MemoryExtraction.prompt(question: "Hobbies?", answer: "Climbing", known: []),
    "followUp": InterviewPolicy.followUpPrompt(question: "What apps do you use?", answer: "Notes"),
    "import": MemoryExtraction.importPrompt("- prefers mornings\n- name: Ada"),
    "profile": ProfileExtraction.prompt(answers: [("What do you do?", "I design chips."), ("Which apps?", nil), ("Learning?", "Rust")]),
    "reaction": ProfileExtraction.reactionPrompt(question: "What do you do?", answer: "I design chips."),
]

try write("text.json", [
    "sse": sse, "markup": markup, "chunks": chunks, "speech": speech, "redaction": redaction,
    "json": jsonEncoded, "secret": secretInputs.map(MemoryExtraction.looksSecret), "describe": described, "authErrors": authErrors.map { $0.errorDescription ?? "" }, "prompts": prompts,
])

let files = out.appendingPathComponent("files-work", isDirectory: true)
try fm.createDirectory(at: files, withIntermediateDirectories: true)
let consent = ToolConsentStore(directory: files.appendingPathComponent("consent", isDirectory: true))
try await consent.grantAlways(tool: "files.write", threadID: "thread-1")
let memory = MemoryFiles(directory: files.appendingPathComponent("memory", isDirectory: true))
try memory.writeProfile("# About you\n\nName: Ada\n")
try memory.setProfileField("Work", "Designs chips")
try memory.setProfileField("Name", "Ada L.")
try write("files.json", [
    "tool-consent.json": String(decoding: try Data(contentsOf: files.appendingPathComponent("consent/tool-consent.json")), as: UTF8.self),
    "profile": memory.profile(),
    "promptBlock": memory.promptBlock(),
])
try fm.removeItem(at: files)

try write("coverage.json", try await coverage())
let repository = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
try write("codex.json", try await codexWire(fakeServer: repository.appendingPathComponent("Packages/PerryBrain/Tests/PerryBrainTests/Fixtures/fake-codex-app-server.py")))
var described_by_locale: [String: Any] = [:]
for identifier in ["en_US", "en_GB", "de_DE", "fr_FR", "ja_JP"] {
    described_by_locale[identifier] = try describeUnderLocale(identifier)
}
try write("time.json", ["resetTimes": resetTimes, "sampleMinutes": sampleMinutes, "shortTimes": shortTimes(), "describe": described_by_locale])
try write("names.json", Dictionary(uniqueKeysWithValues: nameCorpus.map { ($0, ["tagged": nlTaggerNames($0), "people": personDetails($0)]) }))
