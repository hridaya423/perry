import Foundation
import PerryCore
@testable import PerryRuntimes

let out = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
let fm = FileManager.default
try? fm.removeItem(at: out)
try fm.createDirectory(at: out, withIntermediateDirectories: true)

func write(_ name: String, _ data: Data) throws {
    try data.write(to: out.appendingPathComponent(name))
}

func json(_ object: Any) throws -> Data {
    try JSONSerialization.data(withJSONObject: object, options: [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes])
}

func outcome(_ error: Error) -> String {
    switch error {
    case let error as ExecutablePlanError: return "plan:\(error)"
    case let error as ExecutionApprovalError: return "approval:\(error)"
    case is DecodingError: return "decoding"
    default: return "other:\(error)"
    }
}

let tricky = "a/b \"q\" \\ tab\t nl\n cr\r bs\u{8} ff\u{c} c1\u{1} us\u{1f} del\u{7f} ls\u{2028} ps\u{2029} é e\u{301} 😀"
let workspace = URL(fileURLWithPath: "/nonexistent-perry/plan fixture/ws", isDirectory: true)
let window = ExecutableAction.WindowIdentity(bundleID: "Com.Example.Editor", processID: 123, windowID: 456, connectionGeneration: 7)
let codex = ExecutableAction.ExecutableIdentity(
    path: URL(fileURLWithPath: "/opt/perry/codex"), version: "fixture-1", sha256: String(repeating: "a", count: 64)
)

let families: [(String, ExecutableAction.Operation, ExecutableAction.Postcondition)] = [
    ("create-file", .transform(workspace: workspace, command: .createUTF8File(path: "reports/report.txt", contents: tricky)), .fileContents(tricky)),
    ("create-directory", .transform(workspace: workspace, command: .createDirectory(path: "reports")), .directoryExists),
    ("rename", .transform(workspace: workspace, command: .rename(path: "old.txt", destination: "new.txt")), .renamedItem(device: 16_777_234, inode: 18_446_744_073_709_551_615)),
    ("trash", .transform(workspace: workspace, command: .moveToTrash(path: "discard.txt")), .trashedItem(device: 1, inode: 43)),
    ("restore", .transform(workspace: workspace, command: .restoreFromTrash(entryName: "discard 2.txt", destination: "discard.txt")), .renamedItem(device: 1, inode: 44)),
    ("type-text", .computer(window: window, command: .typeText(tricky, target: .accessibilityID("editor"))), .elementValue(tricky)),
    ("click", .computer(window: window, command: .click(.windowPixels(x: 12.5, y: 0.1))), .visualChange(baselineSHA256: String(repeating: "b", count: 64))),
    ("right-click", .computer(window: window, command: .rightClick(.windowPixels(x: 1e-05, y: 1e+16))), .visualChange(baselineSHA256: String(repeating: "c", count: 64))),
    ("double-click", .computer(window: window, command: .doubleClick(.accessibilityID("document"))), .visualChange(baselineSHA256: String(repeating: "d", count: 64))),
    ("scroll", .computer(window: window, command: .scroll(direction: .down, amount: 3, unit: .page, target: nil)), .visualChange(baselineSHA256: String(repeating: "e", count: 64))),
    ("press-key", .computer(window: window, command: .pressKey("tab", modifiers: [.shift, .option], target: .accessibilityID("field"))), .visualChange(baselineSHA256: String(repeating: "f", count: 64))),
    ("hotkey", .computer(window: window, command: .hotkey(key: "s", modifiers: [.command, .shift, .control, .function], target: nil)), .visualChange(baselineSHA256: String(repeating: "0", count: 64))),
    ("drag", .computer(window: window, command: .drag(from: .windowPixels(x: 0, y: 0), to: .windowPixels(x: 110, y: 220.75), durationMilliseconds: 250, steps: 12)), .visualChange(baselineSHA256: String(repeating: "1", count: 64))),
    ("slack", .integration(accountID: "workspace-one:user-two", command: .slackSendMessage(channelID: "C123", text: tricky)), .integrationResource(identifier: "message-123", expectedText: tricky)),
    ("notion-create", .integration(accountID: "acct", command: .notionCreatePage(parentID: "parent", title: "e\u{301}")), .integrationResource(identifier: "page", expectedText: "e\u{301}")),
    ("notion-update", .integration(accountID: "acct", command: .notionUpdatePage(pageID: "page", title: "Updated")), .integrationResource(identifier: "page", expectedText: "Updated")),
    ("notion-append", .integration(accountID: "acct", command: .notionAppendBlock(blockID: "block", text: "line one\nline two")), .integrationResource(identifier: "block", expectedText: "line two")),
    ("linear", .integration(accountID: "acct", command: .linearUpdateIssue(issueID: "issue", title: "Updated")), .integrationResource(identifier: "issue", expectedText: "Updated")),
    ("coding-task", .shell(workspace: workspace, executable: codex, confinement: .workspaceReadWrite, command: .codingTask(runtimeID: "codex", prompt: "Write exactly: \(tricky)")), .workspaceFileContents(path: "generated.txt", contents: tricky)),
    ("registered-command", .shell(workspace: workspace, executable: codex, confinement: .workspaceReadOnly, command: .registeredCommand(arguments: ["--inspect", "a file.txt", ""])), .workspaceFileContents(path: "report.txt", contents: "Exact\r\n")),
    ("ask", .askUser(prompt: tricky, choices: ["Monthly", "Annual", "e\u{301}"]), .answered),
]

