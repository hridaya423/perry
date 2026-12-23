import PerryBrain
import XCTest
@testable import Perry

final class SpokenStepsTests: XCTestCase {
    func testSplitsARequestIntoItsSteps() {
        let cases: [(String, [String])] = [
            ("Open Clock, go to the stopwatch and start it.", ["open clock", "go to the stopwatch", "start it"]),
            ("open clock go to the stopwatch and start it", ["open clock", "go to the stopwatch", "start it"]),
            ("open clock click alarms click world clock then go to the stopwatch", ["open clock", "click alarms", "click world clock", "go to the stopwatch"]),
            ("Open the right click menu", ["open the right click menu"]),
            ("Click the click track", ["click the click track"]),
            ("Please open Clock and then click Timers", ["open clock", "click timers"]),
            ("Open Calculator and work out 48 times 125", ["open calculator", "work out 48 times 125"]),
            ("Open Safari then bookmarks", ["open safari", "click bookmarks"]),
            ("Click Go to Folder", ["click go to folder"]),
            ("Open Black and White", ["open black and white"]),
            ("Click Find and Replace", ["click find and replace"]),
            ("Click Stopwatch", ["click stopwatch"]),
            ("Can you open Clock for me and go to the stopwatch, please?", ["open clock", "go to the stopwatch"]),
        ]
        for (said, steps) in cases { XCTAssertEqual(SpokenSteps(said).steps, steps, said) }
        XCTAssertTrue(SpokenSteps("Open Clock, go to the stopwatch and start it.").isLiteral)
        XCTAssertFalse(SpokenSteps("Open Calculator and work out 48 times 125").isLiteral)
        XCTAssertEqual(SpokenSteps.request("start it"), "click start")
        XCTAssertEqual(SpokenSteps.onItsPage("start the stopwatch")?.page, "go to stopwatch")
        XCTAssertEqual(SpokenSteps.onItsPage("start the stopwatch")?.press, "click start")
        XCTAssertNil(SpokenSteps.onItsPage("start it"))
        XCTAssertEqual(SpokenSteps.isAlready("click start", page: "stopwatch", showing: ["Lap", "Stop"]), "The stopwatch is already running.")
        XCTAssertEqual(SpokenSteps.isAlready("click stop", page: "timer", showing: ["Start", "Cancel"]), "The timer is already stopped.")
        XCTAssertNil(SpokenSteps.isAlready("click start", page: "stopwatch", showing: ["Start", "Stop"]))
        XCTAssertNil(SpokenSteps.isAlready("click start", page: "stopwatch", showing: ["Lap"]))
        XCTAssertNil(SpokenSteps.isAlready("click reset", page: "stopwatch", showing: ["Lap", "Stop"]))
        XCTAssertFalse(SpokenSteps("open clock and start it").pointsAtSomething)
        XCTAssertTrue(SpokenSteps("open clock and click that").pointsAtSomething)
    }

    func testWaitsUntilTheUserHasMovedOn() {
        let heard = [
            ("Open", 0), ("Open Clock", 0), ("Open Clock,", 0), ("Open Clock, go", 0), ("Open Clock, go to", 1),
            ("Open Clock, go to the stopwatch", 1), ("Open Clock, go to the stopwatch and", 1), ("Open Clock, go to the stopwatch and start", 1),
            ("Open Clock, go to the stopwatch and start it", 2),
        ]
        for (text, count) in heard { XCTAssertEqual(SpokenSteps.ready(text).count, count, text) }
        XCTAssertEqual(SpokenSteps.ready("Open Clock and go") { $0 == "open clock" }, ["open clock"])
        XCTAssertEqual(SpokenSteps.ready("Click Save and close") { $0 == "open clock" }, [])
        XCTAssertEqual(SpokenSteps.ready("open clock work out 9") { $0 == "open clock" }, ["open clock"])
        XCTAssertEqual(SpokenSteps.ready("open clock work out 9"), [])
        XCTAssertEqual(SpokenSteps("Open Calculator work out 9 times 9 then open Clock").remaining(after: ["open calculator"]), ["work out 9 times 9", "open clock"])
        XCTAssertEqual(SpokenSteps("Click Disk, then Energy").steps, ["click disk", "click energy"])
        XCTAssertEqual(SpokenSteps("Open Notes, then a poem about rain and the sea").steps, ["open notes", "a poem about rain and the sea"])
        for text in ["Open Clock, no wait, open Calendar", "Open Clock and go to the timer if it's late", "What if I open Clock and go to timers?",
                     "Don't open Clock, open Calendar now", "Open Clock or go to Calendar", "Type hello and go to Clock now"] {
            XCTAssertEqual(SpokenSteps.ready(text), [], text)
        }
        XCTAssertTrue(SpokenSteps.takesBack("Go to settings and click Start. Never mind."))
        XCTAssertFalse(SpokenSteps.takesBack("Can you open Clock and start the stopwatch?"))
    }

