import Foundation
import PerryCore
@testable import PerryRuntimes
@testable import PerryGuide

let out = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
let fm = FileManager.default
try? fm.removeItem(at: out)
try fm.createDirectory(at: out, withIntermediateDirectories: true)
let scratch = fm.temporaryDirectory.appendingPathComponent("perry-golden-guide-\(UUID().uuidString)", isDirectory: true)
try fm.createDirectory(at: scratch, withIntermediateDirectories: true)
defer { try? fm.removeItem(at: scratch) }

func write(_ name: String, _ data: Data) throws {
    let url = out.appendingPathComponent(name)
    try fm.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
    try data.write(to: url)
}

func json(_ object: Any) throws -> Data {
    try JSONSerialization.data(withJSONObject: object, options: [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes, .fragmentsAllowed])
}

func object<T: Encodable>(_ value: T) throws -> Any {
    try JSONSerialization.jsonObject(with: JSONEncoder().encode(value), options: [.fragmentsAllowed])
}

func uuid(_ n: Int) -> UUID {
    UUID(uuidString: String(format: "00000000-0000-4000-8000-%012d", n))!
}

func errorName(_ error: Error) -> String {
    switch error {
    case let error as GuidePlannerError:
        switch error {
        case .invalidTarget(let detail): return "invalidTarget:\(detail)"
        case .protectedWindow: return "protectedWindow"
        case .malformedResponse(let reason): return "malformedResponse:\(reason)"
        case .blocked(let reason): return "blocked:\(reason)"
        case .explanationEnded: return "explanationEnded"
        case .needsInput(let prompt, let choices): return "needsInput:\(prompt):\(choices)"
        }
    case let error as RoutineError: return "routine:\(error)"
    case let error as RoutineReplayError: return "replay:\(error)"
    case let error as TaskCoordinatorError: return "coordinator:\(error)"
    case let error as WorkspaceExecutionJournalError: return "journal:\(error)"
    case let error as WorkspaceUndoError: return "undo:\(error)"
    case let error as TaskStoreError: return "store:\(error)"
    case is DecodingError: return "decoding"
    case let error as ExecutionError: return "execution:\(error.message)"
    case let error as ExecutionApprovalError: return "approval:\(error)"
    case let error as ExecutablePlanError: return "plan:\(error)"
    default: return "other:\(error)"
    }
}


let frame = AXElementFrame(x: 10, y: 20.5, width: 90, height: 30)
let elements = [
    AXElement(stableID: "s1:1", role: .button, label: "Open", frame: frame, isActionable: true),
    AXElement(
        stableID: "f1", role: .textField, label: "Name", frame: AXElementFrame(x: 0.1, y: 1e-05, width: 1e16, height: 24),
        isActionable: true, value: "alice \"q\" é", rawRole: "AXTextField", subrole: "AXSearchField", sensitivity: .ordinary
    ),
    AXElement(stableID: "p1", role: .textField, label: nil, frame: frame, isActionable: true, value: "secret", sensitivity: .secure),
    AXElement(stableID: "t1", role: .staticText, label: "Title e\u{301}/x", frame: frame, isActionable: false),
]
let snapshot = AXSnapshot(
    appBundleID: "com.apple.finder", windowTitle: "Desktop \"q\"", elements: elements,
    capturedAt: Date(timeIntervalSinceReferenceDate: 784_000_000.125)
)
try write("ax-snapshot.json", JSONEncoder().encode(snapshot))

let elementInputs: [String] = [
    #"{"stableID":"f1","role":"textField","label":"Name","frame":{"x":0,"y":0,"width":100,"height":24},"isActionable":true}"#,
    #"{"stableID":"f1","role":"textField","label":null,"frame":{"x":0,"y":0,"width":100,"height":24},"isActionable":true,"sensitivity":"totally-fine"}"#,
    #"{"stableID":"f1","role":"textField","frame":{"x":0,"y":0,"width":100,"height":24},"isActionable":true,"sensitivity":3,"value":"v"}"#,
    #"{"stableID":"f1","role":"textField","frame":{"x":0,"y":0,"width":100,"height":24},"isActionable":true,"sensitivity":"ordinary","value":"v"}"#,
    #"{"stableID":"f1","role":"textField","frame":{"x":0,"y":0,"width":100,"height":24},"isActionable":true,"sensitivity":"ordinary","value":null}"#,
    #"{"stableID":"f1","role":"textField","frame":{"x":0,"y":0,"width":100,"height":24},"isActionable":true,"sensitivity":"ordinary","value":5}"#,
    #"{"stableID":"f1","role":"textField","frame":{"x":0,"y":0,"width":100,"height":24},"isActionable":true,"sensitivity":"secure","value":5}"#,
    #"{"stableID":"f1","role":"textField","frame":{"x":0,"y":0,"width":100,"height":24},"isActionable":true,"sensitivity":null,"value":"v"}"#,
    #"{"stableID":"f1","role":"window","frame":{"x":0,"y":0,"width":100,"height":24},"isActionable":true}"#,
    #"{"stableID":"f1","role":"button","frame":{"x":0,"y":0,"width":100},"isActionable":true}"#,
    #"{"stableID":"f1","role":"button","frame":{"x":0,"y":0,"width":100,"height":24}}"#,
    #"{"stableID":"f1","role":"button","frame":{"x":0,"y":0,"width":100,"height":24},"isActionable":1}"#,
    #"{"stableID":"f1","role":"button","frame":{"x":0,"y":0,"width":100,"height":24},"isActionable":true,"label":7}"#,
    #"{"stableID":"f1","role":"button","frame":{"x":"0","y":0,"width":100,"height":24},"isActionable":true}"#,
    #"{"stableID":"f1","role":"button","frame":{"x":0,"y":0,"width":100,"height":24},"isActionable":true,"rawRole":"AXButton","subrole":null,"extra":[1]}"#,
    #"{"role":"button","frame":{"x":0,"y":0,"width":100,"height":24},"isActionable":true}"#,
]
var elementResults: [Any] = []
for input in elementInputs {
    do {
        let element = try JSONDecoder().decode(AXElement.self, from: Data(input.utf8))
        elementResults.append(["input": input, "output": try object(element)])
    } catch {
        elementResults.append(["input": input, "error": errorName(error)])
    }
}
try write("ax-element-decode.json", json(elementResults))


let steps: [GuideStep] = [
    GuideStep(id: uuid(1), instruction: "Click Open", target: .axElement(stableID: "s1:1")),
    GuideStep(id: uuid(2), instruction: "Point", target: .screenPoint(CGPointShim(x: 12.5, y: 0.1)), waitForUserAction: false, postcondition: .elementExists(stableID: "a")),
    GuideStep(id: uuid(3), instruction: "Say", target: .verbalOnly, postcondition: .elementAbsent(stableID: "b"), opensWindow: true),
    GuideStep(id: uuid(4), instruction: "Label", target: .axElement(stableID: "c"), postcondition: .elementLabelEquals(stableID: "c", label: "Saved \"x\"")),
    GuideStep(id: uuid(5), instruction: "Title é", target: .axElement(stableID: "d"), postcondition: .windowTitleEquals("Preferences")),
]
try write("guide-steps.json", JSONEncoder().encode(steps))