var digests: [String: String] = [:]
var policies: [String: Any] = [:]
var actions: [ExecutableAction] = []
for (index, (name, operation, postcondition)) in families.enumerated() {
    let timeout: TimeInterval = [30, 0.5, 600.25, 1e-05, 12_345_678.9, 3600][index % 6]
    let idempotency: IdempotencyPolicy = operation.policy.reversible ? [.idempotent, .nonIdempotent, .keyed("key-\(index)")][index % 3] : .nonIdempotent
    let action = try ExecutableAction(
        id: ActionID(name), summary: "Fixture \(name)", timeout: timeout,
        approvalRequirement: .action, idempotency: idempotency,
        operation: operation, postcondition: postcondition
    )
    actions.append(action)
    let single = try PerryRuntimes.ExecutionPlan(
        planID: UUID(uuidString: String(format: "00000000-0000-4000-8000-%012d", index))!,
        taskID: TaskID("task-\(name)"), goal: "Goal \(name)", actions: [action],
        requestedScopes: operation.requiredScopes
    )
    try write("plan-\(name).json", try single.canonicalData())
    digests[name] = try single.approvalDigest()
    let policy = operation.policy
    policies[name] = [
        "kind": operation.kind.rawValue,
        "trustTier": "\(policy.trustTier)",
        "minimumApproval": "\(policy.minimumApproval)",
        "reversible": policy.reversible,
        "claims": policy.claims.map { claim -> String in
            switch claim {
            case .workspace(let url): return "workspace:\(url.absoluteString)"
            case .application(let bundleID): return "application:\(bundleID)"
            case .integration(let accountID): return "integration:\(accountID)"
            }
        }.sorted(),
    ]
}
let everything = try PerryRuntimes.ExecutionPlan(
    planID: UUID(uuidString: "11111111-2222-4333-8444-555555555555")!,
    taskID: TaskID("every-family"), goal: tricky, actions: actions,
    requestedScopes: Set(actions.flatMap { $0.operation.requiredScopes })
)
try write("plan-every-family.json", try everything.canonicalData())
digests["every-family"] = try everything.approvalDigest()
try write("digests.json", try json(digests))
try write("policies.json", try json(policies))

