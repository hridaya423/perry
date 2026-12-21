import Foundation
import NaturalLanguage
import PerryCore
@testable import PerryBrain

func partLine(_ part: ModelContentPart) -> String {
    switch part {
    case .text(let text): "text:\(text)"
    case .image(let data, let mimeType): "image:\(mimeType):\(data.count)"
    }
}

func messageLine(_ message: ModelMessage) -> String {
    switch message {
    case .user(let parts): "user[" + parts.map(partLine).joined(separator: "|") + "]"
    case .assistant(let text, let calls):
        "assistant[\(text)|" + calls.map { "\($0.id):\($0.name):\(String(decoding: try! $0.arguments.data(), as: UTF8.self))" }.joined(separator: ",") + "]"
    case .toolResult(let callID, let content, let isError): "tool[\(callID)|\(isError)|" + content.map(partLine).joined(separator: "|") + "]"
    }
}

func requestObject(_ request: ModelRequest) -> [String: Any] {
    [
        "system": request.system,
        "messages": request.messages.map(messageLine),
        "tools": request.tools.map(\.name),
        "tier": "\(request.tier)",
        "maxOutputTokens": request.maxOutputTokens,
    ]
}

func specObject(_ spec: ToolSpec) -> [String: Any] {
    [
        "description": spec.description,
        "schema": String(decoding: try! spec.inputSchema.data(), as: UTF8.self),
        "tier": "\(spec.tier)",
        "surfaces": spec.surfaces.map(\.rawValue).sorted(),
        "readOnly": spec.readOnly,
        "capabilities": spec.requiredCapabilities.rawValue,
    ]
}

func httpObject(_ request: URLRequest) -> [String: Any] {
    [
        "url": request.url?.absoluteString ?? "",
        "method": request.httpMethod ?? "GET",
        "headers": request.allHTTPHeaderFields ?? [:],
        "body": String(decoding: request.httpBody ?? Data(), as: UTF8.self),
    ]
}

final class RecordingProvider: ModelProvider, @unchecked Sendable {
    let id = ProviderID(rawValue: "recording")
    let displayName = "Recording"
    let capabilities: ModelCapabilities = [.tools, .vision, .streaming]
    private let lock = NSLock()
    private var queue: [[ModelEvent]]
    private(set) var requests: [ModelRequest] = []

    init(_ responses: [[ModelEvent]]) { queue = responses }

    func stream(_ request: ModelRequest) -> AsyncThrowingStream<ModelEvent, Error> {
        let events: [ModelEvent] = lock.withLock {
            requests.append(request)
            return queue.isEmpty ? [] : queue.removeFirst()
        }
        return AsyncThrowingStream { continuation in
            for event in events { continuation.yield(event) }
            continuation.finish()
        }
    }

    func warm() async {}
}

struct FixedIntegrations: IntegrationBackend {
    func services() async throws -> [IntegrationService] { [] }
    func perform(service: String, operation: String, arguments: JSONValue) async throws -> JSONValue { .null }
}

final class CapturingTransport: MCPTransport, @unchecked Sendable {
    private let lock = NSLock()
    private(set) var sent: [[String: Any]] = []

    func request(method: String, params: JSONValue?) async throws -> JSONValue {
        lock.withLock { sent.append(["kind": "request", "method": method, "params": (params.map { String(decoding: try! $0.data(), as: UTF8.self) } as Any?) ?? NSNull()]) }
        switch method {
        case "initialize":
            return .object(["protocolVersion": .string("2024-11-05"), "serverInfo": .object(["name": .string("Notes"), "version": .string("2.1")])])
        case "tools/list":
            if params?["cursor"]?.stringValue == nil {
                return .object(["tools": .array([.object(["name": .string("search"), "description": .string("Search notes"), "inputSchema": .object(["type": .string("object")]), "annotations": .object(["readOnlyHint": .bool(true)])])]), "nextCursor": .string("p2")])
            }
            return .object(["tools": .array([.object(["name": .string("delete"), "description": .string(""), "inputSchema": .object(["type": .string("object")])])])])
        default:
            return .object(["content": .array([.object(["type": .string("text"), "text": .string("found 2")])]), "isError": .bool(false)])
        }
    }

