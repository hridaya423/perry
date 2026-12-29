import PerryBrain
import XCTest
@testable import Perry

final class SpokenStepsTests: XCTestCase {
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
        XCTAssertEqual(SpokenSteps.ready("Can you open Clock, go to X? Um, go to history. And then scroll down and while you're scrolling down, go find a post"),
                       ["open clock", "go to x", "go to history", "scroll down"])
        XCTAssertEqual(SpokenSteps.ready("can you open clock go to x um go to history and then scroll down and while ur scrolling down can you go find a post"),
                       ["open clock", "go to x", "go to history", "scroll down"])
        XCTAssertEqual(SpokenSteps.ready("Go to X? Go to history"), ["go to x"])
        XCTAssertEqual(SpokenSteps("Open Calculator work out 9 times 9 then open Clock").remaining(after: ["open calculator"]), ["work out 9 times 9", "open clock"])
        XCTAssertEqual(SpokenSteps("Click Disk, then Energy").steps, ["click disk", "click energy"])
        XCTAssertEqual(SpokenSteps("Open Notes, then a poem about rain and the sea").steps, ["open notes", "a poem about rain and the sea"])
        for text in ["Open Clock, no wait, open Calendar", "Open Clock and go to the timer if it's late", "What if I open Clock and go to timers?",
                     "Don't open Clock, open Calendar now", "Open Clock or go to Calendar", "Type hello and go to Clock now"] {
            XCTAssertEqual(SpokenSteps.ready(text), [], text)
        }
        for text in ["Open Clock then hold on leave it closed", "Open Clock then find a timer only if the meeting is over",
                     "Open Clock and read this out", "Open Clock then switch to Calendar instead"] {
            XCTAssertNil(OnePlan.initialLaunch(text), text)
        }
        XCTAssertEqual(OnePlan.initialLaunch("Open Clock then describe the controls for a new timer")?.call.arguments["name"]?.stringValue, "com.apple.clock")
        XCTAssertTrue(SpokenSteps.takesBack("Go to settings and click Start. Never mind."))
        XCTAssertFalse(SpokenSteps.takesBack("Can you open Clock and start the stopwatch?"))
    }

    func testPeopleSayTheSameStepsManyWays() {
        let find = "find a post by me"
        let heard: [(String, [String])] = [
            ("I mean. Can you go to my browser, open X? Uh, go to history and scroll down until you have found the post by me.", ["go to my browser", "open x", "go to history", "scroll down", "find the post by me"]),
            ("I mean, can you go to my browser? Open X? Ah, go to history and scroll down until you have found the post by me.", ["go to my browser", "open x", "go to history", "scroll down", "find the post by me"]),
            ("i mean can you go to my browser open x uh go to history and scroll down until you find a post by me", ["go to my browser", "open x", "go to history", "scroll down", find]),
            ("Okay so, I want you to open up my browser and then head over to YouTube, and once you're there, go to history", ["open my browser", "go to youtube", "go to history"]),
            ("Hey Perry, so basically can you just pull up Spotify and, like, go to my library", ["open spotify", "go to my library"]),
            ("Right, let's go to Reddit and after that click saved for me", ["go to reddit", "click saved"]),
            ("Open X or something, go on to bookmarks, keep scrolling until you see a post by me", ["open x", "go to bookmarks", "scroll down", find]),
            ("Yeah, can you hop on YouTube real quick. When it loads, go into subscriptions", ["go to youtube", "go to subscriptions"]),
            ("Go to, go to X, then visit bookmarks and scroll up until you reach the top", ["go to x", "go to bookmarks", "scroll up", "scroll to the top"]),
            ("So can you go to my browser and then I want you to go to my Gmail and then I want you to look through and go to spam and", ["go to my browser", "go to my gmail", "go to spam"]),
            ("Open X and find the post where I said what I want to do", ["open x", "find the post where i said what i want to do"]),
            ("Open Notes and type I mean let's head to the beach", ["open notes", "type i mean let's head to the beach"]),
        ]
        for (text, steps) in heard {
            XCTAssertEqual(SpokenSteps(text).steps, steps, text)
            XCTAssertEqual(SpokenSteps.ready(text) { QuickPick.launch($0) != nil }, Array(steps.dropLast()), text)
        }
        // What came before the last step is not taken back by a second thought about it.
        let thought = "Can you go to my browser and then go to my Gmail and then go to spam. And actually, um, change my account, go to good 2123"
        XCTAssertEqual(SpokenSteps.ready(thought), ["go to my browser", "go to my gmail"])
        for text in ["Open X, actually open YouTube, go to history", "Open X and find my post, no wait", "Open Clock until it's late then go to Calendar"] {
            XCTAssertEqual(SpokenSteps.ready(text), [], text)
        }
    }

    func testAChangedMindStartsOver() {
        XCTAssertEqual(SpokenSteps("Open Clock, go to the stop watch and start it").remaining(after: ["open clock", "go to the stopwatch"]), ["start it"])
        XCTAssertEqual(SpokenSteps("Open Calendar and go to today").remaining(after: ["open clock"]), ["open calendar", "go to today"])
        XCTAssertEqual(SpokenSteps("Open Clock").remaining(after: ["open clock"]), [])
        XCTAssertEqual(SpokenSteps("switch to my work account").remaining(after: ["switch to keynote"]), ["switch to my work account"])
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
        let log: @Sendable (String) async -> Bool
        func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
            let isFine = await log(call.id)
            return .text(call.id, "ok", isError: !isFine)
        }
    }

    private final class Log: @unchecked Sendable {
        private let lock = NSLock()
        private var items: [String] = []
        var all: [String] { lock.withLock { items } }
        func add(_ item: String) { lock.withLock { items.append(item) } }
    }

    private func finish(steps: Int, missing: Int? = nil, failing: String? = nil, executesTools: Bool, steerAfter: Int? = nil, does line: String? = nil) async
        -> (text: String, finish: AgentFinish?, pressed: [String], asked: Int) {
        let pressed = Log(), asked = Log()
        let model = Model(executesTools: executesTools) { asked.add("\($0.messages.count)") }
        let placed = Log()
        let provider = SpokenStepsProvider(base: model, receipts: ["Opened Clock."]) {
            let step = placed.all.count
            guard step < steps else { return .finished(nil) }
            guard step != missing else { return .stuck }
            placed.add("")
            return .press(.init(call: ToolCall(id: "\(step)", name: line == nil ? "press" : NamedStepsTool.name, arguments: .object(line.map { ["steps": .array([.string($0)]), "quiet": .bool(true)] } ?? [:])), receipt: "Clicked \(step).", preparation: nil))
        }
        let steering = AsyncStream<AgentLoop>.makeStream()
        let host = PerryToolHost(executors: [Press(name: line == nil ? "press" : NamedStepsTool.name) { id in
            pressed.add(id)
            if let steerAfter, id == String(steerAfter) {
                for await loop in steering.stream { await loop.steer("Stop there and tell me the time") }
            }
            return id != failing
        }])
        let loop = AgentLoop(provider: provider, host: host)
        if steerAfter != nil { steering.continuation.yield(loop) }
        steering.continuation.finish()
        var text = "", finish: AgentFinish?
        for await event in loop.run(system: "", messages: [.user([.text("go")])], context: ToolContext(surface: .agent, runID: UUID())) {
            if case .textDelta(let delta) = event { text += delta }
            if case .finished(let reason) = event { finish = reason }
        }
        return (text, finish, pressed.all, asked.all.count)
    }

    func testAnUnprovenStepGoesToTheModelAndNothingElseIsPressed() async {
        for executesTools in [false, true] {
            let run = await finish(steps: 3, failing: "1", executesTools: executesTools)
            XCTAssertEqual(run.pressed, ["0", "1"])
            XCTAssertEqual(run.asked, 1)
            XCTAssertEqual(run.finish, .completed)
        }
    }

    func testOnlyACommandNobodySawTheResultOfNeedsAModel() async {
        for executesTools in [false, true] {
            for (line, asked) in [("open example.com", 0), ("scroll down 5", 0), ("menu File > New Note", 1)] {
                let run = await finish(steps: 2, executesTools: executesTools, does: line)
                XCTAssertEqual(run.pressed, ["0", "1"], line)
                XCTAssertEqual(run.asked, asked, line)
            }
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

    /// The files of these are called VoiceMemos, FindMy and Digital Color Meter, and what Finder shows depends on the language.
    func testAnAppOpensByTheNamePeopleSee() {
        let editor = URL(filePath: "/Applications/Visual Studio Code.app")
        let workbook = URL(filePath: "/Applications/North Star Sheets.app")
        let other = URL(filePath: "/Applications/Night Sky Sheets.app")
        for (said, app) in [("go to vs code", editor), ("open NS Sheets", workbook), ("go to north star sheets", workbook)] {
            XCTAssertEqual(QuickPick.appToLaunch(said, installed: [editor, workbook]), app, said)
        }
        XCTAssertNil(QuickPick.appToLaunch("go to NS Sheets", installed: [other, workbook]))
        XCTAssertNil(QuickPick.appToLaunch("go to Sheets", installed: [workbook]))
        let apps = ["Keynote", "Clock"].map { URL(filePath: "/Applications/\($0).app") }
        XCTAssertNil(QuickPick.appThatSoundsLike("switch to my work account", installed: apps))
        XCTAssertEqual(QuickPick.appThatSoundsLike("open Clark", installed: apps), apps[1])
        for file in ["VoiceMemos", "FindMy", "Utilities/Digital Color Meter"] {
            let app = URL(filePath: "/System/Applications/\(file).app"), shown = QuickPick.shownName(app)
            XCTAssertEqual(AppTools.app(called: shown)?.path, app.path)
            XCTAssertEqual(QuickPick.appToLaunch("Open \(shown)", installed: QuickPick.installedApps())?.path, app.path)
        }
        XCTAssertEqual(AppTools.app(called: "voice memos")?.lastPathComponent, "VoiceMemos.app")
        XCTAssertEqual(AppTools.app(called: "Digital Colour Meter")?.lastPathComponent, "Digital Color Meter.app")
        XCTAssertNil(AppTools.app(called: "WhatsNoApp"))
    }

    func testNothingAboutTheAppsIsKeptPastThePartialThatAsked() async {
        var installed = "Clock"
        func seen() -> String { OnePartial.answer(.opens("open it")) { installed } }
        let later = OnePartial.reading {
            XCTAssertEqual(seen(), "Clock")
            installed = "Calendar"
            XCTAssertEqual(seen(), "Clock", "one partial reads once")
            return Task { @MainActor in seen() }
        }
        XCTAssertEqual(OnePartial.reading(seen), "Calendar", "the next partial")
        let fromTask = await later.value
        XCTAssertEqual(fromTask, "Calendar", "a task the partial started")
    }
}