let canonicalObject = try JSONSerialization.jsonObject(with: everything.canonicalData()) as! [String: Any]
func mutated(_ change: (inout [String: Any]) -> Void) -> Data {
    var value = canonicalObject
    change(&value)
    return try! JSONSerialization.data(withJSONObject: value, options: [.sortedKeys, .withoutEscapingSlashes])
}
func mutatedAction(_ index: Int, _ change: @escaping (inout [String: Any]) -> Void) -> Data {
    mutated { value in
        var actions = value["actions"] as! [[String: Any]]
        change(&actions[index])
        value["actions"] = actions
    }
}
var decodeCases: [(String, Data)] = [
    ("canonical", try everything.canonicalData()),
    ("unknown-plan-field", mutated { $0["unrecognizedEffect"] = "shell" }),
    ("two-unknown-plan-fields", mutated { $0["zeta"] = 1; $0["alpha"] = 2 }),
    ("schema-99", mutated { $0["schemaVersion"] = 99 }),
    ("schema-string", mutated { $0["schemaVersion"] = "1" }),
    ("schema-float", mutated { $0["schemaVersion"] = 1.0 }),
    ("empty-task", mutated { $0["taskID"] = "" }),
    ("blank-goal", mutated { $0["goal"] = " \n" }),
    ("unknown-scope", mutated { $0["requestedScopes"] = ["unknown"] }),
    ("missing-scope", mutated { $0["requestedScopes"] = ["computerControl"] }),
    ("no-actions", mutated { $0["actions"] = [] }),
    ("lowercase-plan-id", mutated { $0["planID"] = "11111111-2222-4333-8444-555555555555".lowercased() }),
    ("plan-id-no-dashes", mutated { $0["planID"] = "11111111222243338444555555555555" }),
    ("missing-plan-id", mutated { $0.removeValue(forKey: "planID") }),
    ("null-goal", mutated { $0["goal"] = NSNull() }),
    ("duplicate-action-id", mutatedAction(1) { $0["id"] = "create-file" }),
    ("unknown-action-field", mutatedAction(0) { $0["unrecognizedEffect"] = "shell" }),
    ("unknown-operation", mutatedAction(0) { $0["operation"] = ["delegateAutonomously": ["prompt": "anything"]] }),
    ("two-operations", mutatedAction(0) { $0["operation"] = ["askUser": ["prompt": "p", "choices": []], "transform": [:]] }),
    ("extra-operation-field", mutatedAction(20) { $0["operation"] = ["askUser": ["prompt": "Continue?", "choices": ["a"], "shell": "unexpected"]] }),
    ("extra-postcondition-field", mutatedAction(20) { $0["postcondition"] = ["answered": ["unrecognizedEvidence": true]] }),
    ("timeout-zero", mutatedAction(0) { $0["timeout"] = 0 }),
    ("timeout-negative", mutatedAction(0) { $0["timeout"] = -1 }),
    ("timeout-string", mutatedAction(0) { $0["timeout"] = "30" }),
    ("timeout-integer", mutatedAction(0) { $0["timeout"] = 45 }),
    ("blank-summary", mutatedAction(0) { $0["summary"] = "  " }),
    ("approval-none", mutatedAction(1) { $0["approvalRequirement"] = "none" }),
    ("approval-plan-on-trash", mutatedAction(3) { $0["approvalRequirement"] = "plan" }),
    ("traversal-path", mutatedAction(0) { action in
        var operation = action["operation"] as! [String: Any]
        var transform = operation["transform"] as! [String: Any]
        transform["command"] = ["createUTF8File": ["path": "../secret", "contents": tricky]]
        operation["transform"] = transform
        action["operation"] = operation
    }),
    ("grapheme-traversal-path", mutatedAction(1) { action in
        var operation = action["operation"] as! [String: Any]
        var transform = operation["transform"] as! [String: Any]
        transform["command"] = ["createDirectory": ["path": "../\u{301}x"]]
        operation["transform"] = transform
        action["operation"] = operation
    }),
    ("wrong-postcondition", mutatedAction(1) { $0["postcondition"] = ["answered": [:]] }),
    ("float-device", mutatedAction(2) { $0["postcondition"] = ["renamedItem": ["device": 1.0, "inode": 2]] }),
    ("fractional-device", mutatedAction(2) { $0["postcondition"] = ["renamedItem": ["device": 1.5, "inode": 2]] }),
    ("negative-inode", mutatedAction(2) { $0["postcondition"] = ["renamedItem": ["device": 1, "inode": -2]] }),
    ("bad-sha", mutatedAction(6) { $0["postcondition"] = ["visualChange": ["baselineSHA256": "xyz"]] }),
    ("negative-pixels", mutatedAction(6) { action in
        var operation = action["operation"] as! [String: Any]
        var computer = operation["computer"] as! [String: Any]
        computer["command"] = ["click": ["_0": ["windowPixels": ["x": -1, "y": 0]]]]
        operation["computer"] = computer
        action["operation"] = operation
    }),
    ("unknown-key", mutatedAction(10) { action in
        var operation = action["operation"] as! [String: Any]
        var computer = operation["computer"] as! [String: Any]
        computer["command"] = ["pressKey": ["_0": "f13", "modifiers": [], "target": NSNull()]]
        operation["computer"] = computer
        action["operation"] = operation
    }),
    ("not-json", Data("not json".utf8)),
    ("array", Data("[]".utf8)),
]
var decodeResults: [[String: String]] = []
for (name, data) in decodeCases {
    try write("decode-\(name).json", data)
    let result: String
    do {
        let plan = try JSONDecoder().decode(PerryRuntimes.ExecutionPlan.self, from: data)
        result = "ok:" + String(decoding: try plan.canonicalData(), as: UTF8.self)
    } catch {
        result = outcome(error)
    }
    decodeResults.append(["name": name, "result": result])
}
try write("decode-results.json", try json(decodeResults))

for action in actions.prefix(3) {
    try write("action-\(action.id.rawValue).json", try JSONEncoder().encode(action))
}

