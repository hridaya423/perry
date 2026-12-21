import Foundation
import PerryCore

let out = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
let turns = URL(fileURLWithPath: CommandLine.arguments[2], isDirectory: true)
let fm = FileManager.default
try? fm.removeItem(at: out)
try fm.createDirectory(at: out, withIntermediateDirectories: true)

func write(_ name: String, _ data: Data) throws {
    try data.write(to: out.appendingPathComponent(name))
}

func json(_ object: Any) throws -> Data {
    try JSONSerialization.data(withJSONObject: object, options: [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes])
}

let tricky = "a/b \"q\" \\ tab\t nl\n cr\r bs\u{8} ff\u{c} c1\u{1} us\u{1f} del\u{7f} ls\u{2028} ps\u{2029} é 😀 \u{0}"

let activityDir = out.appendingPathComponent("activity")
let log = ActivityLog(storageDirectory: activityDir)
await log.record(ActivityEntry(
    timestamp: Date(timeIntervalSince1970: 1_724_700_000.75),
    actionSummary: "renamed 3 files in Finder",
    targetAppBundleID: "com.apple.finder",
    tier: .yellow,
    outcome: .allowed,
    reversible: true
))
await log.record(ActivityEntry(
    timestamp: Date(timeIntervalSince1970: -1_000.25),
    actionSummary: tricky,
    targetAppBundleID: nil,
    tier: .red,
    outcome: .denied,
    reversible: false,
    verified: true
))
try write("activity-export.json", try await log.exportData())

let emptyActivityDir = out.appendingPathComponent("activity-empty")
let emptyLog = ActivityLog(storageDirectory: emptyActivityDir)
await emptyLog.wipe()

let transcriptsRoot = out.appendingPathComponent("transcripts")
let store = TranscriptStore(directory: transcriptsRoot)
let first = TranscriptEntry(
    id: UUID(uuidString: "11111111-2222-3333-4444-555555555555")!,
    sessionID: UUID(uuidString: "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee")!,
    request: "rename a file",
    appBundleID: "com.apple.finder",
    summary: "Renamed one file and verified it.",
    outcome: .completed,
    startedAt: Date(timeIntervalSince1970: 1_724_700_000),
    finishedAt: Date(timeIntervalSince1970: 1_724_700_000.125),
    steps: ["rename notes.txt", "verify"],
    verified: true,
    providerRoute: "claudeCode/claude-sonnet-5-5"
)
let second = TranscriptEntry(
    id: UUID(uuidString: "66666666-7777-8888-9999-000000000000")!,
    sessionID: UUID(uuidString: "BBBBBBBB-CCCC-DDDD-EEEE-FFFFFFFFFFFF")!,
    request: tricky,
    appBundleID: nil,
    summary: "Stopped, \"quoted\", with, commas",
    outcome: .stopped,
    startedAt: Date(timeIntervalSince1970: 1_724_700_010.5),
    finishedAt: Date(timeIntervalSince1970: 1_724_700_013.875),
    steps: [],
    verified: false
)
let third = TranscriptEntry(
    id: UUID(uuidString: "12345678-90AB-CDEF-1234-567890ABCDEF")!,
    sessionID: UUID(uuidString: "FEDCBA09-8765-4321-FEDC-BA0987654321")!,
    request: "time travel",
    appBundleID: "com.example.app",
    summary: "Finished before it started.",
    outcome: .failed,
    startedAt: Date(timeIntervalSince1970: 1_724_700_020),
    finishedAt: Date(timeIntervalSince1970: 1_724_700_019.995),
    steps: ["one"],
    verified: nil
)
await store.append(first)
await store.append(second)
await store.append(third)
try write("transcripts-export.md", try await store.export([first.id, second.id, third.id], format: .markdown))
try write("transcripts-export.csv", try await store.export([first.id, second.id, third.id], format: .csv))

let voiceDir = out.appendingPathComponent("voice")
let voice = VoiceDictionaryStore(supportDirectory: voiceDir)
try voice.save(["perry": "Perry"])
try voice.save([
    "B": "1", "a": "2", "A": "3", "a10": "4", "a2": "5", "_u": "6", "Z": "7",
    "é": "8", "e": "9", "f": "10", "x/y": "11", "Ä": "12", "1": "13", "10": "14", "9": "15", " ": "16",
])