    func notify(method: String, params: JSONValue?) async throws {
        lock.withLock { sent.append(["kind": "notify", "method": method, "params": (params.map { String(decoding: try! $0.data(), as: UTF8.self) } as Any?) ?? NSNull()]) }
    }

    func close() async {}
}

struct BridgeDouble: MCPBridge {
    func tools() async throws -> [ToolSpec] {
        [ToolSpec(name: "files.read", description: "Read a file", inputSchema: .object(["type": .string("object")]), tier: .green, readOnly: true),
         ToolSpec(name: "files.trash", description: "Trash a file", inputSchema: .object(["type": .string("object")]), tier: .orange)]
    }

    func call(name: String, arguments: JSONValue) async throws -> ToolResult {
        if name == "boom" { throw MCPError(code: 1, message: "boom") }
        return ToolResult(callID: "x", content: [.text("read \(name)"), .image(data: Data([1, 2, 3]), mimeType: "image/png")], isError: false)
    }
}

final class OAuthPerformer: MCPHTTPPerforming, @unchecked Sendable {
    private let lock = NSLock()
    private(set) var sent: [URLRequest] = []

    func data(for request: URLRequest) async throws -> (HTTPURLResponse, Data) {
        lock.withLock { sent.append(request) }
        let url = request.url!.absoluteString
        let body: String
        var status = 200
        switch url {
        case "https://mcp.example.com/.well-known/oauth-protected-resource/mcp":
            body = #"{"resource":"https://mcp.example.com/mcp","authorization_servers":["https://auth.example.com"],"scopes_supported":["notes.read","notes.write"]}"#
        case "https://auth.example.com/.well-known/oauth-authorization-server":
            body = #"{"issuer":"https://auth.example.com","authorization_endpoint":"https://auth.example.com/authorize?tenant=1","token_endpoint":"https://auth.example.com/token","registration_endpoint":"https://auth.example.com/register","code_challenge_methods_supported":["S256"],"authorization_response_iss_parameter_supported":true}"#
        case "https://auth.example.com/register":
            body = #"{"client_id":"client-123","token_endpoint_auth_method":"none"}"#
        case "https://auth.example.com/token":
            body = #"{"access_token":"at-1","refresh_token":"rt-1","expires_in":3600,"token_type":"Bearer"}"#
        default:
            status = 404
            body = "{}"
        }
        return (HTTPURLResponse(url: request.url!, statusCode: status, httpVersion: "HTTP/1.1", headerFields: [:])!, Data(body.utf8))
    }

    func lines(for request: URLRequest) async throws -> (HTTPURLResponse, AsyncThrowingStream<String, Error>) {
        throw URLError(.unsupportedURL)
    }
}

final class CallbackAgent: MCPAuthorizationUserAgent, @unchecked Sendable {
    private(set) var authorizationURL: URL?

    func authorize(_ makeURL: @Sendable (URL) async throws -> URL) async throws -> URL {
        let url = try await makeURL(URL(string: "http://127.0.0.1:53682/callback")!)
        authorizationURL = url
        let state = URLComponents(url: url, resolvingAgainstBaseURL: false)!.queryItems!.first { $0.name == "state" }!.value!
        return URL(string: "http://127.0.0.1:53682/callback?code=code-1&state=\(state)&iss=https%3A%2F%2Fauth.example.com")!
    }
}

func normalizedOAuth(_ text: String) -> String {
    var text = text
    for name in ["state", "code_challenge", "code_verifier"] {
        text = text.replacingOccurrences(of: "\(name)=[A-Za-z0-9_-]+", with: "\(name)=<\(name)>", options: .regularExpression)
    }
    return text
}