let grantDate = Date(timeIntervalSinceReferenceDate: 784_000_000.125)
let planScoped = try ExecutableAction(
    id: "plan-scoped", summary: "Create reports", approvalRequirement: .plan,
    operation: .transform(workspace: workspace, command: .createDirectory(path: "reports")), postcondition: .directoryExists
)
let grantPlan = try PerryRuntimes.ExecutionPlan(
    planID: UUID(uuidString: "22222222-2222-4333-8444-555555555555")!, taskID: "grants", goal: "Grant fixture",
    actions: [actions.last!, planScoped], requestedScopes: [.workspaceWrite]
)
try write("plan-grants.json", try grantPlan.canonicalData())
var grantFiles: [String] = []
for (name, scope) in [("action", ExecutionApprovalGrant.Scope.action("ask")), ("plan", .plan)] {
    let grant = try ExecutionApprovalGrant(plan: grantPlan, scope: scope, issuedAt: grantDate, expiresAt: grantDate.addingTimeInterval(120.5))
    try write("grant-\(name).json", try JSONEncoder().encode(grant))
    grantFiles.append("grant-\(name).json")
}
let legacyGrant = """
{"id":"AAAAAAAA-BBBB-4CCC-8DDD-EEEEEEEEEEEE","taskID":"grants","planID":"22222222-2222-4333-8444-555555555555","planDigest":"\(try grantPlan.approvalDigest())","scope":{"plan":{}},"issuedAt":784000000.125}
"""
try write("grant-legacy.json", Data(legacyGrant.utf8))
let legacyDecoded = try JSONDecoder().decode(ExecutionApprovalGrant.self, from: Data(legacyGrant.utf8))
try write("grant-legacy-reencoded.json", try JSONEncoder().encode(legacyDecoded))