var utc = Calendar(identifier: .gregorian)
utc.timeZone = TimeZone(identifier: "UTC")!
let backupDir = out.appendingPathComponent("dictation-backup")
let backup = DictationBackupStore(directory: backupDir, calendar: utc)
try backup.record(text: "  first  ", at: Date(timeIntervalSince1970: 1_789_900_000.5))
try backup.record(text: tricky, language: "en-GB", at: Date(timeIntervalSince1970: 1_789_900_060))

let pruneNames = ["2020-13-01", "2021-00-10", "2021-01-00", "2021-02-30", "2021-25-40", "2023-12-31", "2023-12-32", "2024-01-01", "2024-01-00", "2023-13-05", "2023-12-26", "2023-12-25", "+2020-1-1", "0000-01-01", "2020-99999-01", "99999-01-01", "2020-1000000000000-01", "9223372036854775807-01-01", "2020-01-9223372036854775807", "2020--01-01", "2020-01", "x-01-01", "2020-01-01-01"]
let pruneDir = fm.temporaryDirectory.appendingPathComponent("perry-golden-prune-\(UUID().uuidString)")
try fm.createDirectory(at: pruneDir, withIntermediateDirectories: true)
for name in pruneNames {
    try Data().write(to: pruneDir.appendingPathComponent("\(name).jsonl"))
}
try DictationBackupStore(directory: pruneDir, calendar: utc).prune(now: Date(timeIntervalSince1970: 1_704_067_200))
let pruneSurvivors = try fm.contentsOfDirectory(atPath: pruneDir.path).map { String($0.dropLast(".jsonl".count)) }.sorted()
try fm.removeItem(at: pruneDir)
let lineContents = [
    "{\"at\":1,\"text\":\"a\"}\n{\"at\":2,\"text\":\"b\"}\n",
    "{\"at\":1,\"text\":\"a\"}\r\n",
    "{\"at\":1,\"text\":\"a\"}\r\n{\"at\":2,\"text\":\"b\"}\r\n",
    "{\"at\":1,\"text\":\"a\"}\n{\"at\":2,\"text\":\"b\"}\r\n",
    "{\"at\":1,\"text\":\"a\"}\r{\"at\":2,\"text\":\"b\"}\n",
    "\n\n{\"at\":1,\"text\":\"a\"}",
]
var lineResults: [[String: Any]] = []
for content in lineContents {
    let dir = fm.temporaryDirectory.appendingPathComponent("perry-golden-lines-\(UUID().uuidString)")
    try fm.createDirectory(at: dir, withIntermediateDirectories: true)
    try Data(content.utf8).write(to: dir.appendingPathComponent("2024-01-01.jsonl"))
    lineResults.append(["content": content, "texts": DictationBackupStore(directory: dir, calendar: utc).entries().map(\.text)])
    try fm.removeItem(at: dir)
}
try write("dictation-backup-behavior.json", try json(["pruneNames": pruneNames, "pruneNow": 1_704_067_200, "pruneSurvivors": pruneSurvivors, "lines": lineResults]))

var codable: [String: String] = [:]
func encoded<T: Encodable>(_ value: T, sorted: Bool = false) throws -> String {
    let encoder = JSONEncoder()
    if sorted { encoder.outputFormatting = [.sortedKeys] }
    return String(decoding: try encoder.encode(value), as: UTF8.self)
}
codable["dictationPreferencesDefault"] = try encoded(DictationPreferences.default)
codable["dictationPreferencesFixed"] = try encoded(DictationPreferences(language: .fixed(identifier: "en-GB"), customWords: ["zeta", "Perry", "perry", " ", "alpha", "Émile", "eagle", "Zulu"], inputDeviceID: 42))
codable["speechPreferencesDefault"] = try encoded(SpeechPreferences.default)
codable["speechPreferencesClamped"] = try encoded(SpeechPreferences(outputEnabled: false, rateMultiplier: 9, voiceIdentifier: "com.apple.voice.Ava"))
codable["integrationDescriptor"] = try encoded(IntegrationDescriptor(id: "gmail", displayName: "Gmail", credentialReference: CredentialReference(service: "dev.perry.keys", account: "gmail")))
codable["integrationDescriptorBare"] = try encoded(IntegrationDescriptor(id: "x", displayName: "X"))
codable["actionID"] = try encoded(ActionID("click/ok"))
codable["approvalScopes"] = try encoded([ApprovalScope.none, .action, .plan])
codable["idempotency"] = try encoded([IdempotencyPolicy.idempotent, .nonIdempotent, .keyed("k:1")])
codable["taskID"] = try encoded(TaskID("t-1"))
codable["doubles"] = try encoded([0.1, 1e16, 1e15, 123456789012345680, 1e-7, 0.0001, 123456789.125, 5e-324, 1.7976931348623157e308, -0.0, 100.0, 1e21, 2.5e-5, 0.3, 746392800.125, -1.5])
codable["sortedNested"] = try encoded(["b": [String: Int](), "a": ["z": 1, "Y": 2], "c": [:]], sorted: true)
try write("codable.json", try json(codable))