func coverage() async throws -> [String: Any] {
    var result: [String: Any] = [:]

    let scratch = FileManager.default.temporaryDirectory.appendingPathComponent("swift-golden-coverage-\(UUID().uuidString)", isDirectory: true)
    try FileManager.default.createDirectory(at: scratch, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: scratch) }
    let workspace = scratch.appendingPathComponent("workspace", isDirectory: true)
    try FileManager.default.createDirectory(at: workspace, withIntermediateDirectories: true)
    var executors: [any ToolExecutor] = FileToolExecutors.make(backend: try LocalWorkspaceFiles(root: workspace))
    executors += MemoryToolExecutors.make(files: MemoryFiles(directory: scratch.appendingPathComponent("memory")), pronunciations: PronunciationStore(directory: scratch.appendingPathComponent("pronunciation")))
    executors += IntegrationToolExecutors.make(backend: FixedIntegrations())
    executors += PerryToolExecutors.make(store: PerryStore(directory: scratch.appendingPathComponent("perrys")))
    var specs: [String: Any] = [:]
    for executor in executors { specs[executor.spec.name] = specObject(executor.spec) }
    result["toolSpecs"] = specs

    let elements = [
        ObservedElement(id: "a", role: "AXButton", label: "Send", frame: .zero, windowID: 7),
        ObservedElement(id: "b", role: "AXTextField", label: "To \"Ada\"", frame: .zero, windowID: 7),
    ]
    result["talkPrompt"] = [
        "full": TalkPrompt.context(index: ElementIndex(elements: elements), memory: "Lives in Paris", skill: "Skill: send mail"),
        "empty": TalkPrompt.context(index: ElementIndex(elements: [])),
        "memoryOnly": TalkPrompt.context(index: ElementIndex(elements: []), memory: "Likes tea", skill: ""),
    ]

    let turnCases: [[ModelMessage]] = [
        [.user([.text("Hi")])],
        [.user([.text("What is this?")]), .assistant(text: "A chart.", toolCalls: []), .toolResult(callID: "c", content: [.text("x")], isError: false), .user([.text("And now?"), .image(data: Data([1, 2]), mimeType: "image/png")])],
        [.assistant(text: "", toolCalls: []), .user([.text("")]), .user([.text("Last")])],
    ]
    result["agentTurnPrompt"] = turnCases.map { messages -> [String: Any] in
        let prompt = AgentTurnPrompt(messages)
        return ["earlier": prompt.earlier ?? NSNull(), "latest": prompt.latest.map(partLine)]
    }

    let store = ThreadStore(directory: scratch.appendingPathComponent("threads"))
    let long = PerryThread(turns: (0..<10).map { .init(question: "Question \($0): " + String(repeating: "q", count: 190), answer: String(repeating: "a", count: 200)) })
    _ = try await store.upsert(long)
    let begun = try await store.beginTurn(to: long.id, question: "Continue")
    let summarizer = RecordingProvider(Array(repeating: [.textDelta("Condensed."), .done(.endTurn)], count: 20))
    _ = try await ConversationContext.prepare(thread: begun, question: "Continue", runID: begun.pendingTurn!.id, store: store, provider: summarizer, historyByteLimit: 2_048)
    let summary = summarizer.requests.first!
    let summaryText: String = { if case .user(let parts) = summary.messages.first!, case .text(let text) = parts.first! { return text }; return "" }()
    result["summaryRequest"] = [
        "system": summary.system,
        "maxOutputTokens": summary.maxOutputTokens,
        "tier": "\(summary.tier)",
        "messagePrefix": String(summaryText.prefix(while: { $0 != "{" })),
        "messageCount": summary.messages.count,
        "tools": summary.tools.count,
    ]

    let scope = MCPScope(socketPath: "/tmp/perry-mcp.sock", token: "t0k", close: {})
    result["claude"] = [
        "base": ClaudeCodeProvider.baseArguments(system: "Be brief.", model: "claude-sonnet-5-5", effort: ClaudeCodeProvider.effort(for: .deep)),
        "bare": ClaudeCodeProvider.baseArguments(system: "", model: nil),
        "fastEffort": ClaudeCodeProvider.effort(for: .fast),
        "tools": ClaudeCodeProvider.toolArguments(helper: URL(fileURLWithPath: "/Apps/Perry.app/Contents/MacOS/perry-mcp"), scope: scope, wireNames: ["files_read": "files.read", "screen_observe": "screen.observe"]),
        "input": String(decoding: try ClaudeCodeProvider.inputLine(for: turnCases[1]), as: UTF8.self),
        "inputSingle": String(decoding: try ClaudeCodeProvider.inputLine(for: turnCases[0]), as: UTF8.self),
    ]

    let ledger = AcpToolCallLedger()
    ledger.allow(["files_read"])
    ledger.record(.object(["toolCallId": .string("p1"), "kind": .string("other"), "title": .string("perry: files_read")]))
    ledger.record(.object(["toolCallId": .string("e1"), "kind": .string("edit"), "title": .string("Edit file")]))
    func permission(_ id: String) -> JSONValue {
        .object([
            "toolCall": .object(["toolCallId": .string(id)]),
            "options": .array([
                .object(["optionId": .string("allow"), "kind": .string("allow_once")]),
                .object(["optionId": .string("reject"), "kind": .string("reject_once")]),
            ]),
        ])
    }
    result["acp"] = [
        "prompt": String(decoding: try JSONValue.array(AcpAgentProvider.prompt(turnCases[1], system: "Be brief.", images: false)).data(), as: UTF8.self),
        "promptImages": String(decoding: try JSONValue.array(AcpAgentProvider.prompt(turnCases[1], system: "", images: true)).data(), as: UTF8.self),
        "server": String(decoding: try AcpAgentProvider.perryServer(helper: URL(fileURLWithPath: "/Apps/Perry.app/Contents/MacOS/perry-mcp"), scope: scope).data(), as: UTF8.self),
        "permissionPerry": String(decoding: try AcpAgentProvider.permissionOutcome(permission("p1"), ledger: ledger).data(), as: UTF8.self),
        "permissionOwn": String(decoding: try AcpAgentProvider.permissionOutcome(permission("e1"), ledger: ledger).data(), as: UTF8.self),
        "readOnlyMode": (AcpAgentProvider.readOnlyMode(.object(["modes": .object(["availableModes": .array([.object(["id": .string("code")]), .object(["id": .string("plan")]), .object(["id": .string("ask")])])])])) as Any?) ?? NSNull(),
    ]

    result["grounder"] = [
        "system": ClickGrounder.systemPrompt,
        "body": String(decoding: try ClickGrounder.requestBody(description: "the blue Send button", jpeg: Data([0xFF, 0xD8, 0xFF, 1, 2]), temperature: 0.2).data(), as: UTF8.self),
    ]

    let transport = CapturingTransport()
    let connector = MCPConnector(transport: transport, clientVersion: "1.4.0")
    _ = try await connector.initialize()
    let mcpExecutors = try await connector.makeExecutors(tierOverrides: ["delete": .red])
    _ = try await connector.listTools()
    _ = try await connector.callTool(name: "search", arguments: JSONValue.object(["q": JSONValue.string("plan")]))
    result["mcpClient"] = [
        "sent": transport.sent,
        "specs": Dictionary(uniqueKeysWithValues: mcpExecutors.map { ($0.spec.name, specObject($0.spec)) }),
    ]

    let server = MCPServer(bridge: BridgeDouble(), version: "9.9")
    var served: [String: Any] = [:]
    let serverLines = [
        #"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
        #"{"jsonrpc":"2.0","id":"s","method":"tools/list"}"#,
        #"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"files.read","arguments":{"path":"a"}}}"#,
        #"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"boom"}}"#,
        #"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{}}"#,
        #"{"jsonrpc":"2.0","id":6,"method":"nope"}"#,
        #"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        #"{"jsonrpc":"2.0","id":7,"method":"ping"}"#,
        #"{"jsonrpc":"2.0","id":8,"method":"resources/list"}"#,
        #"{"jsonrpc":"2.0","id":9,"method":"resources/templates/list"}"#,
        #"{"jsonrpc":"2.0","id":10,"method":"prompts/list"}"#,
        #"{"jsonrpc":"2.0","id":11,"method":"logging/setLevel"}"#,
        "not json",
    ]
    for (index, line) in serverLines.enumerated() {
        served["\(index)"] = await server.handle(line) ?? NSNull()
    }
    result["mcpServer"] = served

    let performer = OAuthPerformer()
    let agent = CallbackAgent()
    let authorizer = MCPAuthorizer(userAgent: agent, performer: performer, now: { Date(timeIntervalSince1970: 1_800_000_000) })
    let credential = try await authorizer.signIn(resource: URL(string: "https://mcp.example.com/mcp")!, challenge: MCPAuthChallenge(scope: "notes.read"))
    result["oauth"] = [
        "requests": performer.sent.map { request -> [String: Any] in
            var object = httpObject(request)
            object["body"] = normalizedOAuth(object["body"] as! String)
            return object
        },
        "authorizationURL": normalizedOAuth(agent.authorizationURL!.absoluteString),
        "credential": [
            "accessToken": credential.accessToken, "refreshToken": (credential.refreshToken as Any?) ?? NSNull(),
            "expiresAt": (credential.expiresAt?.timeIntervalSince1970 as Any?) ?? NSNull(), "clientID": credential.clientID,
            "issuer": credential.issuer, "tokenEndpoint": credential.tokenEndpoint.absoluteString,
            "resource": credential.resource, "scope": (credential.scope as Any?) ?? NSNull(),
        ],
        "tokenRequests": [
            "basic": httpObject(OAuthTokenRequest.make(to: URL(string: "https://auth.example.com/token")!, auth: .basicSecret, clientID: "id", clientSecret: "s3cret", fields: [("grant_type", "refresh_token"), ("refresh_token", "r t")])),
            "form": httpObject(OAuthTokenRequest.make(to: URL(string: "https://auth.example.com/token")!, auth: .formSecret, clientID: "id", clientSecret: "s3cret", fields: [("grant_type", "authorization_code"), ("code", "a/b+c")])),
            "pkce": httpObject(OAuthTokenRequest.make(to: URL(string: "https://auth.example.com/token")!, auth: .pkce, clientID: "id", clientSecret: "", fields: [("grant_type", "authorization_code")])),
        ],
    ]

    let probeProvider = RecordingProvider([
        [.textDelta("PERRY_READY"), .done(.endTurn)],
        [.textDelta("4721"), .done(.endTurn)],
        [.toolCall(ToolCall(id: "p", name: "perry_capability_check", arguments: .object(["value": .string("test")]))), .done(.toolUse)],
        [.textDelta("ok"), .done(.endTurn)],
    ])
    _ = try? await ModelCapabilityProbe(provider: probeProvider).run(image: Data([0x89, 0x50, 0x4E, 0x47]), expectedImageText: "4721")
    result["probe"] = probeProvider.requests.map { request -> [String: Any] in
        var object = requestObject(request)
        object["toolSpecs"] = request.tools.map(specObject)
        return object
    }

    let discovered = DiscoveryRecorder()
    let discovery = LocalServerDiscovery(timeout: 0.3, fetch: { request in
        discovered.append(request)
        let url = request.url!.absoluteString
        let body: String
        if url.hasSuffix("/api/tags") { body = #"{"models":[{"name":"llama3:8b"}]}"# }
        else if url.hasSuffix("/v1/models") { body = #"{"data":[{"id":"qwen-7b"}]}"# }
        else if url.hasSuffix("/api/show") { body = #"{"model_info":{"llama.context_length":8192}}"# }
        else { body = "{}" }
        return (Data(body.utf8), HTTPURLResponse(url: request.url!, statusCode: 200, httpVersion: nil, headerFields: [:])!)
    })
    let models = await discovery.discover()
    for model in models { _ = try? await discovery.loadedContextWindow(for: model) }
    result["discovery"] = [
        "requests": discovered.requests.map(httpObject).sorted { ($0["url"] as! String, $0["body"] as! String) < ($1["url"] as! String, $1["body"] as! String) },
        "models": models.map { "\($0.server)|\($0.baseURL.absoluteString)|\($0.name)" }.sorted(),
    ]

    var presetRequests: [String: Any] = [:]
    for preset in ProviderPreset.all where preset.baseURL != nil {
        let capture = Capture()
        _ = await run(provider(preset.id, capture), wireRequest)
        if let sent = capture.requests.first { presetRequests[preset.id] = httpObject(sent) }
    }
    result["presets"] = presetRequests

    return result
}

final class DiscoveryRecorder: @unchecked Sendable {
    private let lock = NSLock()
    private var list: [URLRequest] = []
    func append(_ request: URLRequest) { lock.withLock { list.append(request) } }
    var requests: [URLRequest] { lock.withLock { list } }
}

func codexWire(fakeServer: URL) async throws -> [String] {
    let root = FileManager.default.temporaryDirectory.appendingPathComponent("swift-golden-codex-\(UUID().uuidString)", isDirectory: true)
    defer { try? FileManager.default.removeItem(at: root) }
    let log = root.appendingPathComponent("log.jsonl")
    try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
    let process = CodexAppServerProcess(
        configuration: CodexAppServerConfiguration(
            binaryURL: URL(fileURLWithPath: "/usr/bin/python3"),
            codexHome: root.appendingPathComponent("codex-home", isDirectory: true),
            workingDirectory: root.appendingPathComponent("work", isDirectory: true),
            processArguments: ["-u", fakeServer.path],
            extraEnvironment: ["SCENARIO": "b", "FAKE_LOG": log.path]
        ),
        sleeps: { _ in }
    )
    let codex = CodexAppServerProvider(process: process, models: { BrainModelDefaults(fast: "gpt-fast", deep: "gpt-deep") })
    let request = ModelRequest(system: "Be brief.", messages: [.user([.text("Earlier")]), .assistant(text: "Sure.", toolCalls: []), .user([.text("Hello")])], tools: [weather], tier: .deep, conversationKey: "thread-9")
    for try await _ in codex.stream(request) {}
    await process.terminate()
    let lines = (try? String(contentsOf: log, encoding: .utf8)) ?? ""
    return lines.split(separator: "\n").map { line in
        String(line)
            .replacingOccurrences(of: root.appendingPathComponent("codex-home").path, with: "$CODEX_HOME")
            .replacingOccurrences(of: root.appendingPathComponent("work").path, with: "$WORK")
            .replacingOccurrences(of: root.path, with: "$ROOT")
    }
}

let timeLocales = [
    "en_US", "en_GB", "en_AU", "en_CA", "en_IN", "en_IE", "en_NZ", "en_ZA", "en_SG", "de_DE", "de_AT", "de_CH", "fr_FR", "fr_CA",
    "es_ES", "es_MX", "es_US", "it_IT", "pt_BR", "pt_PT", "nl_NL", "sv_SE", "da_DK", "nb_NO", "fi_FI", "pl_PL", "cs_CZ", "sk_SK",
    "hu_HU", "ro_RO", "ru_RU", "uk_UA", "tr_TR", "el_GR", "he_IL", "ar_EG", "ar_SA", "hi_IN", "bn_IN", "ta_IN", "ja_JP", "ko_KR",
    "zh_CN", "zh_TW", "zh_HK", "th_TH", "vi_VN", "id_ID", "ms_MY", "fil_PH", "ca_ES", "hr_HR", "sl_SI", "lt_LT", "lv_LV", "et_EE",
    "is_IS", "ga_IE", "cy_GB", "eu_ES", "gl_ES", "fa_IR", "ur_PK", "sw_KE", "af_ZA", "mr_IN", "te_IN", "kn_IN", "ml_IN", "gu_IN",
]
let resetTimes: [Double] = [1_800_000_300, 1_800_047_100]

let sampleMinutes: [Int] = (0..<24).flatMap { [$0 * 60, $0 * 60 + 5] } + [12 * 60 + 30, 23 * 60 + 59]

func shortTimes() -> [String: Any] {
    var table: [String: Any] = [:]
    for identifier in timeLocales {
        let locale = Locale(identifier: identifier)
        let formatter = DateFormatter()
        formatter.locale = locale
        formatter.timeZone = TimeZone(identifier: "UTC")
        formatter.dateStyle = .none
        formatter.timeStyle = .short
        let periods = DateFormatter()
        periods.locale = locale
        periods.timeZone = TimeZone(identifier: "UTC")
        periods.dateFormat = "B"
        let digits = NumberFormatter()
        digits.locale = locale
        table[identifier] = [
            "pattern": formatter.dateFormat ?? "",
            "am": formatter.amSymbol ?? "",
            "pm": formatter.pmSymbol ?? "",
            "zero": digits.string(from: 0) ?? "0",
            "dayPeriods": (0..<24).flatMap { hour in [0, 1].map { periods.string(from: Date(timeIntervalSince1970: Double(hour * 3600 + $0 * 60))) } },
            "samples": sampleMinutes.map { formatter.string(from: Date(timeIntervalSince1970: Double($0 * 60))) },
            "times": resetTimes.map { formatter.string(from: Date(timeIntervalSince1970: $0)) },
        ]
    }
    return table
}

func describedResetTimes() -> [String] {
    resetTimes.map { AgentLoop.describe(ModelProviderError(kind: .rateLimited(resetAt: Date(timeIntervalSince1970: $0)), provider: ProviderID(rawValue: "openai"), message: "raw")) }
}

func describeUnderLocale(_ identifier: String) throws -> [String] {
    let process = Process()
    process.executableURL = URL(fileURLWithPath: CommandLine.arguments[0])
    process.arguments = ["--describe-reset-times", "-AppleLocale", identifier, "-AppleLanguages", "(en)"]
    process.environment = ["TZ": "UTC", "HOME": NSHomeDirectory()]
    let pipe = Pipe()
    process.standardOutput = pipe
    try process.run()
    let data = pipe.fileHandleForReading.readDataToEndOfFile()
    process.waitUntilExit()
    return try JSONSerialization.jsonObject(with: data) as! [String]
}

let nameCorpus = [
    "Tell Sarah Johnson that hridya will join the call.",
    "Sarah called about the venue.",
    "Can you find the number for Priya Patel?",
    "Priya Patel, priya@example.com",
    "Can you forward this to Michael and Jennifer Lopez?",
    "Book a table for Dr. Okafor at seven.",
    "Remind me that Emily's flight lands at 6.",
    "Send the draft to Mark Thompson today.",
    "Send the draft to Mark today.",
    "Open Figma, export at 2x, then set the meeting for 2026-10-26 at 3:30.",
    "Will you mark the May invoices as paid?",
    "Grace period ends in June; hope that helps.",
    "Move the Brown Street files into New York Projects.",
    "Apple released a new Mac.",
    "Tell me the weather.",
    "Ask Wei Zhang and Arjun Mehta to review the deck.",
    "Email Olga Ivanova about the contract.",
    "Did Hridya reply from hridya@example.com?",
    "Lunch with Carlos Garcia and Fatima Al-Sayed on Friday.",
    "Schedule a call with Yuki Tanaka next week.",
    "Invite Kwame Mensah to the design review.",
    "Thank Siobhan O'Brien for the notes.",
    "Ping Jürgen Müller when the build finishes.",
    "Call Mom tonight.",
    "Let Alex know the meeting moved.",
    "Jordan and Taylor are out on Monday.",
    "The report from Microsoft Research is due.",
    "Paris Hilton stayed at the Hilton in Paris.",
    "Washington signed the bill in Washington.",
    "Visit Victoria Station before noon.",
]

func nlTaggerNames(_ text: String) -> [String] {
    let tagger = NLTagger(tagSchemes: [.nameType])
    tagger.string = text
    var words: [String] = []
    tagger.enumerateTags(in: text.startIndex..<text.endIndex, unit: .word, scheme: .nameType, options: [.omitWhitespace, .omitPunctuation, .joinNames]) { tag, range in
        if tag == .personalName { words.append(String(text[range])) }
        return true
    }
    return words
}

func personDetails(_ text: String) -> [String] {
    PersonalDetails.find(in: text, knownNames: []).filter { $0.kind == .person }.map { String(text[$0.range]) }
}