let receiptPlanID = UUID(uuidString: "12345678-90AB-4DEF-8234-567890ABCDEF")!
let effects: [(String, WorkspaceFileExecutionEffect)] = [
    ("created-file", .createdFile(path: "reports/report.txt", byteCount: 42)),
    ("created-directory", .createdDirectory(path: "reports/2026")),
    ("renamed", .renamed(source: "a.txt", destination: "b.txt", device: 16_777_234, inode: 18_446_744_073_709_551_615)),
    ("trashed", .trashed(source: "a.txt", entryName: "a 2.txt", device: 1, inode: 2)),
    ("restored", .restored(source: "a.txt", entryName: "a 2.txt", device: 1, inode: 2)),
    ("legacy", .legacy(path: "notes.txt", byteCount: 5)),
]
for (name, effect) in effects {
    let receipt = WorkspaceFileExecutionReceipt(planID: receiptPlanID, actionID: "write", planDigest: String(repeating: "a", count: 64), effect: effect)
    try write("receipt-\(name).json", try JSONEncoder().encode(receipt))
}
let receiptInputs: [(String, String)] = [
    ("legacy-input", #"{"planID":"12345678-90AB-4DEF-8234-567890ABCDEF","actionID":"write","planDigest":"d","path":"notes.txt","byteCount":5}"#),
    ("mixed-input", #"{"planID":"12345678-90AB-4DEF-8234-567890ABCDEF","actionID":"write","planDigest":"d","path":"notes.txt","effect":{"createdDirectory":{"path":"x"}}}"#),
    ("missing-effect-input", #"{"planID":"12345678-90AB-4DEF-8234-567890ABCDEF","actionID":"write","planDigest":"d"}"#),
    ("unsafe-entry-input", #"{"planID":"12345678-90AB-4DEF-8234-567890ABCDEF","actionID":"write","planDigest":"d","effect":{"trashed":{"source":"a","entryName":"../x","device":1,"inode":2}}}"#),
    ("negative-bytes-input", #"{"planID":"12345678-90AB-4DEF-8234-567890ABCDEF","actionID":"write","planDigest":"d","effect":{"createdFile":{"path":"a","byteCount":-1}}}"#),
]
var receiptResults: [[String: String]] = []
for (name, text) in receiptInputs {
    let result: String
    do {
        let receipt = try JSONDecoder().decode(WorkspaceFileExecutionReceipt.self, from: Data(text.utf8))
        result = "ok:" + String(decoding: try JSONEncoder().encode(receipt), as: UTF8.self)
    } catch {
        result = outcome(error)
    }
    receiptResults.append(["name": name, "input": text, "result": result])
}
try write("receipt-results.json", try json(receiptResults))

let paths = [
    "/", "/tmp/a b", "/x/%41", "/x/a#b?c", "/x/[]{}|^`\"<>", "/x/./y/../z", "/x//y", "/x/~!$&'()*+,;=:@",
    "/x/\u{7f}\t", "/x/😀", "/x/trailing/", "/x/.hidden", "/x/..", "/x/a\\b",
]
var urls: [[String: Any]] = []
for path in paths {
    for isDirectory in [false, true] {
        let url = URL(fileURLWithPath: path, isDirectory: isDirectory)
        urls.append([
            "input": path,
            "isDirectory": isDirectory,
            "absoluteString": url.absoluteString,
            "path": url.path,
            "standardizedPath": url.standardizedFileURL.path,
            "appended": url.appendingPathComponent("a b/c", isDirectory: false).absoluteString,
            "appendedDirectory": url.appendingPathComponent("d", isDirectory: true).absoluteString,
        ])
    }
}
try write("file-urls.json", try json(urls))
let parsedInputs = ["file:///a%20b/c", "file:///a/b/", "file:///a/%2F/b", "file://localhost/a", "file:///a/b%3Fc", "https://example.com/a", "file:///a b"]
var parsed: [[String: Any]] = []
for text in parsedInputs {
    guard let url = URL(string: text) else {
        parsed.append(["input": text, "valid": false])
        continue
    }
    parsed.append([
        "input": text, "valid": true, "absoluteString": url.absoluteString, "path": url.path,
        "isFileURL": url.isFileURL, "host": url.host ?? NSNull(),
    ])
}
try write("parsed-urls.json", try json(parsed))

let cliOutputs: [(String, Int32)] = [
    (#"{"loggedIn":true}"#, 0), (#"{"loggedIn":false}"#, 1), (#"{"loggedIn":true}"#, 1), (#"{"loggedIn":false}"#, 0),
    (#"{"loggedIn":1}"#, 0), (#"{"loggedIn":"true"}"#, 0), ("{}", 0), ("not json", 0), (#"{"loggedIn":null}"#, 0),
    (#"  {"loggedIn":true}  "#, 0), (#"{"loggedIn":true,"extra":1}"#, 0), ("", 0), (#"[{"loggedIn":true}]"#, 0),
]
let codexOutputs: [(String, Int32)] = [
    ("Logged in using ChatGPT\n", 0), ("Logged in using access token\n", 0), ("Logged in using an API key - ***\n", 0),
    ("Not logged in\n", 1), ("", 0), ("Not logged in", 0), ("not really logged in", 0), ("Logged in using an API key - ", 0),
    ("Logged in using ChatGPT\nNot logged in", 0), ("Logged in using ChatGPT\nLogged in using ChatGPT", 0),
    ("Logged in using ChatGPT", 1), ("  Logged in using ChatGPT  \r\n\n", 0), ("warning: x\nLogged in using ChatGPT\n", 0),
    ("Logged in using ChatGPT\u{2028}Not logged in", 0), ("logged in using chatgpt", 0), ("Logged in using an API key - \u{301}", 0),
]
func describe(_ status: RuntimeAuthenticationStatus) -> [String: Any] {
    ["explanation": status.explanation, "isUsable": status.isUsable]
}
try write("auth-cli.json", try json(cliOutputs.map { ["stdout": $0.0, "exitCode": $0.1, "status": describe(CLIRuntime.authenticationStatus(stdout: $0.0, exitCode: $0.1))] }))
try write("auth-codex.json", try json(codexOutputs.map { ["stderr": $0.0, "exitCode": $0.1, "status": describe(CodexRuntime.authenticationStatus(stderr: $0.0, exitCode: $0.1))] }))

let jsonl = [
    "",
    #"{"msg":{"type":"turn.started"}}"#,
    "{\"msg\":{\"type\":\"item.completed\",\"payload\":{\"type\":\"agent_message\",\"text\":\"first\"}}}\n{\"msg\":{\"type\":\"item.completed\",\"payload\":{\"type\":\"agent_message\",\"text\":\"second\"}}}",
    "not json\n{\"msg\":{\"type\":\"item.completed\",\"payload\":{\"type\":\"agent_message\",\"text\":\"answer\"}}}\n{\"unrelated\":true}",
    #"{"msg":{"type":"item.completed","payload":{"type":"agent_message","content":[{"text":"1. One"},{"text":"\n2. Two"}]}}}"#,
    #"{"msg":{"type":"item.completed","payload":{"type":"agent_message","text":"","content":[{"text":"from blocks"}]}}}"#,
    #"{"msg":{"type":"item.completed","payload":{"type":"agent_message","text":7}}}"#,
    #"{"msg":{"type":"item.completed","payload":{"type":"agent_message","content":[{"text":1}]}}}"#,
    #"{"msg":{"type":"item.completed","payload":{"type":"agent_message","content":[{"other":"x"},{"text":"y"}]}}}"#,
    #"{"msg":{"type":"item.completed","payload":{"type":"agent_message"}}}"#,
    "{\"msg\":{\"type\":\"item.completed\",\"payload\":{\"type\":\"agent_message\",\"text\":\"a\"}}}\r\n{\"msg\":{\"type\":\"item.completed\",\"payload\":{\"type\":\"agent_message\",\"text\":\"b\"}}}\r\n",
    "{\"msg\":{\"type\":\"item.completed\",\"payload\":{\"type\":\"agent_message\",\"text\":\"a\"}}}\u{2028}{\"msg\":{\"type\":\"item.completed\",\"payload\":{\"type\":\"agent_message\",\"text\":\"b\"}}}",
    #"{"msg":{"type":5,"payload":{"type":"agent_message","text":"typed"}}}"#,
    #"{"msg":[]}"#,
]
try write("final-messages.json", try json(jsonl.map { ["input": $0, "output": CodexRuntime.finalMessage(from: $0).map { $0 as Any } ?? NSNull()] as [String: Any] }))

func validation(_ plan: PerryRuntimes.ExecutionPlan, _ capabilities: ExecutionPlanValidator.Capabilities) -> String {
    do {
        try ExecutionPlanValidator.validate(plan, capabilities: capabilities)
        return "ok"
    } catch {
        return outcome(error)
    }
}
func plan(_ names: [String]) throws -> PerryRuntimes.ExecutionPlan {
    let chosen = actions.filter { names.contains($0.id.rawValue) }
    return try PerryRuntimes.ExecutionPlan(
        planID: UUID(uuidString: "99999999-2222-4333-8444-555555555555")!, taskID: "validation", goal: "validate",
        actions: chosen, requestedScopes: Set(chosen.flatMap { $0.operation.requiredScopes })
    )
}
let validations: [(String, PerryRuntimes.ExecutionPlan, ExecutionPlanValidator.Capabilities)] = [
    ("write-ok", try plan(["create-file"]), .init(supportedOperations: [.transform], workspace: workspace)),
    ("write-other-workspace", try plan(["create-file"]), .init(supportedOperations: [.transform], workspace: workspace.appendingPathComponent("other"))),
    ("write-no-workspace", try plan(["create-file"]), .init(supportedOperations: [.transform])),
    ("click-unsupported", try plan(["click"]), .init(supportedOperations: [.transform], workspace: workspace)),
    ("click-ok", try plan(["click"]), .init(supportedOperations: [.computer])),
    ("slack-unconfigured", try plan(["slack"]), .init(supportedOperations: [.integration], integrationAccounts: ["other"])),
    ("slack-ok", try plan(["slack"]), .init(supportedOperations: [.integration], integrationAccounts: ["workspace-one:user-two"])),
    ("registered", try plan(["registered-command"]), .init(supportedOperations: Set(ExecutableAction.Operation.Kind.allCases), workspace: workspace)),
    ("slow-default-bound", try plan(["notion-create"]), .init(supportedOperations: [.integration], integrationAccounts: ["acct"])),
    ("slow-fractional-bound", try plan(["notion-create"]), .init(supportedOperations: [.integration], integrationAccounts: ["acct"], maxActionTimeout: 30.9)),
    ("idempotent-reversible", try plan(["create-directory"]), .init(supportedOperations: [.transform], workspace: workspace)),
    ("ask-ok", try plan(["ask"]), .init(supportedOperations: [.askUser])),
]
try write("validations.json", try json(validations.map { ["name": $0.0, "result": validation($0.1, $0.2)] }))

let goals = [
    #"create file "notes.txt" with "hello""#,
    #"create file "notes.txt" with "slack remote gui rename folder trash click Save""#,
    #"create file " report.txt " with "hello""#,
    #"Create File "Notes.txt" With "a "quoted" word""#,
    #"create a file called "notes.txt" containing "hello""#,
    #"make file "notes.txt" with "x""#,
    #"create file "notes.txt" with "slack click Save" then move it to trash"#,
    #"create file "notes.txt" with "x" and rename it"#,
    "create file report.txt with \"hello\"",
    "create file report.txt with hello",
    "create file named report.txt",
    #"create file "../report.txt" with "hello""#,
    #"create file "/tmp/report.txt" with "hello""#,
    #"create file "a/b.txt" with "hello""#,
    #"create file "" with "hello""#,
    #"create file "notes.txt" with """#,
    "click Save",
    #"rename "draft.txt" to "final.txt""#,
    "send an email",
    "  create file \"notes.txt\" with \"line1\nline2\"  ",
    #"create file “notes.txt” with “hello”"#,
    "",
]
var fabricated: [[String: Any]] = []
for goal in goals {
    var entry: [String: Any] = ["goal": goal]
    do {
        if let result = try await WorkspaceFilePlanFabricator().workspaceExecutionPlan(goal: goal, workspace: workspace, taskID: "fabricated") {
            let canonical = try JSONSerialization.jsonObject(with: result.canonicalData()) as! [String: Any]
            entry["plan"] = [
                "goal": canonical["goal"]!, "taskID": canonical["taskID"]!,
                "requestedScopes": canonical["requestedScopes"]!, "actions": canonical["actions"]!,
            ]
        } else {
            entry["plan"] = NSNull()
        }
    } catch let error as PlanError {
        entry["error"] = "plan error: \(error.message)"
    } catch {
        entry["error"] = outcome(error)
    }
    fabricated.append(entry)
}
try write("fabricated.json", try json(fabricated))

let environment = [
    "HOME": "/Users/test", "USER": "test", "LOGNAME": "test", "TMPDIR": "/tmp/x", "LANG": "en_US.UTF-8", "LC_ALL": "C",
    "HTTP_PROXY": "http://proxy", "HTTPS_PROXY": "https://proxy", "NO_PROXY": "localhost", "SSL_CERT_FILE": "/c", "SSL_CERT_DIR": "/d",
    "PATH": "/opt/evil", "SHELL": "/bin/fish", "AWS_SECRET_ACCESS_KEY": "s", "OPENAI_API_KEY": "s", "CODEX_HOME": "/Users/test/.codex",
    "DISABLE_AUTOUPDATER": "0", "home": "lower",
]
try write("environment-standard.json", try json(CLIRuntime.processEnvironment(from: environment)))
try write("environment-codex.json", try json(CLIRuntime.processEnvironment(from: environment, profile: .codex(runtimeHome: URL(fileURLWithPath: "/tmp/perry codex")))))

let hosts = ["api.openai.com", "API.OPENAI.COM", "api.anthropic.com", "generativelanguage.googleapis.com", "openrouter.ai", "openrouter.ai.evil.com", "api.openai.com.", "", "Api.Anthropic.Com"]
try write("official-hosts.json", try json(hosts.map { ["host": $0, "provider": (DirectAIProvider(officialHost: $0)?.rawValue).map { $0 as Any } ?? NSNull()] as [String: Any] }))
try write("providers.json", try json(DirectAIProvider.allCases.map { ["raw": $0.rawValue, "runtimeID": $0.runtimeID, "displayName": $0.displayName, "defaultBaseURL": $0.defaultBaseURL.absoluteString] }))

let errorWorkspace = fm.temporaryDirectory.appendingPathComponent("perry-golden-workspace-\(UUID().uuidString)", isDirectory: true).resolvingSymlinksInPath()
try fm.createDirectory(at: errorWorkspace, withIntermediateDirectories: true)
try Data("file".utf8).write(to: errorWorkspace.appendingPathComponent("file.txt"))
let errorOutside = fm.temporaryDirectory.appendingPathComponent("perry-golden-outside-\(UUID().uuidString)", isDirectory: true)
try fm.createDirectory(at: errorOutside, withIntermediateDirectories: true)
try fm.createSymbolicLink(at: errorWorkspace.appendingPathComponent("link"), withDestinationURL: errorOutside)
var workspaceErrors: [String: String] = [:]
for (name, command) in [
    ("file-parent", ExecutableAction.FileTransform.createUTF8File(path: "file.txt/child.txt", contents: "x")),
    ("link-parent", ExecutableAction.FileTransform.createUTF8File(path: "link/child.txt", contents: "x")),
    ("missing-parent", ExecutableAction.FileTransform.createUTF8File(path: "missing/child.txt", contents: "x")),
    ("file-parent-directory", ExecutableAction.FileTransform.createDirectory(path: "file.txt/child")),
    ("link-parent-directory", ExecutableAction.FileTransform.createDirectory(path: "link/child")),
] {
    let action = try ExecutableAction(
        id: "act",
        summary: "Workspace error",
        approvalRequirement: .action,
        operation: .transform(workspace: errorWorkspace, command: command),
        postcondition: { if case .createDirectory = command { return .directoryExists } else { return .fileContents("x") } }()
    )
    let plan = try PerryRuntimes.ExecutionPlan(taskID: TaskID("workspace-error-\(name)"), goal: "Workspace error", actions: [action], requestedScopes: [.workspaceWrite])
    let registry = ExecutionApprovalRegistry()
    let grant = try await registry.issue(plan: plan, scope: .action("act"))
    do {
        _ = try await WorkspaceFileRuntime(baseURL: errorWorkspace).execute(plan: plan, actionID: "act", grantID: grant.id, registry: registry)
        workspaceErrors[name] = "ok"
    } catch {
        workspaceErrors[name] = outcome(error)
    }
}
let linkedWorkspace = errorOutside.appendingPathComponent("linked-workspace", isDirectory: true)
try fm.createSymbolicLink(at: linkedWorkspace, withDestinationURL: errorWorkspace)
for (name, planWorkspace, runtimeBase) in [
    ("linked-runtime", errorWorkspace, linkedWorkspace),
    ("linked-plan", linkedWorkspace, linkedWorkspace),
] {
    let action = try ExecutableAction(
        id: "act",
        summary: "Workspace error",
        approvalRequirement: .action,
        operation: .transform(workspace: planWorkspace, command: .createUTF8File(path: "\(name).txt", contents: "x")),
        postcondition: .fileContents("x")
    )
    let plan = try PerryRuntimes.ExecutionPlan(taskID: TaskID("workspace-error-\(name)"), goal: "Workspace error", actions: [action], requestedScopes: [.workspaceWrite])
    let registry = ExecutionApprovalRegistry()
    let grant = try await registry.issue(plan: plan, scope: .action("act"))
    do {
        _ = try await WorkspaceFileRuntime(baseURL: runtimeBase).execute(plan: plan, actionID: "act", grantID: grant.id, registry: registry)
        workspaceErrors[name] = fm.fileExists(atPath: errorWorkspace.appendingPathComponent("\(name).txt").path) ? "ok" : "ok-missing"
    } catch {
        workspaceErrors[name] = outcome(error)
    }
}
try fm.removeItem(at: errorWorkspace)
try fm.removeItem(at: errorOutside)
try write("workspace-errors.json", try json(workspaceErrors))

struct RoundTripOperationEnvelope: Encodable { let operation: ExecutableAction.Operation }
let strictWorkspace = URL(fileURLWithPath: "/private/tmp/perry-strict-plan", isDirectory: true)
let strictOperations: [ExecutableAction.Operation] = [
    .computer(
        window: .init(bundleID: "com.apple.TextEdit", processID: 11, windowID: 22, connectionGeneration: 3),
        command: .hotkey(key: "s", modifiers: [.command, .shift], target: nil)
    ),
    .integration(accountID: "slack-account", command: .slackSendMessage(channelID: "C123", text: "Keep this exact text")),
    .shell(
        workspace: strictWorkspace,
        executable: .init(path: URL(fileURLWithPath: "/opt/perry/codex"), version: "fixture-1", sha256: String(repeating: "a", count: 64)),
        confinement: .workspaceReadWrite,
        command: .codingTask(runtimeID: "codex", prompt: "Inspect the workspace")
    ),
    .transform(workspace: strictWorkspace, command: .createUTF8File(path: "report.txt", contents: "e\u{301}\r\n🍐")),
    .askUser(prompt: "Choose a report", choices: ["Monthly", "Annual"]),
    .computer(
        window: .init(bundleID: "com.apple.TextEdit", processID: 11, windowID: 22, connectionGeneration: 3),
        command: .click(.accessibilityID("save"))
    ),
]
let keyboardWindow = ExecutableAction.WindowIdentity(bundleID: "com.apple.TextEdit", processID: 12, windowID: 34, connectionGeneration: 56)
let keyboardActions = try [
    ExecutableAction.ComputerCommand.hotkey(key: "s", modifiers: [.command, .shift], target: nil),
    .pressKey("return", modifiers: [], target: nil),
    .pressKey("tab", modifiers: [.shift], target: .accessibilityID("editor")),
    .scroll(direction: .down, amount: 3, unit: .page, target: nil),
].map { command in
    try ExecutableAction(
        id: "keyboard", summary: "Operate exact window", approvalRequirement: .action,
        operation: .computer(window: keyboardWindow, command: command),
        postcondition: .visualChange(baselineSHA256: String(repeating: "a", count: 64))
    )
}
try write("round-trip-encodings.json", try json([
    "strictOperationEnvelopes": try strictOperations.map { String(decoding: try JSONEncoder().encode(RoundTripOperationEnvelope(operation: $0)), as: UTF8.self) },
    "keyboardActions": try keyboardActions.map { String(decoding: try JSONEncoder().encode($0), as: UTF8.self) },
]))