let stepInputs: [String] = [
    #"{"id":"00000000-0000-4000-8000-000000000001","instruction":"x","target":{"verbalOnly":{}},"waitForUserAction":true}"#,
    #"{"id":"00000000-0000-4000-8000-000000000001","instruction":"x","target":{"verbalOnly":{"junk":1}},"waitForUserAction":true,"opensWindow":null}"#,
    #"{"id":"00000000-0000-4000-8000-000000000001","instruction":"x","target":{"axElement":{"stableID":"a"},"verbalOnly":{}},"waitForUserAction":true}"#,
    #"{"id":"00000000-0000-4000-8000-000000000001","instruction":"x","target":{},"waitForUserAction":true}"#,
    #"{"id":"00000000-0000-4000-8000-000000000001","instruction":"x","target":{"screenPoint":{"_0":{"x":1,"y":2}}},"waitForUserAction":false,"postcondition":null}"#,
    #"{"id":"00000000-0000-4000-8000-000000000001","instruction":"x","target":{"screenPoint":{"x":1,"y":2}},"waitForUserAction":false}"#,
    #"{"id":"00000000-0000-4000-8000-000000000001","instruction":"x","target":{"axElement":{"stableID":"a"}},"waitForUserAction":true,"postcondition":{"windowTitleEquals":{"_0":"T"}}}"#,
    #"{"id":"00000000-0000-4000-8000-000000000001","instruction":"x","target":{"axElement":{"stableID":"a"}},"waitForUserAction":true,"postcondition":{"elementGone":{"stableID":"a"}}}"#,
    #"{"id":"00000000-0000-4000-8000-000000000001","instruction":"x","target":{"axElement":{"id":"a"}},"waitForUserAction":true}"#,
    #"{"id":"00000000-0000-4000-8000-000000000001","instruction":"x","target":{"verbalOnly":{}}}"#,
    #"{"id":"not-a-uuid","instruction":"x","target":{"verbalOnly":{}},"waitForUserAction":true}"#,
    #"{"id":"00000000-0000-4000-8000-000000000001","instruction":"x","target":{"verbalOnly":{}},"waitForUserAction":true,"opensWindow":true,"more":1}"#,
    #"{"id":"00000000-0000-4000-8000-000000000001","instruction":"x","target":{"verbalOnly":[]},"waitForUserAction":true}"#,
    #"{"id":"00000000-0000-4000-8000-000000000001","instruction":"x","target":{"verbalOnly":null},"waitForUserAction":true}"#,
]
var stepResults: [Any] = []
for input in stepInputs {
    do {
        let step = try JSONDecoder().decode(GuideStep.self, from: Data(input.utf8))
        stepResults.append(["input": input, "output": try object(step)])
    } catch {
        stepResults.append(["input": input, "error": errorName(error)])
    }
}
try write("guide-step-decode.json", json(stepResults))


var cards: [Any] = []
for tier in [TrustTier.green, .yellow, .orange, .red] {
    let card = IntentCard(
        id: uuid(10), title: "About to move 34 files to Trash.", detail: tier == .red ? "Detail" : nil, tier: tier,
        targetSummary: "Finder · Desktop", requiredPhrase: tier == .red ? "move 34 files" : nil,
        approveLabel: nil, reversible: tier == .orange ? true : nil,
        createdAt: Date(timeIntervalSinceReferenceDate: 700_000_000.5)
    )
    cards.append([
        "encoded": String(decoding: try JSONEncoder().encode(card), as: UTF8.self),
        "spokenLine": card.spokenLine,
        "redPhrase": card.redPhrase,
    ])
}
try write("intent-cards.json", json(cards))


func intentJSON(_ intent: GuideIntentParser.Intent) -> [String: Any] {
    switch intent {
    case .guide(let goal): return ["kind": "guide", "goal": goal]
    case .showEverything(let goal): return ["kind": "showEverything", "goal": goal]
    case .doTask(let goal): return ["kind": "doTask", "goal": goal]
    case .dismiss: return ["kind": "dismiss"]
    case .notAGuideRequest: return ["kind": "notAGuideRequest"]
    }
}
let intentInputs = [
    "show me how to tag files", "teach me the export flow", "how do I rename a clip", "how do i i rename",
    "How do I: export", "show me everything for exporting", "Perry, do the weekly backup", "stop", "cancel", "Dismiss",
    "", "   ", "what a lovely day", "help me write a poem", "show me", "show me   ", "Show Me: ::  x  ", "do this for me",
    "take over the import", "paint it all", "show all steps please", "guide me\tthrough", "  STOP  ", "stop it",
    "show meeverything", "ŞHOW ME how", "show me ", "how do I I", "how do ii x", "perry, do\n", "show me\u{301} x",
]
try write("intent-parser.json", json(intentInputs.map { ["input": $0, "output": intentJSON(GuideIntentParser.parse($0))] }))

let wakeInputs = [
    "Hey, Perry! It's me.", "hey perry rename the files", "HEY PERRY RENAME THE FILES", "hey perry", "hey perryx",
    "rename files hey perry", "  hey   perry  do  ", "hey—perry…go", "héy perry", "hey perry 😀 x", "Hey Perry,", "",
    "hey\u{301} perry", "HEY PERRY ①②", "hey_perry go", "ﬁx hey perry", "İstanbul hey", "hey perry\u{2028}next",
]
var wake: [Any] = []
for input in wakeInputs {
    let enabled = WakeWordGate(enabled: true)
    let custom = WakeWordGate(enabled: true, phrase: "OK, Perry!")
    wake.append([
        "input": input,
        "normalized": WakeWordGate.normalized(input),
        "match": enabled.match(inTranscript: input) as Any,
        "customMatch": custom.match(inTranscript: input) as Any,
    ])
}
try write("wake-word.json", json(wake))

func button(_ id: String, _ label: String?, x: Double = 10, role: AXElement.Role = .button, actionable: Bool = true) -> AXElement {
    AXElement(stableID: id, role: role, label: label, frame: AXElementFrame(x: x, y: 20, width: 90, height: 30), isActionable: actionable)
}
let plannerSnapshots: [[AXElement]] = [
    [button("b1", "Share"), button("b2", "Tags"), button("b3", "Preview")],
    [button("b1", "Share")],
    [button("b1", "Tags"), button("b2", "Tag Editor"), button("b3", "tags")],
    [button("m", "File", role: .menu), button("i", "Export…", role: .menuItem), button("t", "Export as PDF", role: .button)],
    [button("x", nil), button("y", "Text Field Label", role: .textField), button("z", "label", role: .staticText, actionable: false)],
    [],
]
let plannerGoals = [
    "tag a file", "compose a symphony", "walk me through this window", "export the files as pdf", "text",
    "show everything", "Share tags", "the and for", "files", "menu", "EXPORT", "item", "button", "fields field",
]
func decisionJSON(_ decision: GuideDecision) -> [String: Any] {
    switch decision {
    case .step(let step):
        var target: Any = "verbal"
        if case .axElement(let id) = step.target { target = id }
        return ["kind": "step", "instruction": step.instruction, "target": target, "wait": step.waitForUserAction]
    case .complete: return ["kind": "complete"]
    case .blocked(let reason): return ["kind": "blocked", "reason": reason]
    case .needsInput(let prompt, let choices): return ["kind": "needsInput", "prompt": prompt, "choices": choices]
    }
}
var fallback: [Any] = []
for (index, elements) in plannerSnapshots.enumerated() {
    let observation = GuideObservation(snapshot: AXSnapshot(appBundleID: "x", windowTitle: "W \(index)", elements: elements))
    for goal in plannerGoals {
        let fresh = try await AXGuidePlanner().nextStep(goal: goal, observation: observation, context: .empty)
        var progress = GuideProgress()
        progress.recordPresented()
        progress.recordCompleted(GuideStep(instruction: "x", target: .axElement(stableID: "b1")))
        let later = try await AXGuidePlanner().nextStep(goal: goal, observation: observation, progress: progress, context: .empty)
        let path = try await AXGuidePlanner().visiblePath(goal: goal, observation: observation, context: .empty)
        fallback.append([
            "snapshot": index, "goal": goal,
            "goalWords": AXGuidePlanner.goalWords(for: goal).sorted(),
            "fresh": decisionJSON(fresh), "later": decisionJSON(later),
            "path": path.map { step -> Any in
                if case .axElement(let id) = step.target { return [step.instruction, id] }
                return [step.instruction]
            },
        ])
    }
}
try write("ax-guide-planner.json", json(fallback))

var clicks: [Any] = []
let clickElements = [
    AXElement(stableID: "big", role: .button, label: "Big", frame: AXElementFrame(x: 100, y: 100, width: 200, height: 100), isActionable: true),
    AXElement(stableID: "tiny", role: .button, label: "Tiny", frame: AXElementFrame(x: 10, y: 10, width: 4, height: 4), isActionable: true),
    AXElement(stableID: "inner", role: .button, label: "Inner", frame: AXElementFrame(x: 150, y: 120, width: 20, height: 20), isActionable: true),
    AXElement(stableID: "inert", role: .staticText, label: "Inert", frame: AXElementFrame(x: 150, y: 120, width: 10, height: 10), isActionable: false),
]
let points: [(Double, Double)] = [(100, 100), (92, 92), (91.9, 100), (308, 208), (308.1, 208), (12, 12), (0, 0), (-0.5, 12), (24, 24), (24.1, 12), (160, 130), (155, 125), (500, 500)]
for target in ["big", "tiny", "inner", "inert", "missing"] {
    for (x, y) in points {
        for tolerance in [0.0, 8.0, 20.0] {
            let matcher = ClickAdvanceMatcher(tolerance: tolerance)
            let outcome = matcher.outcome(clickPoint: CGPointShim(x: x, y: y), target: .axElement(stableID: target), elements: clickElements)
            let under = matcher.elementUnder(clickPoint: CGPointShim(x: x, y: y), elements: clickElements, excluding: target)
            clicks.append([
                "target": target, "x": x, "y": y, "tolerance": tolerance,
                "hit": outcome == .hit(stableID: target),
                "under": under?.stableID as Any,
            ])
        }
    }
}
try write("click-matcher.json", json(clicks))