let prettyEncoder = JSONEncoder()
prettyEncoder.outputFormatting = [.prettyPrinted, .sortedKeys]
try write("pretty-mixed.json", try prettyEncoder.encode(Mixed()))

struct Mixed: Encodable {
    let emptyArray: [Int] = []
    let emptyObject: [String: Int] = [:]
    let numbers = [1.0, 0.5, -2.0]
    let nested = [["x": [1, 2]]]
    let flag = true
}

var formats: [String: String] = [:]
let iso = ISO8601DateFormatter()
for value in [1_724_700_000.0, 1_724_700_000.999, -1_000.25, 0, -0.5, 4_102_444_800.4] {
    formats["iso:\(value)"] = iso.string(from: Date(timeIntervalSince1970: value))
}
for value in [0.125, 0.375, 2.675, 1.005, 0.005, 3.875, 0.0, 12345.678, 0.115, 0.135] {
    formats["fixed2:\(value)"] = String(format: "%.2f", value)
}
for text in ["2024-08-26T19:20:00Z", "2024-08-26T19:20:00.5Z", "2024-08-26T19:20:00+05:30", "2024-08-26 19:20:00Z", "2024-08-26T19:20Z", "20240826T192000Z", "2024-08-26T19:20:00z", "2024-08-26T19:20:00+0530"] {
    formats["parse:\(text)"] = iso.date(from: text).map { String($0.timeIntervalSince1970) } ?? "nil"
}
try write("formats.json", try json(formats))