    func testAQuestionCanNameItsPage() {
        let tabs = ["World Clock", "Alarms", "Stopwatch", "Timers"]
        XCTAssertEqual(SpokenSteps.pageNamed(in: "tell me which cities I have on the world clock", among: tabs), "World Clock")
        XCTAssertEqual(SpokenSteps.pageNamed(in: "read me my alarms", among: tabs), "Alarms")
        XCTAssertNil(SpokenSteps.pageNamed(in: "tell me if any alarms or timers are on", among: tabs), "two pages")
        XCTAssertNil(SpokenSteps.pageNamed(in: "tell me what time it is", among: tabs))
    }

    func testAQuestionIsAllThatIsLeft() {
        XCTAssertTrue(SpokenSteps("Which process is using the most memory?").onlyAsks(after: []))
        XCTAssertTrue(SpokenSteps("Can you tell me what this says?").onlyAsks(after: []))
        XCTAssertTrue(SpokenSteps("Switch to CPU and tell me what is using the most").onlyAsks(after: ["switch to cpu"]))
        XCTAssertFalse(SpokenSteps("Switch to CPU and tell me what is using the most").onlyAsks(after: []))
        XCTAssertFalse(SpokenSteps("Open Clock").onlyAsks(after: []))
        XCTAssertFalse(SpokenSteps("").onlyAsks(after: []))
    }

    func testStepsThatEndInAQuestionAreStillDone() {
        XCTAssertEqual(SpokenSteps("Look up laconic and tell me in one sentence what it means").steps, ["look up laconic", "tell me in one sentence what it means"])
        for goal in ["Look up laconic and tell me what it means", "Open Clock and tell me which cities I have"] { XCTAssertTrue(SpokenSteps(goal).endsInAQuestion, goal) }
        for goal in ["Tell me what laconic means", "Look up laconic, wait, tell me the time", "Look up laconic and tell me never mind actually", "Open Clock and start the stopwatch"] {
            XCTAssertFalse(SpokenSteps(goal).endsInAQuestion, goal)
        }
    }

    func testAChangedMindStartsOver() {
        XCTAssertEqual(SpokenSteps("Open Clock, go to the stop watch and start it").remaining(after: ["open clock", "go to the stopwatch"]), ["start it"])
        XCTAssertEqual(SpokenSteps("Open Calendar and go to today").remaining(after: ["open clock"]), ["open calendar", "go to today"])
        XCTAssertEqual(SpokenSteps("Open Clock").remaining(after: ["open clock"]), [])
        XCTAssertEqual(SpokenSteps("Open Clerk and go to timers").remaining(after: ["open clark"]), ["go to timers"])
        XCTAssertEqual(SpokenSteps("Open Clock").remaining(after: ["open clock", "go to timers"]), ["open clock"])
    }

    func testOnlyMovingAroundHappensEarly() {
        func press(_ label: String, _ role: String) -> QuickPick.Choice {
            .init(call: ToolCall(id: "1", name: VerifiedPlanTool.name, arguments: .object([
                "steps": .array([.array([.string("press"), .string(label), .string(role)])]),
            ])), receipt: "", preparation: nil)
        }
        XCTAssertTrue(press("Stopwatch", "AXRadioButton").isHarmless(for: "click stopwatch"))
        XCTAssertTrue(press("Downloads", "AXRow").isHarmless(for: "select downloads"))
        XCTAssertTrue(press("Settings", "AXButton").isHarmless(for: "go to settings"))
        XCTAssertFalse(press("Settings", "AXButton").isHarmless(for: "click settings"))
        for label in ["Start", "Save", "Delete", "Send", "Accept", "Join", "New Tab"] {
            XCTAssertFalse(press(label, "AXButton").isHarmless(for: "go to \(label)"), label)
        }
        XCTAssertFalse(press("Wi-Fi", "AXCheckBox").isHarmless(for: "go to wi-fi"))
        XCTAssertTrue(QuickPick.Choice(call: ToolCall(id: "1", name: AppTools.launchName, arguments: .object([:])), receipt: "", preparation: nil)
            .isHarmless(for: "open clock"))
    }