let plannerObservation = GuideObservation(
    snapshot: AXSnapshot(appBundleID: "com.apple.finder", windowTitle: "Desktop", elements: [
        AXElement(stableID: "b1", role: .button, label: "Tags", frame: AXElementFrame(x: 0, y: 0, width: 80, height: 24), isActionable: true),
        AXElement(stableID: "s1", role: .button, label: "Share", frame: AXElementFrame(x: 0, y: 0, width: 80, height: 24), isActionable: true),
    ]),
    windowBounds: AXElementFrame(x: 0, y: 0, width: 800, height: 600)
)
let parseInputs: [String] = [
    #"Here is your step: {"step":{"instruction":"x","target":"b1"}}"#,
    #"{"step":{"instruction":"x","target":"b1"}} hope that helps"#,
    "```json\n{\"step\":{\"instruction\":\"x\",\"target\":\"b1\"}}\n```",
    #"{"done":true} {"step":{"instruction":"x","target":"b1"}}"#,
    #"{"done":false}"#, #"{"done":false,"done":true}"#, #"{"done":true,}"#,
    #"{"needs_input":{"prompt":"Which?","choices":["a",]}}"#,
    #"{"step":{"instruction":"x","target":"b1","target":"s1"}}"#,
    #"{"step":{"instruction":"x","target":"b1","target":"s1"}}"#,
    #"{"done":1}"#, #"{"done":true,"step":{"instruction":"x","target":"b1"}}"#,
    #"{"step":{"instruction":"x","target":"b1"},"extra":1}"#, #"{"step":{"instruction":"x"}}"#,
    #"{"step":{"instruction":"x","target":true}}"#, #"{"step":{"instruction":"x","target":""}}"#,
    #"{"step":{"instruction":"x","target":"null"}}"#, #"{"step":{"instruction":"x","target":{}}}"#,
    #"{"step":{"instruction":"x","target":{"x":1}}}"#, #"{"step":{"instruction":"x","target":[1]}}"#,
    #"{"step":{"instruction":"x","target":{"x":true,"y":2}}}"#, #"{"step":{"instruction":"x","target":[true,2]}}"#,
    #"{"step":{"instruction":"x","target":"b1","wait":1}}"#, #"{"step":{"instruction":"x","target":"b1","wait":"yes"}}"#,
    #"{"step":{"instruction":"x","target":"b1","wait":null}}"#, #"{"step":{"instruction":"x","target":"b1","bogus":1}}"#,
    #"{"blocked":""}"#, #"{"blocked":"   "}"#, #"{"blocked":null}"#, #"{"needs_input":null}"#,
    #"{"needs_input":{"prompt":"","choices":[]}}"#, #"{"needs_input":{"prompt":"  ","choices":["a"]}}"#,
    #"{"needs_input":{"prompt":"x"}}"#, #"{"needs_input":{"prompt":"x","choices":null}}"#,
    #"{"needs_input":{"prompt":"x","choices":["a","b","c","d","e"]}}"#, #"{"needs_input":{"prompt":"x","choices":["a",""]}}"#,
    #"{"needs_input":{"prompt":"x","choices":[],"extra":1}}"#,
    "  \n {\"done\":true} \n",
    #"{"step":{"instruction":"look at the toolbar","target":null,"wait":false}}"#,
    #"{"step":{"instruction":"click Tags","target":"b1"}}"#,
    #"{"step":{"instruction":"click there","target":[10,20]}}"#,
    #"{"step":{"instruction":"click there","target":{"x":10.5,"y":20.25}}}"#,
    #"{"step":{"instruction":"open preferences","target":"b1","opens_window":true}}"#,
    #"{"step":{"instruction":"open preferences","target":"b1","opens_window":"yes"}}"#,
    #"{"step":{"instruction":"click Open","target":"b1","post":{"exists":"b2"}}}"#,
    #"{"step":{"instruction":"save","target":"b1","post":{"label":"b1","equals":"Saved"}}}"#,
    #"{"step":{"instruction":"open prefs","target":"b1","post":{"window_title":"Preferences"}}}"#,
    #"{"step":{"instruction":"click","target":"b1","post":{"absent":"nope"}}}"#,
    #"{"step":{"instruction":"click","target":"b1","post":{"label":"nope","equals":"X"}}}"#,
    #"{"step":{"instruction":"click","target":"b1","post":{"exists":123}}}"#,
    #"{"step":{"instruction":"click","target":"[b1]","post":{"label":"[b1]","equals":"Saved"}}}"#,
    #"{"blocked":"no matching control is visible"}"#,
    #"{"needs_input":{"prompt":"Which file should I rename?","choices":["a.txt","b.txt"]}}"#,
    #"{"step":{"instruction":"invented","target":"ghost"}}"#,
    #"{"step":{"instruction":"far","target":[5000,5000]}}"#,
    #"{"step":{"instruction":"edge","target":[800,600]}}"#,
    #"{"step":{"instruction":"neg","target":[-0.0,0]}}"#,
    #"{"step":{"instruction":"exp","target":[1e2,2E1]}}"#,
    #"{"step":{"instruction":"huge","target":[1e400,1]}}"#,
    #"{"step":{"instruction":"  ","target":"b1"}}"#,
    #"{"step":{"instruction":7,"target":"b1"}}"#,
    #"{"step":{"instruction":"x","target":"  [b1]  "}}"#,
    #"{"step":{"instruction":"x","target":"[[s1]]"}}"#,
    #"{"step":{"instruction":"x","target":" "}}"#,
    #"{"step":{"instruction":"x","target":"b1","post":{}}}"#,
    #"{"step":{"instruction":"x","target":"b1","post":null}}"#,
    #"{"step":{"instruction":"x","target":"b1","post":"exists"}}"#,
    #"{"step":{"instruction":"x","target":"b1","post":{"exists":"b1","absent":"s1"}}}"#,
    #"{"step":{"instruction":"x","target":"b1","post":{"label":"b1","equals":5}}}"#,
    #"{"step":{"instruction":"x","target":"b1","post":{"label":"b1"}}}"#,
    #"{"step":{"instruction":"x","target":"b1","post":{"window_title":"  "}}}"#,
    #"{"step":{"instruction":"x","target":"b1","post":{"exists":"  "}}}"#,
    #"{"step":{"instruction":"x","target":"b1","post":{"absent":"[s1]"}}}"#,
    #"{"step":[]}"#, #"[]"#, #"{}"#, #"null"#, #""""#, #"{"done":true"#,
    "\u{FEFF}{\"done\":true}",
    #"{"done" : true}"#,
    #"{"needs_input":{"choices":["a"],"prompt":"Pick"}}"#,
    #"{"needs_input":{"prompt":"Pick","choices":[" a "]}}"#,
    #"{"needs_input":{"prompt":"Pick","choices":[1]}}"#,
    #"{"blocked":"why","blocked":"twice"}"#,
    #"{"step":{"instruction":"x","target":"b1"},"step":{"instruction":"y","target":"s1"}}"#,
    #"{"a":{"k":1},"b":{"k":2}}"#,
    #"{"step":{"instruction":"x \" , } ] { [ : \\","target":"b1"}}"#,
    #"{"step":{"instruction":"x","target":"b1",  }}"#,
    "{\"step\":{\"instruction\":\"x\",\"target\":\"b1\",\n\t}}",
    #"{"step":{"instruction":"x","target":[10,20,]}}"#,
    #"{"blocked":"😀"}"#,
    #"{"blocked":"\ud800"}"#,
    #"{"blocked":"a\u0000b"}"#,
    #"{"step":{"instruction":"x","target":{"y":2,"x":1}}}"#,
    #"{"step":{"instruction":"x","target":{"x":1,"y":2,"z":3}}}"#,
    #"{"step":{"instruction":"x","target":[1,2,3]}}"#,
    #"{"step":{"instruction":"x","target":["1",2]}}"#,
    #"{"step":{"instruction":"x","target":[null,2]}}"#,
    #"{"done":true,"done":true}"#,
    #"{"done":"true"}"#,
    #"{"needs_input":[]}"#,
    #"{"needs_input":{"prompt":"x","choices":"a"}}"#,
    #"{"blocked":5}"#,
]
func stepJSON(_ step: GuideStep) throws -> Any {
    var fields = try object(step) as! [String: Any]
    fields.removeValue(forKey: "id")
    return fields
}
var parsed: [Any] = []
for input in parseInputs {
    var entry: [String: Any] = ["input": input]
    do {
        switch try RuntimeGuidePlanner.parseNextStep(text: input, observation: plannerObservation) {
        case .step(let step): entry["next"] = ["step": try stepJSON(step)]
        case .complete: entry["next"] = ["complete": "explanationOnly"]
        case .blocked(let reason): entry["next"] = ["blocked": reason]
        case .needsInput(let prompt, let choices): entry["next"] = ["needsInput": ["prompt": prompt, "choices": choices]]
        }
    } catch {
        entry["nextError"] = errorName(error)
    }
    do {
        entry["path"] = try RuntimeGuidePlanner.parsePath(text: input, observation: plannerObservation).map(stepJSON)
    } catch {
        entry["pathError"] = errorName(error)
    }
    do {
        _ = try RuntimeGuidePlanner.strictJSONObject(input)
        entry["strict"] = true
    } catch {
        entry["strict"] = errorName(error)
    }
    parsed.append(entry)
}
let pathInputs = [
    #"{"steps":[{"instruction":"click Tags","target":"b1"},{"instruction":"click Share","target":"s1"}]}"#,
    #"{"steps":[]}"#,
    #"{"steps":[{"instruction":"click Tags","target":"b1"},{"instruction":"ghost","target":"invented"}]}"#,
    "{\"steps\":[" + (0..<26).map { #"{"instruction":"click \#($0)","target":"b1"}"# }.joined(separator: ",") + "]}",
    "{\"steps\":[" + (0..<25).map { #"{"instruction":"click \#($0)","target":"b1"}"# }.joined(separator: ",") + "]}",
    #"{"steps":[{"instruction":"x","target":"b1","post":{"exists":"s1"},"wait":true,"opens_window":false}]}"#,
    #"{"steps":[{"instruction":"x","target":null}]}"#,
    #"{"steps":[{"instruction":"x","target":"b1"}],"done":true}"#,
    #"{"steps":{"instruction":"x","target":"b1"}}"#,
    #"{"steps":[1]}"#,
    #"{"steps":null}"#,
]
for input in pathInputs {
    var entry: [String: Any] = ["input": input]
    do {
        entry["path"] = try RuntimeGuidePlanner.parsePath(text: input, observation: plannerObservation).map(stepJSON)
    } catch {
        entry["pathError"] = errorName(error)
    }
    parsed.append(entry)
}
var longText = String(repeating: " ", count: 65_537) + #"{"done":true}"#
parsed.append(["input": "65537 spaces then done", "strict": (try? RuntimeGuidePlanner.strictJSONObject(longText)) == nil ? "malformed" : "ok"])
longText = String(repeating: " ", count: 65_536 - 13) + #"{"done":true}"#
parsed.append(["input": "65536 bytes", "strict": (try? RuntimeGuidePlanner.strictJSONObject(longText)) == nil ? "malformed" : "ok"])
try write("planner-parse.json", json(parsed))

actor Prompts {
    var values: [String] = []
    func add(_ value: String) { values.append(value) }
}
var manyControls: [AXElement] = (0..<60).map {
    AXElement(stableID: "c\($0)", role: $0 % 7 == 0 ? .menu : .button, label: $0 % 5 == 0 ? nil : "Control \($0)",
              frame: AXElementFrame(x: 0, y: 0, width: 10, height: 10), isActionable: $0 % 11 != 3)
}
manyControls.insert(AXElement(stableID: "mi1", role: .menuItem, label: "Show Path Bar", frame: frame, isActionable: true), at: 30)
let promptObservations: [(String, GuideObservation)] = [
    ("finder", plannerObservation),
    ("menu", GuideObservation(snapshot: AXSnapshot(appBundleID: "com.apple.Notes", windowTitle: "Notes \"x\"", elements: manyControls),
                              screenshotData: Data([1, 2, 3]), screenshotMIMEType: "image/png")),
    ("empty", GuideObservation(snapshot: AXSnapshot(appBundleID: "com.example.none", windowTitle: "", elements: []))),
]
var progress = GuideProgress()
progress.recordCompleted(GuideStep(instruction: "Clicked Tags", target: .axElement(stableID: "b1")))
progress.recordUserConfirmed(GuideStep(instruction: "Opened the menu", target: .verbalOnly))
progress.recordCompleted(GuideStep(instruction: "Clicked Share", target: .verbalOnly))
let contexts: [(String, GuideContext)] = [
    ("empty", .empty),
    ("full", GuideContext(spatialRegionDescription: "the toolbar area", memoryContext: "- [preference] Prefers archive folders\n- two", goalPostcondition: .elementExists(stableID: "b1"), inputAnswer: "Work")),
]
var prompts: [Any] = []
for (observationName, observation) in promptObservations {
    for (contextName, context) in contexts {
        for useProgress in [false, true] {
            let capture = Prompts()
            let planner = RuntimeGuidePlanner(complete: { prompt, screenshot in
                await capture.add(prompt + "\n<<screenshot:\(screenshot.map { "\($0.0.count) \($0.1)" } ?? "none")>>")
                return #"{"step":{"instruction":"x","target":"b1","post":{"label":"b1","equals":"="}}} trailing"#
            })
            _ = try? await planner.nextStep(goal: "tag the file \"now\"", observation: observation, progress: useProgress ? progress : GuideProgress(), context: context)
            if !useProgress {
                _ = try? await planner.visiblePath(goal: "tag the file", observation: observation, context: context)
            }
            prompts.append(["observation": observationName, "context": contextName, "progress": useProgress, "prompts": await capture.values])
        }
    }
}
try write("planner-prompts.json", json(prompts))


let library = AppSkillLibrary(defaults: UserDefaults(suiteName: "perry-golden-\(UUID().uuidString)")!)
try write("skills.json", json(library.allSkills().map {
    ["bundleID": $0.bundleID, "displayName": $0.displayName, "source": $0.source.rawValue, "body": $0.body]
}))


let memoryDirectory = scratch.appendingPathComponent("memory", isDirectory: true)
var toggles: [MemoryRecord.Category: Bool] = [:]
toggles[.appWorkflow] = false
let memory = MemoryStore(storageDirectory: memoryDirectory, configuration: MemoryConfiguration(enabled: true, categoryToggles: toggles))
let memoryRecords = [
    MemoryRecord(id: uuid(20), category: .preference, appBundleID: "com.apple.finder", summary: "sorts by name", createdAt: Date(timeIntervalSince1970: 1_700_000_000)),
    MemoryRecord(id: uuid(21), category: .aboutYou, summary: "Manager is Priya", createdAt: Date(timeIntervalSince1970: 1_700_000_001.5), subject: "manager"),
    MemoryRecord(id: uuid(22), category: .pastSession, summary: "line one\r\nline \"two\"", createdAt: Date(timeIntervalSince1970: 1_699_999_999), expiresAt: Date(timeIntervalSince1970: 4_000_000_000)),
    MemoryRecord(id: uuid(23), category: .appWorkflow, summary: "blocked by toggle", createdAt: Date(timeIntervalSince1970: 1_700_000_002)),
    MemoryRecord(id: uuid(24), category: .aboutYou, summary: "Launch was last week", createdAt: Date(timeIntervalSince1970: 1_700_000_003), expiresAt: Date(timeIntervalSince1970: 1)),
]
var accepted: [Bool] = []
for record in memoryRecords { accepted.append(await memory.remember(record)) }
try write("memory/memory.json", Data(contentsOf: memoryDirectory.appendingPathComponent("memory.json")))
try write("memory/memory.json.backup", Data(contentsOf: memoryDirectory.appendingPathComponent("memory.json.backup")))
try write("memory/PROFILE.md", Data(contentsOf: memoryDirectory.appendingPathComponent("PROFILE.md")))
try write("memory/VOLATILE.md", Data(contentsOf: memoryDirectory.appendingPathComponent("VOLATILE.md")))
try write("memory/configuration.json", JSONEncoder().encode(MemoryConfiguration(enabled: true, categoryToggles: toggles)))
try write("memory/results.json", json([
    "accepted": accepted,
    "contextFinder": await memory.promptContext(appBundleID: "com.apple.finder") as Any,
    "contextNone": await memory.promptContext(appBundleID: nil) as Any,
    "contextLimit1": await memory.promptContext(appBundleID: "com.apple.finder", limit: 1) as Any,
    "contextLimit0": await memory.promptContext(appBundleID: "com.apple.finder", limit: 0) as Any,
    "recallPreference": await memory.recall(category: .preference, appBundleID: nil).map(\.summary),
]))


let saveTarget = RoutineTarget(role: "button", label: "Save")
let fieldTarget = RoutineTarget(role: "textField", label: "Search", subrole: "AXSearchField")
let routine = try LearnedRoutine(
    id: uuid(30), name: "  Save a \"report\"  ", appBundleIDs: ["com.example.app", "com.example.helper"],
    steps: [
        RoutineStep(summary: "Click Save", target: saveTarget, action: .click),
        RoutineStep(summary: "Double-click it", target: saveTarget, action: .doubleClick, outcome: "opened"),
        RoutineStep(summary: "Type", target: fieldTarget, action: .typeText(.literal("quarterly é\n"))),
        RoutineStep(summary: "Ask", target: fieldTarget, action: .typeText(.parameter(name: "q", prompt: "What?"))),
        RoutineStep(summary: "Press return", action: .pressKey("return")),
        RoutineStep(summary: "Press Command-Shift-S", action: .hotkey(key: "s", modifiers: ["command", "shift"])),
        RoutineStep(summary: "Wait", action: .wait(milliseconds: 400)),
        RoutineStep(summary: "Do it yourself", action: .click, requiresHuman: true),
    ],
    revision: 3, provenance: .tested, verifiedRuns: 2, createdAt: Date(timeIntervalSinceReferenceDate: 750_000_000.25)
)
try write("routine.md", RoutineDocument.encode(routine))
try write("routine.json", JSONEncoder().encode(routine))
try write("routine-synthesis-prompt.txt", Data(RoutineSynthesis.prompt(for: routine).utf8))

let demonstrations: [(String, RecordedDemonstration)] = [
    ("fold", RecordedDemonstration(bundleID: "com.example.app", events: [.click(fieldTarget), .typed(text: "quarterly report that is long", into: fieldTarget), .click(saveTarget)])),
    ("withheld", RecordedDemonstration(bundleID: "com.example.app", events: [.click(fieldTarget), .typedWithheld(into: fieldTarget), .click(saveTarget), .typedWithheld(into: nil)])),
    ("merge", RecordedDemonstration(bundleID: "com.example.app", events: [.typed(text: "hello", into: fieldTarget), .typed(text: " world", into: fieldTarget), .typed(text: "elsewhere", into: saveTarget), .typed(text: "x", into: nil), .typed(text: "y", into: nil)])),
    ("keys", RecordedDemonstration(bundleID: "com.example.app", events: [.click(saveTarget), .keyPress("return"), .chord(key: "s", modifiers: ["command", "shift"]), .chord(key: "tab", modifiers: ["option"]), .chord(key: "é", modifiers: [])])),
    ("mixed", RecordedDemonstration(bundleID: "com.example.app", events: [.click(RoutineTarget(role: "button")), .unrecognizedClick, .doubleClick(saveTarget), .click(fieldTarget), .typed(text: "into other", into: saveTarget)])),
    ("clipped", RecordedDemonstration(bundleID: "com.example.app", events: [.typed(text: "123456789012345678901234", into: nil), .typed(text: "1234567890123456789012345", into: fieldTarget), .typed(text: "e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}e\u{301}", into: saveTarget)])),
]
var inferred: [Any] = []
for (name, demonstration) in demonstrations {
    let result = try RoutineInference.infer(demonstration: demonstration, name: name)
    inferred.append(["name": name, "steps": try object(result.steps), "parameters": result.requiredParameters.map { [$0.name, $0.prompt] }])
}
try write("routine-inference.json", json(inferred))

let synthesisInputs = [
    #"{"name":"Save a draft","stepSummaries":["a","b","c","d","e","f","g","h"]}"#,
    "```json\n{\"name\":\"\(String(repeating: "x", count: 200))\",\"stepSummaries\":[\" One \",\"\",\"x\",\"x\",\"x\",\"x\",\"x\",\"\(String(repeating: "y", count: 121))\"]}\n```",
    #"{"name":"x","stepSummaries":["only one"]}"#,
    #"{"name":"x","stepSummaries":["a","b","c","d","e","f","g","h"],"extra":true}"#,
    "not json",
    "```\n{\"name\":\"  \",\"stepSummaries\":[\"a\",\"b\",\"c\",\"d\",\"e\",\"f\",\"g\",\"h\"]}```",
    #"{"name":"x","stepSummaries":["a","b","c","d","e","f","g",1]}"#,
]
var synthesis: [Any] = []
for input in synthesisInputs {
    do {
        let polished = try RoutineSynthesis.apply(raw: input, to: routine)
        synthesis.append(["input": input, "name": polished.name, "summaries": polished.steps.map(\.summary)])
    } catch {
        synthesis.append(["input": input, "error": errorName(error)])
    }
}
try write("routine-synthesis.json", json(synthesis))

let routineDocuments: [String] = [
    String(decoding: try RoutineDocument.encode(routine), as: UTF8.self),
    "# no fence",
    "```json\n{\"schemaVersion\":1,\"id\":\"\(uuid(31).uuidString)\",\"name\":\"Old\",\"bundleID\":\"com.example.app\",\"steps\":[{\"summary\":\"Click Save\",\"target\":{\"role\":\"button\",\"label\":\"Save\"},\"action\":{\"click\":{}}}],\"createdAt\":0}\n```\n",
    "  ```json  \n{\"schemaVersion\":1,\"id\":\"\(uuid(31).uuidString)\",\"name\":\"Old\",\"appBundleIDs\":[\"a.b\"],\"steps\":[{\"summary\":\"S\",\"action\":{\"hotkey\":{\"key\":\"s\",\"modifiers\":[\"command\"]}}}],\"createdAt\":5}\n ``` \n",
    "```json\n{\"schemaVersion\":1,\"id\":\"\(uuid(31).uuidString)\",\"name\":\"Old\",\"appBundleIDs\":[\"a.b\"],\"steps\":[{\"summary\":\"S\",\"action\":{\"click\":{}},\"extra\":1}],\"createdAt\":5}\n```",
    "```json\n{\"schemaVersion\":2,\"id\":\"\(uuid(31).uuidString)\",\"name\":\"Old\",\"appBundleIDs\":[\"a.b\"],\"steps\":[{\"summary\":\"S\",\"action\":{\"click\":{}}}],\"createdAt\":5}\n```",
    "```json\n{\"schemaVersion\":1,\"id\":\"\(uuid(31).uuidString)\",\"name\":\"Old\",\"appBundleIDs\":[\"a b\"],\"steps\":[{\"summary\":\"S\",\"action\":{\"click\":{}}}],\"createdAt\":5}\n```",
    "```json\n{\"schemaVersion\":1,\"id\":\"\(uuid(31).uuidString)\",\"name\":\"Old\",\"appBundleIDs\":[],\"bundleID\":\"a.b\",\"steps\":[{\"summary\":\"S\",\"action\":{\"click\":{}}}],\"createdAt\":5}\n```",
    "```json\n{\"schemaVersion\":1,\"id\":\"\(uuid(31).uuidString)\",\"name\":\"Old\",\"appBundleIDs\":[\"a.b\"],\"steps\":[{\"summary\":\"S\",\"action\":{\"click\":{},\"wait\":{\"milliseconds\":1}}}],\"createdAt\":5}\n```",
    "```json\n{\"schemaVersion\":1,\"id\":\"\(uuid(31).uuidString)\",\"name\":\"Old\",\"appBundleIDs\":[\"a.b\"],\"steps\":[{\"summary\":\"S\",\"action\":{\"typeText\":{\"_0\":{\"parameter\":{\"name\":\"n\",\"prompt\":\"p\",\"extra\":1}}}}}],\"createdAt\":5,\"revision\":0}\n```",
    "```json\n{\"schemaVersion\":1,\"id\":\"\(uuid(31).uuidString)\",\"name\":\"Old\",\"appBundleIDs\":[\"a.b\"],\"steps\":[{\"summary\":\"S\",\"action\":{\"wait\":{\"milliseconds\":1.0}},\"requiresHuman\":null}],\"createdAt\":5,\"provenance\":\"tested\",\"verifiedRuns\":9,\"parameters\":[\"anything\"]}\n```",
    "```json\n[1]\n```",
    "```json\n{\"schemaVersion\":1}",
]
var documentResults: [Any] = []
for input in routineDocuments {
    do {
        let decoded = try RoutineDocument.decode(Data(input.utf8))
        documentResults.append(["input": input, "output": try object(decoded)])
    } catch {
        documentResults.append(["input": input, "error": errorName(error)])
    }
}
try write("routine-documents.json", json(documentResults))

func replayObservation(_ elements: [AXElement], bundleID: String = "com.example.app", shot: Data? = Data("baseline-pixels".utf8), windowID: Int64? = 7) -> GuideObservation {
    GuideObservation(snapshot: AXSnapshot(appBundleID: bundleID, windowTitle: "Main", elements: elements), processID: 42, windowID: windowID, connectionGeneration: 3, screenshotData: shot)
}
let replayElements = [
    AXElement(stableID: "ax-save", role: .button, label: "Save", frame: frame, isActionable: true),
    AXElement(stableID: "ax-search", role: .textField, label: "Search", frame: frame, isActionable: true, subrole: "AXSearchField"),
    AXElement(stableID: "ax-raw", role: .other, label: "Raw", frame: frame, isActionable: true, rawRole: "AXRow"),
]
let replayCases: [(String, LearnedRoutine, GuideObservation, [String: String])] = [
    ("full", routine, replayObservation(replayElements), ["q": "invoices"]),
    ("missing-parameter", routine, replayObservation(replayElements), [:]),
    ("wrong-app", routine, replayObservation(replayElements, bundleID: "com.other"), ["q": "x"]),
    ("second-bundle", routine, replayObservation(replayElements, bundleID: "com.example.helper"), ["q": "x"]),
    ("no-window", routine, replayObservation(replayElements, windowID: nil), ["q": "x"]),
    ("big-window", routine, replayObservation(replayElements, windowID: Int64(UInt32.max) + 1), ["q": "x"]),
    ("no-shot", routine, replayObservation(replayElements, shot: Data()), ["q": "x"]),
    ("raw-role", try LearnedRoutine(name: "Raw", appBundleIDs: ["com.example.app"], steps: [RoutineStep(summary: "Click Raw", target: RoutineTarget(role: "AXRow", label: "Raw"), action: .click)]), replayObservation(replayElements), [:]),
    ("deferred", try LearnedRoutine(name: "Defer", appBundleIDs: ["com.example.app"], steps: [RoutineStep(summary: "Click Save", target: saveTarget, action: .click), RoutineStep(summary: "Click Gone", target: RoutineTarget(role: "button", label: "Gone"), action: .click)]), replayObservation(replayElements), [:]),
    ("first-missing", try LearnedRoutine(name: "Missing", appBundleIDs: ["com.example.app"], steps: [RoutineStep(summary: "Click Gone", target: RoutineTarget(role: "button", label: "Gone"), action: .click)]), replayObservation(replayElements), [:]),
    ("only-wait", try LearnedRoutine(name: "Wait", appBundleIDs: ["com.example.app"], steps: [RoutineStep(summary: "Wait", action: .wait(milliseconds: 1))]), replayObservation(replayElements), [:]),
    ("hyper", try LearnedRoutine(name: "Hyper", appBundleIDs: ["com.example.app"], steps: [RoutineStep(summary: "Press", action: .hotkey(key: "s", modifiers: ["hyper"]))]), replayObservation(replayElements), [:]),
    ("bad-key", try LearnedRoutine(name: "Key", appBundleIDs: ["com.example.app"], steps: [RoutineStep(summary: "Press", action: .pressKey("weird key"))]), replayObservation(replayElements), [:]),
    ("untargeted-click", try LearnedRoutine(name: "Click", appBundleIDs: ["com.example.app"], steps: [RoutineStep(summary: "Click", action: .click)]), replayObservation(replayElements), [:]),
]
var replays: [Any] = []
for (name, replayRoutine, observation, parameters) in replayCases {
    do {
        let plan = try RoutineReplay.plan(routine: replayRoutine, observation: observation, taskID: TaskID("t"), parameters: parameters)
        var canonical = try JSONSerialization.jsonObject(with: plan.canonicalData()) as! [String: Any]
        canonical["planID"] = "PLAN"
        var bindings: [Any] = []
        for action in plan.actions {
            do {
                if let binding = try RoutineReplay.binding(for: action, of: replayRoutine, in: observation) {
                    bindings.append(["command": try object(binding.command), "baseline": binding.baselineSHA256 as Any])
                } else {
                    bindings.append(NSNull())
                }
            } catch {
                bindings.append(["error": errorName(error)])
            }
        }
        replays.append(["name": name, "plan": canonical, "stepIndexes": plan.actions.map { RoutineReplay.stepIndex(of: $0) as Any }, "bindings": bindings])
    } catch {
        replays.append(["name": name, "error": errorName(error)])
    }
}
try write("routine-replay.json", json(replays))


let workspace = scratch.appendingPathComponent("workspace", isDirectory: true)
try fm.createDirectory(at: workspace, withIntermediateDirectories: true)
func writeAction(_ id: String, _ path: String, _ contents: String) throws -> ExecutableAction {
    try ExecutableAction(
        id: ActionID(id), summary: "Create \(path)", approvalRequirement: .action,
        operation: .transform(workspace: workspace, command: .createUTF8File(path: path, contents: contents)),
        postcondition: .fileContents(contents)
    )
}
let contents = "  e\u{301}\r\n\t🍐\n  "
let planOne = try PerryRuntimes.ExecutionPlan(planID: uuid(40), taskID: TaskID("task-one"), goal: "Write \"one\"", actions: [try writeAction("write", "one.txt", contents)], requestedScopes: [.workspaceWrite])
let planTwo = try PerryRuntimes.ExecutionPlan(planID: uuid(41), taskID: TaskID("task-two"), goal: "Write two", actions: [try writeAction("write-a", "a.txt", "a"), try writeAction("write-b", "b.txt", "b")], requestedScopes: [.workspaceWrite])
let tasksFile = scratch.appendingPathComponent("tasks/tasks.json")
let coordinator = TaskCoordinator(fileURL: tasksFile)
func snapshotTasks(_ name: String) throws {
    try write("tasks/\(name).json", Data(contentsOf: tasksFile))
}
let runtime = WorkspaceFileRuntime(baseURL: workspace)
let queuedOne = try await coordinator.enqueue(executablePlan: planOne)
try snapshotTasks("queued")
let preparedOne = try await coordinator.approveWorkspaceAction(id: queuedOne.id, expectedRevision: queuedOne.revision)
try snapshotTasks("prepared")
let dispatchedOne = try await coordinator.beginWorkspaceDispatch(id: queuedOne.id, expectedRevision: preparedOne.revision)
try snapshotTasks("dispatched")
_ = try await coordinator.requestCancellation(id: dispatchedOne.id)
try snapshotTasks("dispatched-cancel")
let agent = try await coordinator.enqueue(agentPlan: AgentTaskPlan(goal: "Reconcile é", threadID: uuid(42)), taskID: TaskID("task-agent"))
_ = try await coordinator.beginAgentRun(id: agent.id, expectedRevision: agent.revision)
let queuedTwo = try await coordinator.enqueue(executablePlan: planTwo)
let preparedTwo = try await coordinator.approveWorkspaceAction(id: queuedTwo.id, expectedRevision: queuedTwo.revision)
let partialTwo = try await coordinator.executeWorkspaceAction(id: queuedTwo.id, expectedRevision: preparedTwo.revision, runtime: runtime)
try snapshotTasks("partial")
let secondTwo = try await coordinator.approveWorkspaceAction(id: queuedTwo.id, expectedRevision: partialTwo.revision)
let doneTwo = try await coordinator.executeWorkspaceAction(id: queuedTwo.id, expectedRevision: secondTwo.revision, runtime: runtime)
try snapshotTasks("complete-unreported")
_ = try await coordinator.finishWorkspaceTask(id: queuedTwo.id, expectedRevision: doneTwo.revision)
try snapshotTasks("terminal")
try write("tasks/terminal.json.backup", Data(contentsOf: tasksFile.appendingPathExtension("backup")))
_ = try await coordinator.recoverInterruptedRuns()
try snapshotTasks("recovered")

let legacyGrant = try ExecutionApprovalGrant(plan: planOne, scope: .action(planOne.actions[0].id))
let legacyReceipt = try await WorkspaceFileRuntime(baseURL: workspace).execute(
    plan: planOne, actionID: planOne.actions[0].id,
    grantID: try { () async throws -> UUID in
        let registry = ExecutionApprovalRegistry(restoringOwnedGrants: [legacyGrant])
        _ = registry
        return legacyGrant.id
    }(),
    registry: ExecutionApprovalRegistry(restoringOwnedGrants: [legacyGrant])
)
let legacyAttempt = WorkspaceActionJournal.Attempt(actionIndex: 0, grant: legacyGrant)
var legacyJournals: [String: Any] = [:]
for (name, journal) in [
    ("prepared", WorkspaceActionJournal.prepared(legacyAttempt)),
    ("dispatched", WorkspaceActionJournal.dispatched(legacyAttempt)),
    ("verified", WorkspaceActionJournal.verified(legacyAttempt, legacyReceipt)),
] {
    legacyJournals[name] = String(decoding: try JSONEncoder().encode(journal), as: UTF8.self)
}
try write("journals/legacy.json", json(legacyJournals))
let plan1Object = try object(planOne)
func legacyTask(state: String, next: Int, inFlight: String?, intent: String, journal: WorkspaceActionJournal, revision: UUID) throws -> [String: Any] {
    var task: [String: Any] = [
        "id": "task-one", "revision": revision.uuidString, "planKind": "executable", "executionPlan": plan1Object,
        "state": state, "nextStepIndex": next, "intent": intent, "recoveryDisposition": "current",
        "workspaceJournal": try object(journal),
    ]
    if let inFlight { task["inFlightStepID"] = inFlight }
    return task
}
let v4 = try JSONSerialization.data(withJSONObject: ["version": 4, "tasks": [
    try legacyTask(state: "running", next: 1, inFlight: nil, intent: "none", journal: .verified(legacyAttempt, legacyReceipt), revision: uuid(50)),
]], options: [.sortedKeys])
try write("tasks/v4-verified.json", v4)
let migrated = try JSONDecoder().decode(PersistedTaskStore.self, from: v4)
let encoder = JSONEncoder()
encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
try write("tasks/v4-verified-migrated.json", encoder.encode(PersistedTaskStore(tasks: migrated.tasks)))
let v4Prepared = try JSONSerialization.data(withJSONObject: ["version": 4, "tasks": [
    try legacyTask(state: "ready", next: 0, inFlight: nil, intent: "none", journal: .prepared(legacyAttempt), revision: uuid(51)),
]], options: [.sortedKeys])
try write("tasks/v4-prepared.json", v4Prepared)
try write("tasks/v4-prepared-migrated.json", encoder.encode(PersistedTaskStore(tasks: try JSONDecoder().decode(PersistedTaskStore.self, from: v4Prepared).tasks)))

let preparedObject = try object(preparedOne) as! [String: Any]
let dispatchedObject = try object(dispatchedOne) as! [String: Any]
let partialObject = try object(partialTwo) as! [String: Any]
let doneObject = try object(doneTwo) as! [String: Any]
let queuedObject = try object(queuedOne) as! [String: Any]
let agentObject = try object(agent) as! [String: Any]
var lifecycle: [Any] = []
let states = ["queued", "ready", "running", "paused", "completed", "blocked", "failed"]
let intents = ["none", "pause", "cancel"]
for (name, base) in [("queued", queuedObject), ("prepared", preparedObject), ("dispatched", dispatchedObject), ("partial", partialObject), ("complete", doneObject), ("agent", agentObject)] {
    for state in states {
        for intent in intents {
            var fields = base
            fields["state"] = state
            fields["intent"] = intent
            let data = try JSONSerialization.data(withJSONObject: fields, options: [.sortedKeys])
            var entry: [String: Any] = ["record": name, "state": state, "intent": intent]
            do {
                let record = try JSONDecoder().decode(TaskRecord.self, from: data)
                entry["decoded"] = true
                entry["disposition"] = record.recoveryDisposition.rawValue
                do {
                    _ = try PersistedTaskStore(tasks: [record]).validatedRecords(maximumTasks: nil)
                    entry["valid"] = true
                } catch {
                    entry["valid"] = errorName(error)
                }
                entry["flags"] = [
                    "toApprove": record.workspaceActionToApprove?.id.rawValue as Any,
                    "canResume": record.canResumeWorkspaceTask,
                    "canReport": record.canReportWorkspaceTask,
                    "canResumeAgent": record.canResumeAgentTask,
                    "canStart": record.canStartAutomatically,
                    "reconcile": record.requiresReconciliation,
                ]
            } catch {
                entry["decoded"] = errorName(error)
            }
            lifecycle.append(entry)
        }
    }
}
try write("tasks/lifecycle.json", json(lifecycle))

var recordMutations: [Any] = []
let mutations: [(String, [String: Any], (inout [String: Any]) -> Void)] = [
    ("id", queuedObject, { $0["id"] = "unrecognized" }),
    ("goal", queuedObject, { $0["goal"] = "unrecognized" }),
    ("goal-null", queuedObject, { $0["goal"] = NSNull() }),
    ("planKind", queuedObject, { $0["planKind"] = "unrecognized" }),
    ("revision", queuedObject, { $0["revision"] = "unrecognized" }),
    ("revision-lower", queuedObject, { $0["revision"] = ($0["revision"] as! String).lowercased() }),
    ("agent-execution-plan", agentObject, { $0["executionPlan"] = "unrecognized" }),
    ("agent-journal", agentObject, { $0["workspaceJournal"] = preparedObject["workspaceJournal"] }),
    ("agent-next-1", agentObject, { $0["nextStepIndex"] = 1 }),
    ("next-2", queuedObject, { $0["nextStepIndex"] = 2 }),
    ("next-negative", queuedObject, { $0["nextStepIndex"] = -1 }),
    ("next-float", queuedObject, { $0["nextStepIndex"] = 0.0 }),
    ("next-1-no-journal", queuedObject, { $0["nextStepIndex"] = 1 }),
    ("inflight-and-suspended", preparedObject, { $0["inFlightStepID"] = "write"; $0["suspendedStepID"] = "write" }),
    ("suspended-wrong", queuedObject, { $0["suspendedStepID"] = "other" }),
    ("suspended-right-no-journal", queuedObject, { $0["suspendedStepID"] = "write" }),
    ("inflight-null", queuedObject, { $0["inFlightStepID"] = NSNull() }),
    ("disposition-restored", preparedObject, { $0["recoveryDisposition"] = "restoredBackup" }),
    ("disposition-stale", preparedObject, { $0["recoveryDisposition"] = "staleLegacyApproval" }),
    ("disposition-unknown", preparedObject, { $0["recoveryDisposition"] = "other" }),
    ("intent-missing", preparedObject, { $0.removeValue(forKey: "intent") }),
    ("journal-null", preparedObject, { $0["workspaceJournal"] = NSNull() }),
    ("extra-field", preparedObject, { $0["future"] = 1 }),
    ("plan-unknown-field", queuedObject, { var plan = $0["executionPlan"] as! [String: Any]; plan["x"] = 1; $0["executionPlan"] = plan }),
    ("id-empty", agentObject, { $0["id"] = " " }),
]
for (name, base, mutate) in mutations {
    var fields = base
    mutate(&fields)
    let data = try JSONSerialization.data(withJSONObject: fields, options: [.sortedKeys])
    do {
        let record = try JSONDecoder().decode(TaskRecord.self, from: data)
        recordMutations.append(["name": name, "decoded": true, "state": record.state.rawValue, "disposition": record.recoveryDisposition.rawValue, "next": record.checkpoint.nextStepIndex])
    } catch {
        recordMutations.append(["name": name, "decoded": errorName(error)])
    }
}
try write("tasks/record-mutations.json", json(recordMutations))

var stores: [Any] = []
let storeInputs: [(String, Any)] = [
    ("version-9001", ["version": 9001, "tasks": []]),
    ("version-0", ["version": 0, "tasks": []]),
    ("version-2-junk", ["version": 2, "tasks": [["planKind": "legacy"], ["anything": 1]]]),
    ("version-2-non-object", ["version": 2, "tasks": [1]]),
    ("version-2-plankind-number", ["version": 2, "tasks": [["planKind": 1]]]),
    ("version-5-legacy", ["version": 5, "tasks": [["planKind": "legacy", "junk": 1], queuedObject]]),
    ("duplicate", ["version": 5, "tasks": [queuedObject, queuedObject]]),
    ("grant-reuse", ["version": 5, "tasks": [preparedObject, { var copy = preparedObject; copy["id"] = "task-copy"; var plan = copy["executionPlan"] as! [String: Any]; plan["taskID"] = "task-copy"; copy["executionPlan"] = plan; return copy }()]]),
    ("version-float", ["version": 5.0, "tasks": []]),
    ("missing-tasks", ["version": 5]),
    ("tasks-null", ["version": 5, "tasks": NSNull()]),
]
for (name, input) in storeInputs {
    let data = try JSONSerialization.data(withJSONObject: input, options: [.sortedKeys])
    do {
        let store = try JSONDecoder().decode(PersistedTaskStore.self, from: data)
        do {
            let records = try store.validatedRecords(maximumTasks: 8)
            stores.append(["name": name, "ids": records.keys.map(\.rawValue).sorted()])
        } catch {
            stores.append(["name": name, "validation": errorName(error)])
        }
    } catch {
        stores.append(["name": name, "decoding": errorName(error), "description": error.localizedDescription])
    }
}
try write("tasks/stores.json", json(stores))


let descriptions: [String: Any] = [
    "coordinator": [
        TaskCoordinatorError.duplicateID("x"), .capacityReached, .invalidID, .notFound("x"),
        .invalidCheckpoint(nextStepIndex: 1, stepCount: 2), .invalidTransition(id: "x", state: .paused),
        .invalidApproval(id: "x", stepID: "s"), .unsupportedExecutableAction(actionID: "a\"b", reason: "why"),
        .persistenceFailed("reason"),
    ].map { [$0.localizedDescription, "\($0)"] },
    "planner": [
        GuidePlannerError.invalidTarget("d"), .protectedWindow, .malformedResponse("m"), .blocked("b"), .explanationEnded,
        .needsInput(prompt: "p", choices: ["a"]),
    ].map { $0.localizedDescription },
    "replay": [
        RoutineReplayError.wrongApplication, .windowIdentityUnavailable, .targetNotFound(step: 0), .ambiguousTarget(step: 2),
        .missingParameter("q\"x"), .missingVisualBaseline(step: 1), .noExecutableSteps, .unsupportedShortcut(step: 3),
    ].map { $0.localizedDescription },
    "store": [
        TaskStoreError.unsupportedVersion(9), .tooManyTasks(limit: 1, actual: 2), .duplicateID("d"), .terminalTask("t"),
        .invalidState("i", "why"),
    ].map { $0.localizedDescription },
    "undo": [WorkspaceUndoError.notUndoable("n"), .conflicted("c"), .failed("f")].map { $0.localizedDescription },
    "journal": [
        WorkspaceExecutionJournalError.completedIndexMismatch(expected: 1, actual: 2), .currentAfterCompletedPlan,
        .duplicateAttempt(uuid(1)), .checkpointMismatch(expected: TaskCheckpoint(nextStepIndex: 1, inFlightStepID: "a"), actual: TaskCheckpoint()),
        .legacyMissingPrefix(index: 1), .invalidLegacyJournal,
    ].map { "\($0)" },
]
try write("descriptions.json", json(descriptions))


let undoWorkspace = scratch.appendingPathComponent("undo-ws", isDirectory: true)
let undoTrash = scratch.appendingPathComponent("undo-trash", isDirectory: true)
try fm.createDirectory(at: undoWorkspace.appendingPathComponent("reports"), withIntermediateDirectories: true)
try fm.createDirectory(at: undoTrash, withIntermediateDirectories: true)
try Data("hello".utf8).write(to: undoWorkspace.appendingPathComponent("reports/q3.txt"))
try Data("hello".utf8).write(to: undoWorkspace.appendingPathComponent("c.txt"))
try Data("gone".utf8).write(to: undoTrash.appendingPathComponent("Perry-entry"))
func lstatIdentity(_ url: URL) -> (UInt64, UInt64) {
    var info = stat()
    _ = lstat(url.path, &info)
    return (UInt64(info.st_dev), UInt64(info.st_ino))
}
let (cDevice, cInode) = lstatIdentity(undoWorkspace.appendingPathComponent("c.txt"))
let (eDevice, eInode) = lstatIdentity(undoTrash.appendingPathComponent("Perry-entry"))
func undoReceipt(_ effect: WorkspaceFileExecutionEffect) -> WorkspaceFileExecutionReceipt {
    WorkspaceFileExecutionReceipt(planID: uuid(60), actionID: ActionID("a1"), planDigest: "d", effect: effect)
}
let undoEngine = WorkspaceUndoEngine(workspace: undoWorkspace, trashURL: undoTrash)
let undoCases: [(String, [WorkspaceFileExecutionEffect])] = [
    ("folder-and-file", [.createdDirectory(path: "reports"), .createdFile(path: "reports/q3.txt", byteCount: 5)]),
    ("rename-chain", [.renamed(source: "a.txt", destination: "b.txt", device: cDevice, inode: cInode), .renamed(source: "b.txt", destination: "c.txt", device: cDevice, inode: cInode)]),
    ("trash", [.trashed(source: "gone.txt", entryName: "Perry-entry", device: eDevice, inode: eInode)]),
    ("restored", [.restored(source: "c.txt", entryName: "e", device: cDevice, inode: cInode)]),
    ("changed-size", [.createdFile(path: "c.txt", byteCount: 4)]),
    ("not-empty", [.createdDirectory(path: "reports")]),
    ("missing-file", [.createdFile(path: "missing.txt", byteCount: 1)]),
    ("dir-is-file", [.createdDirectory(path: "c.txt")]),
    ("file-is-dir", [.createdFile(path: "reports", byteCount: 0)]),
    ("traversal", [.createdFile(path: "../escape.txt", byteCount: 1)]),
    ("absolute", [.createdFile(path: "/etc/passwd", byteCount: 1)]),
    ("dot", [.createdFile(path: "reports/./q3.txt", byteCount: 5)]),
    ("empty-component", [.createdFile(path: "reports//q3.txt", byteCount: 5)]),
    ("trailing-slash", [.createdFile(path: "c.txt/", byteCount: 5)]),
    ("legacy", [.legacy(path: "x", byteCount: 1)]),
    ("bad-entry", [.trashed(source: "gone.txt", entryName: "a/b", device: 1, inode: 2)]),
    ("dotdot-entry", [.trashed(source: "gone.txt", entryName: "..", device: 1, inode: 2)]),
    ("occupied", [.trashed(source: "c.txt", entryName: "Perry-entry", device: eDevice, inode: eInode)]),
    ("wrong-identity", [.renamed(source: "a.txt", destination: "c.txt", device: cDevice, inode: cInode &+ 1)]),
    ("vacated-then-occupied", [.renamed(source: "z.txt", destination: "c.txt", device: cDevice, inode: cInode), .createdFile(path: "z.txt", byteCount: 5)]),
]
var undoResults: [Any] = []
for (name, effects) in undoCases {
    let receipts = effects.map(undoReceipt)
    var entry: [String: Any] = ["name": name, "descriptions": receipts.map { undoEngine.inverseDescription(for: $0) as Any }]
    do {
        let plan = try undoEngine.inversePlan(receipts: receipts, goal: "Undo", taskID: TaskID("undo"))
        entry["actions"] = try plan.actions.map { action -> Any in
            guard case .transform(_, let command) = action.operation else { return NSNull() }
            var postcondition = try object(action.postcondition) as! [String: Any]
            for key in postcondition.keys { postcondition[key] = "identity" }
            return ["summary": action.summary, "command": try object(command), "postcondition": postcondition, "approval": "\(action.approvalRequirement)"]
        }
    } catch {
        entry["error"] = errorName(error)
    }
    undoResults.append(entry)
}
try write("undo.json", json(undoResults))

print("wrote \(try fm.contentsOfDirectory(atPath: out.path).count) entries to \(out.path)")