var logic: [[String: Any]] = []
let dictionary = ["perry": "Perry", "perry workspace": "PerryDemo", "cafe": "Café", "STRASSE": "street", "naïve": "naive", "ﬁle": "file", "e\u{301}clair": "eclair", "Ω": "ohm"]
let normalizeInputs = [
    "open perry workspace", "OPEN PERRY", "a café au lait", "die straße", "Straße", "NAIVE approach", "the file", "the ﬁle", "an éclair", "an e\u{301}clair",
    "ohm Ω Ω", "  type hello\n world  ", "paste   x", "Type it", "dictate", "type ", "typed text", "type\u{301} x", "   ", "perryperry",
]
for input in normalizeInputs {
    for bundle in [nil, "com.apple.Terminal"] as [String?] {
        logic.append([
            "kind": "normalize",
            "input": input,
            "bundle": bundle ?? NSNull(),
            "output": VoiceTextPolicy.normalize(input, frontmostBundleID: bundle, dictionary: dictionary),
            "insertion": VoiceTextPolicy.insertionText(from: input, frontmostBundleID: bundle, dictionary: dictionary) ?? NSNull(),
            "insertionNoPrefix": VoiceTextPolicy.insertionText(from: input, frontmostBundleID: bundle, dictionary: dictionary, requiresPrefix: false) ?? NSNull(),
        ])
    }
}
let tokenInputs = [
    "Meet wright at noon", "they're going to their house", "‘quoted’ 'single' don't", "call Michèle", "e\u{301}clair", "a-b_c d.e", "100% sure", "emoji😀word", "Straße İstanbul", "x²y ½", "日本語 テキスト", "''", "rock'n'roll", "tab\tsep",
]
for input in tokenInputs {
    logic.append(["kind": "tokens", "input": input, "output": DictationWords.tokens(input)])
}
let learnPairs: [(String, String)] = [
    ("meet wright at noon", "meet right at noon"),
    ("their going to there house", "they're going to their house"),
    ("call michele", "call Michèle"),
    ("cafe\u{301} time", "café time"),
    ("a b a", "x b y"),
    ("Hello world", "hello World"),
]
let t0 = Date(timeIntervalSince1970: 1_800_000_000)
for (inserted, observed) in learnPairs {
    logic.append(["kind": "learn", "inserted": inserted, "observed": observed, "output": PersonalDictionaryLearner.learn(inserted: inserted, observed: observed, insertedAt: t0, observedAt: t0.addingTimeInterval(5))])
}
let silenceInputs = [
    "", "Draft a reply and", "Draft a reply and keep it short.", "Stop reading.", "Stop reading. Remind me to", "call Maya", "wait,", "So...", "Is it?", "one two three four!", "AND", "the.", "the,", "x.\u{301}", "hello  ", "I", "(um)", "«and»", "end。",
]
for input in silenceInputs {
    var detector = EndOfTurnDetector(startedAt: 0)
    _ = detector.transcript(at: 1, text: input, lastWordEnd: 0.5)
    logic.append(["kind": "silence", "input": input, "output": detector.requiredSilence])
}
let guardWindows: [(String, String)] = [
    ("com.apple.Safari", "Apple Store: Checkout"), ("COM.LASTPASS.LASTPASS", "Vault"), ("com.apple.finder", "Desktop"),
    ("com.apple.Safari", "SIGN IN to continue"), ("com.apple.Safari", "Banking"), ("com.apple.Safari", "Login"),
]
for window in guardWindows {
    for kind in ActionKind.allCases {
        let decision = TrustGuard().decide(action: ActionDescriptor(kind: kind, summary: "s"), targetWindow: WindowContext(appBundleID: window.0, title: window.1))
        logic.append(["kind": "guard", "bundle": window.0, "title": window.1, "action": kind.rawValue, "output": String(describing: decision)])
    }
}
for raw in ["https://api.example.com/v1", "HTTP://LOCALHOST:1", "http://127.0.0.1.evil.com", "http://[::1]:80", "ws://[0:0:0:0:0:0:0:1]", "ftp://x", "mailto:a@b.c", "https://", "http:///path", "//host/path", "localhost:8080", "file:///tmp/x", "http://user:pw@localhost/", "https://例え.jp", "http://127.1", "HTTPS://EXAMPLE.COM", "http://0x7f.0.0.1", "http://%31%32%37.0.0.1", "http://%31%32%37.0.0.1:8080/x", "http://%6Cocalhost", "http://%3A%3A1", "http://[%3A%3A1]", "http://127%2E0%2E0%2E1", "http://%31%32%37.0.0.1.evil.com", "http://%00127.0.0.1", "http://exa%20mple.com", "https://%41", "http://%2F", "http://user%40x@localhost"] {
    let url = URL(string: raw)
    var result = "invalid-url"
    if let url {
        do {
            try NetworkEndpointPolicy.requireSafe(url)
            result = "ok"
        } catch {
            result = String(describing: error)
        }
    }
    logic.append(["kind": "endpoint", "input": raw, "output": result])
}
try write("logic.json", try json(logic))

struct Turn: Decodable {
    struct Transcript: Decodable { let t: Double; let text: String; let lastWordEnd: Double }
    let name: String
    let frames: [[Double]]
    let transcripts: [Transcript]
}
var outcomes: [[String: Any]] = []
for url in try fm.contentsOfDirectory(at: turns, includingPropertiesForKeys: nil).sorted(by: { $0.lastPathComponent < $1.lastPathComponent }) {
    let turn = try JSONDecoder().decode(Turn.self, from: Data(contentsOf: url))
    var detector = EndOfTurnDetector(startedAt: 0)
    var pending = turn.transcripts[...]
    var events: [String] = []
    for frame in turn.frames {
        while let next = pending.first, next.t <= frame[0] {
            pending = pending.dropFirst()
            if let event = detector.transcript(at: next.t, text: next.text, lastWordEnd: next.lastWordEnd) {
                events.append("transcript@\(next.t):\(event)")
            }
        }
        if let event = detector.frame(at: frame[0], rms: frame[1]) {
            if case .silence = event { continue }
            events.append("frame@\(frame[0]):\(event)")
        }
    }
    outcomes.append(["name": turn.name, "events": events, "widenings": detector.widenings])
}
try write("turns.json", try json(outcomes))
print("wrote \(out.path)")