    /// Whatever order words, corrections and results arrive in, each step runs at most once and in order, the last one
    /// waits for the key, and what is left at the end is exactly what the final sentence still needs.
    func testNoStepIsLostOrRepeatedHoweverTheWordsArrive() {
        let parts = ["open clock", "go to the stopwatch", "click timers", "open calendar", "go to today", "select downloads", "start it", "type hello"]
        let joins = [", ", " and ", " then ", ", and then "]
        DispatchQueue.concurrentPerform(iterations: 250) { _ in
            var random = SystemRandomNumberGenerator()
            func sentence() -> String {
                let steps = (0..<Int.random(in: 1...5, using: &random)).map { _ in parts.randomElement(using: &random)! }
                return steps.dropFirst().reduce(steps[0]) { $0 + joins.randomElement(using: &random)! + $1 }
            }
            let final = sentence()
            var early = EarlySteps(), failed = false
            let isOnlyText = Bool.random(using: &random)
            for text in isOnlyText ? [final] : [sentence(), final] {
                let words = text.split(separator: " ")
                let prefixSteps = isOnlyText ? (1...words.count).map { SpokenSteps(words.prefix($0).joined(separator: " ")).steps } : []
                for count in 1...words.count {
                    let source = EarlySteps.Source.allCases.randomElement(using: &random)!
                    early.hear(words.prefix(count).joined(separator: " "), from: source)
                    while let step = early.next, Int.random(in: 0..<3, using: &random) > 0 {
                        XCTAssertFalse(failed)
                        if isOnlyText {
                            let past = prefixSteps.prefix(count)
                            XCTAssertTrue(past.contains { early.done.count < $0.count - 1 && $0[early.done.count] == step }, "The last step never runs early")
                        }
                        let outcome = [EarlySteps.Outcome.unsure, .notFound].randomElement(using: &random)!
                        let works = Int.random(in: 0..<10, using: &random) > 0
                        early.finish(step, works ? .done("Did \(step).") : outcome)
                        failed = !works && outcome == .unsure
                        if !works, outcome == .notFound { XCTAssertNotEqual(early.next, step) }
                    }
                }
            }
            let done = early.done.map(\.step), all = SpokenSteps(final).steps, left = SpokenSteps(final).remaining(after: done)
            XCTAssertTrue(left == all || zip(done + left, all).allSatisfy(SpokenSteps.same) && done.count + left.count == all.count, final)
            XCTAssertFalse(left.isEmpty && early.done.count < all.count)
        }
    }

    private struct Model: ModelProvider {
        var id: ProviderID = "model"
        let displayName = "Model"
        let capabilities: ModelCapabilities = [.tools, .streaming, .vision]
        var executesTools = false
        let asked: @Sendable (ModelRequest) -> Void
        func stream(_ request: ModelRequest) -> AsyncThrowingStream<ModelEvent, Error> {
            asked(request)
            return AsyncThrowingStream { $0.yield(.textDelta("The model finished it.")); $0.yield(.done(.endTurn)); $0.finish() }
        }
        func warm() async {}
    }

    private struct Press: ToolExecutor {
        var name = "press"
        var spec: ToolSpec { ToolSpec(name: name, description: "", inputSchema: .object([:]), tier: .yellow, surfaces: [.agent]) }
        let log: @Sendable (String) -> Bool
        func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
            let isFine = log(call.id)
            try await Task.sleep(for: .milliseconds(50))
            return .text(call.id, "ok", isError: !isFine)
        }
    }

    private final class Log: @unchecked Sendable {
        private let lock = NSLock()
        private var items: [String] = []
        var all: [String] { lock.withLock { items } }
        func add(_ item: String) { lock.withLock { items.append(item) } }
    }

    private func finish(steps: Int, missing: Int? = nil, failing: String? = nil, executesTools: Bool, steerAfter: Int? = nil) async
        -> (text: String, finish: AgentFinish?, pressed: [String], asked: Int) {
        let pressed = Log(), asked = Log()
        let model = Model(executesTools: executesTools) { asked.add("\($0.messages.count)") }
        let placed = Log()
        let provider = SpokenStepsProvider(base: model, receipts: ["Opened Clock."]) {
            let step = placed.all.count
            guard step < steps else { return .finished(nil) }
            guard step != missing else { return .stuck }
            placed.add("")
            return .press(.init(call: ToolCall(id: "\(step)", name: "press", arguments: .object([:])), receipt: "Clicked \(step).", preparation: nil))
        }
        let host = PerryToolHost(executors: [Press { id in pressed.add(id); return id != failing }])
        let loop = AgentLoop(provider: provider, host: host)
        var text = "", finish: AgentFinish?
        for await event in loop.run(system: "", messages: [.user([.text("go")])], context: ToolContext(surface: .agent, runID: UUID())) {
            if case .textDelta(let delta) = event { text += delta }
            if case .finished(let reason) = event { finish = reason }
            if case .toolCallStarted(let call) = event, let steerAfter, call.id == "\(steerAfter)" { await loop.steer("Stop there and tell me the time") }
        }
        return (text, finish, pressed.all, asked.all.count)
    }

    func testStepsRunInOrderAndEndWithoutTheModel() async {
        for executesTools in [false, true] {
            let run = await finish(steps: 3, executesTools: executesTools)
            XCTAssertEqual(run.text, "Opened Clock. Clicked 0. Clicked 1. Clicked 2.")
            XCTAssertEqual(run.finish, .completed)
            XCTAssertEqual(run.pressed, ["0", "1", "2"])
            XCTAssertEqual(run.asked, 0)
        }
    }

    func testAStepWithNoMatchGoesToTheModel() async {
        for executesTools in [false, true] {
            let run = await finish(steps: 3, missing: 1, executesTools: executesTools)
            XCTAssertEqual(run.pressed, ["0"])
            XCTAssertEqual(run.finish, .completed)
            XCTAssertEqual(run.asked, 1)
            XCTAssertTrue(run.text.hasSuffix("The model finished it."), run.text)
        }
    }

    func testAWholePlanPerryCannotCheckIsCheckedByTheModel() async {
        for executesTools in [false, true] {
            let asked = Log(), looked = Log(), pressed = Log()
            let model = Model(executesTools: executesTools) { asked.add("\($0.messages)") }
            let provider = SpokenStepsProvider(base: model, receipts: [], look: { looked.add(""); return "stale" }) {
                .press(NamedStepsTool.planned([.press("Create"), .type("Summer Fete"), .key("cmd+b")], say: "Typed it."))
            }
            let host = PerryToolHost(executors: [Press(name: NamedStepsTool.name) { pressed.add($0); return true }])
            var finish: AgentFinish?
            for await event in AgentLoop(provider: provider, host: host).run(system: "", messages: [.user([.text("go")])], context: ToolContext(surface: .agent, runID: UUID())) {
                if case .finished(let reason) = event { finish = reason }
            }
            XCTAssertEqual(finish, .completed)
            XCTAssertEqual(pressed.all.count, 1)
            XCTAssertEqual(asked.all.count, 1)
            XCTAssertTrue(looked.all.isEmpty, "ui.do has just read the window")
        }
    }

    func testTheModelIsAskedWhilePerryStillLooks() async {
        for isThere in [false, true] {
            let events = Log()
            let model = Model { _ in events.add("asked") }
            let provider = SpokenStepsProvider(base: model, receipts: [], look: { events.add("looked"); return "stale" }, asksAhead: true) {
                if events.all.contains("pressed") { return .finished("Clicked it.") }
                try? await Task.sleep(for: .milliseconds(100))
                events.add("searched")
                return isThere ? .press(.init(call: ToolCall(id: "0", name: "press", arguments: .object([:])), receipt: "Clicked it.", preparation: nil)) : .stuck
            }
            let host = PerryToolHost(executors: [Press { _ in events.add("pressed"); return true }])
            var text = ""
            for await event in AgentLoop(provider: provider, host: host).run(system: "", messages: [.user([.text("go")])], context: ToolContext(surface: .agent, runID: UUID())) {
                if case .textDelta(let delta) = event { text += delta }
            }
            XCTAssertEqual(events.all, ["asked", "searched"] + (isThere ? ["pressed"] : []))
            XCTAssertEqual(text, isThere ? "Clicked it." : "The model finished it.")
        }
    }

    func testAProviderThatActsByItselfIsNeverAskedAhead() async {
        let events = Log()
        let provider = SpokenStepsProvider(base: Model(executesTools: true) { _ in events.add("asked") }, receipts: [], asksAhead: true) {
            events.add("searched")
            return .finished("Done.")
        }
        for await _ in AgentLoop(provider: provider, host: PerryToolHost(executors: [])).run(system: "", messages: [.user([.text("go")])], context: ToolContext(surface: .agent, runID: UUID())) {}
        XCTAssertEqual(events.all, ["searched"])
    }

    func testAnUnverifiedStepStopsEverythingAfterIt() async {
        for executesTools in [false, true] {
            let run = await finish(steps: 3, failing: "1", executesTools: executesTools)
            XCTAssertEqual(run.pressed, ["0", "1"])
            XCTAssertEqual(run.asked, 0)
            guard case .providerError(let reason)? = run.finish else { return XCTFail("\(String(describing: run.finish))") }
            XCTAssertTrue(reason.contains("couldn’t verify"), reason)
        }
    }

    func testACorrectionTakesOverFromTheRemainingSteps() async {
        for executesTools in [false, true] {
            let run = await finish(steps: 4, executesTools: executesTools, steerAfter: 1)
            XCTAssertEqual(run.pressed, ["0", "1"])
            XCTAssertEqual(run.asked, 1)
            XCTAssertEqual(run.finish, .completed)
        }
    }
}
