import CoreGraphics
import os
import PerryBrain
import XCTest
@testable import Perry

final class QuickPickTests: XCTestCase {
    func testAMisheardTabFindsTheOneThatSoundsTheSame() {
        func control(_ label: String, _ role: String) -> VerifiedControl {
            .init(id: label, role: role, label: label, value: nil, enabled: true, frame: CGRect(x: 0, y: 0, width: 10, height: 10))
        }
        let controls = [control("Disk", "AXRadioButton"), control("World Clock", "AXRadioButton"), control("Bold", "AXButton"), control("Desk 2", "AXRow")]
        func heard(_ goal: String) -> String? { QuickPick.pageThatSoundsLike(goal, in: controls).map { controls[$0].label } }
        XCTAssertEqual(heard("click disc"), "Disk")
        XCTAssertEqual(heard("go to World Clark"), "World Clock")
        XCTAssertNil(heard("click build"))
        XCTAssertNil(QuickPick.pageThatSoundsLike("click disc", in: controls + [control("Dusk", "AXRow")]))
    }

    func testAViewIsFoundByWhatItIsLike() {
        let controls = ["View as Grid", "View as List", "View as Sample", "Sort by Date"].map { control($0, role: "AXRadioButton") }
            + [control("List View Options"), control("Grid", role: "AXRow")]
        func found(_ goal: String, _ controls: [VerifiedControl]) -> String? { QuickPick.viewDescribed(goal, in: controls).map { controls[$0].label } }
        for goal in ["Show it as a list", "show the fonts as a list", "switch to the list view", "go back to list view", "show me the list"] {
            XCTAssertEqual(found(goal, controls), "View as List", goal)
            XCTAssertTrue(SpokenSteps.isPress(QuickPick.spokenGoal(goal)), goal)
        }
        XCTAssertEqual(found("show the files as icons", [control("icon view", role: "AXRadioButton")]), "icon view")
        for goal in ["show it", "show me how to make a list", "sort it as a list", "show it as a chart", "make a list", "show everything"] { XCTAssertNil(found(goal, controls), goal) }
        XCTAssertNil(found("show it as a list", controls + [control("Reading List", role: "AXRadioButton")]), "which one?")
        XCTAssertNil(found("show it as a list", [control("Delete List", role: "AXRadioButton")]))
    }

    func testAMisheardAppNameFindsTheOneThatSoundsTheSame() {
        let apps = ["Clock", "Calculator", "Calendar", "Notes", "Photos", "Safari", "Slack", "Final Cut Pro", "Maps", "Mail"].map { URL(filePath: "/Applications/\($0).app") }
        func heard(_ goal: String) -> String? { QuickPick.appThatSoundsLike(goal, installed: apps)?.deletingPathExtension().lastPathComponent }
        XCTAssertEqual(heard("open clark"), "Clock")
        XCTAssertEqual(heard("Can you open Clerk for me?"), "Clock")
        XCTAssertEqual(heard("open fotos"), "Photos")
        for goal in ["open the door", "open file", "open claude", "open map", "open male", "click clark", "open the notes I made", "open settings"] {
            XCTAssertNil(heard(goal), goal)
        }
    }

    private func control(_ label: String, role: String = "AXButton", enabled: Bool = true, value: String? = nil, id: String = UUID().uuidString) -> VerifiedControl {
        VerifiedControl(id: id, role: role, label: label, value: value, enabled: enabled, frame: CGRect(x: 10, y: 10, width: 80, height: 24))
    }

    func testOnlyShortSingleRequestsAreEligible() {
        for goal in ["Open settings", "answer everyone on this thread", "Can you open the April bill from Priya", "remind me about this tomorrow", "Go to the general tab."] {
            XCTAssertTrue(QuickPick.eligible(goal), goal)
        }
        for goal in ["don't open settings", "Don\u{2019}t open settings", "open settings, no wait", "open mail then click reply", "open mail and click reply",
                     "what is this", "show me how to add a layer", "type hello", "is it on?", "delete this", "send it", "please never do that",
                     "actually open mail", "stop", "", "I'd like to see y equals x squared, a normal flat graph", String(repeating: "a ", count: 80)] {
            XCTAssertFalse(QuickPick.eligible(goal), goal)
        }
    }

    func testNamedControlNeedsOneExactMatch() {
        let controls = [control("Reply"), control("Reply All"), control("General", role: "AXRadioButton"), control("Save"), control("Save")]
        XCTAssertEqual(QuickPick.named("Click reply", in: controls), 0)
        XCTAssertEqual(QuickPick.named("please press the reply all button.", in: controls), 1)
        XCTAssertEqual(QuickPick.named("go to the General tab", in: controls), 2)
        XCTAssertNil(QuickPick.named("click save", in: controls))
        XCTAssertNil(QuickPick.named("click forward", in: controls))
        XCTAssertNil(QuickPick.named("answer everyone", in: controls))
    }

    func testNamedControlHearsOrdinaryPhrasing() {
        let controls = [control("Sound"), control("Accessibility"), control("Alarms", role: "AXRadioButton"), control("iPhone", role: "AXLink"),
                        control("iPhone menu"), control("Downloads", role: "AXRow")]
        for (goal, index) in [("open the sound settings", 0), ("accessibility options please", 1), ("my alarms", 2), ("go to the iPhone page", 3),
                              ("open the iPhone menu", 4), ("take me to my downloads", 5), ("Downloads.", 5)] {
            XCTAssertEqual(QuickPick.named(goal, in: controls), index, goal)
        }
        XCTAssertNil(QuickPick.named("I want to change the sound", in: controls))
    }

    func testOpeningAnInstalledAppLaunchesIt() {
        let apps = ["Safari", "Google Chrome", "Notes", "Final Cut Pro", "Logic Pro"].map { URL(filePath: "/Applications/\($0).app") }
        XCTAssertEqual(QuickPick.appToLaunch("open finder", installed: QuickPick.installedApps())?.lastPathComponent, "Finder.app", "it lives outside every Applications folder")
        XCTAssertEqual(QuickPick.appToLaunch("Open Safari, please", installed: apps), apps[0])
        XCTAssertEqual(QuickPick.appToLaunch("launch chrome", installed: apps), apps[1])
        XCTAssertEqual(QuickPick.appToLaunch("switch to the Notes app", installed: apps), apps[2])
        for goal in ["open pro", "open the note from Priya", "open Safari settings", "notes"] {
            XCTAssertNil(QuickPick.appToLaunch(goal, installed: apps), goal)
        }
    }

    func testASelectableControlMustEndUpSelected() async throws {
        let off = control("Alarms", role: "AXRadioButton", value: "0"), other = control("Tick")
        let screen = Screen([.success([off]), .success([off, other])])
        do { _ = try await run(screen, label: "Alarms", role: "AXRadioButton"); XCTFail("an unrelated change is not proof") } catch let error as VerifiedPlanError {
            XCTAssertEqual(error.reason, .nothingChanged)
        }
        let chosen = Screen([.success([off]), .success([off]), .success([control("Alarms", role: "AXRadioButton", value: "1")])])
        let steps = try await run(chosen, label: "Alarms", role: "AXRadioButton")
        XCTAssertEqual(steps, 1)
    }

    func testNamingAButtonAllowsStopWordsButNothingElseDoes() {
        let controls = [control("Cancel"), control("Screen Saver\u{2026}"), control("Don\u{2019}t Save")]
        XCTAssertTrue(QuickPick.namesAControl("Click cancel"))
        XCTAssertFalse(QuickPick.eligible("Click cancel"))
        for goal in ["cancel", "no, cancel that", "click delete", "click send", "did you click cancel?"] {
            XCTAssertFalse(QuickPick.namesAControl(goal), goal)
        }
        XCTAssertEqual(QuickPick.named("click cancel", in: controls), 0)
        XCTAssertEqual(QuickPick.named("click screen saver", in: controls), 1)
        XCTAssertNil(QuickPick.call(for: 2, in: controls))
    }

    func testAnswerMustBeExactlyOneListedName() {
        let controls = [control("Reply"), control("Reply All"), control("Wi\u{2011}Fi", role: "AXCheckBox"), control("7"), control("Show Detail"), control("Show Detail")]
        for (text, index) in [(" Reply All\n", 1), ("button Reply", 0), ("reply.", 0), ("Wi\u{2011}Fi", 2), ("checkbox Wi\u{2011}Fi", 2), ("7", 3)] {
            XCTAssertEqual(QuickPick.answer(text, in: controls), .control(index), text)
        }
        XCTAssertEqual(QuickPick.answer("none", in: controls), .none)
        XCTAssertEqual(QuickPick.answer("None", in: controls + [control("None")]), .control(6), "a control really called None")
        for text in ["Forward", "I pick Reply", "link Reply", "Show Detail", "", "1", "Reply\nReply All"] {
            XCTAssertEqual(QuickPick.answer(text, in: controls), .invalid, text)
        }
    }

    func testRiskyAndRepeatedControlsAreRefused() {
        let controls = [control("Reply"), control("Delete"), control("Open", role: "AXLink"), control("open")]
        XCTAssertEqual(QuickPick.call(for: 0, in: controls)?.receipt, "Clicked Reply.")
        XCTAssertNil(QuickPick.call(for: 1, in: controls))
        XCTAssertNil(QuickPick.call(for: 2, in: controls))
    }

    private actor Screen {
        var reads: [Result<[VerifiedControl], VerifiedAXSession.Failure>]
        private(set) var presses: [String] = []
        init(_ reads: [Result<[VerifiedControl], VerifiedAXSession.Failure>]) { self.reads = reads }
        func read() throws -> [VerifiedControl] { try (reads.count > 1 ? reads.removeFirst() : reads[0]).get() }
        func press(_ control: VerifiedControl) { presses.append(control.label) }
    }

    private func run(_ screen: Screen, label: String = "Reply", role: String = "AXButton") async throws -> Int {
        let clock = ContinuousClock.now
        var timing = VerifiedPlan.Timing(now: { clock.duration(to: .now) }, sleep: { try await Task.sleep(for: $0) })
        timing.pressTimeout = .milliseconds(40)
        let wire = JSONValue.object(["steps": .array([.array([.string("press"), .string(label), .string(role)])])])
        return try await VerifiedPlan(wire: wire, timing: timing).run(read: { _ in try await screen.read() }, perform: { _, control in await screen.press(control) })
    }

    func testPressIsProvenByAVisibleChange() async throws {
        let screen = Screen([.success([control("Reply")]), .success([control("Reply")]), .success([control("Reply"), control("To", role: "AXTextField")])])
        let steps = try await run(screen)
        let presses = await screen.presses
        XCTAssertEqual(steps, 1)
        XCTAssertEqual(presses, ["Reply"])
    }

    func testAToggleIsProvenByItsState() async throws {
        let screen = Screen([.success([control("Dark", role: "AXCheckBox", value: "0")]), .success([control("Dark", role: "AXCheckBox", value: "1")])])
        let steps = try await run(screen, label: "Dark", role: "AXCheckBox")
        XCTAssertEqual(steps, 1)
    }

    func testAnOpenedDialogCountsButAnUnreadableScreenDoesNot() async throws {
        let dialog = Screen([.success([control("Reply")]), .failure(.modalPresent)])
        let steps = try await run(dialog)
        XCTAssertEqual(steps, 1)

        let broken = Screen([.success([control("Reply")]), .failure(.truncated)])
        do { _ = try await run(broken); XCTFail("expected a failure") } catch let error as VerifiedPlanError {
            XCTAssertEqual(error.reason, .readFailed)
            XCTAssertTrue(error.possibleSideEffect)
        }
    }

    func testAScreenCaughtMidChangeIsReadAgainWithoutASecondPress() async throws {
        let screen = Screen([.success([control("Reply")]), .failure(.staleControl), .success([control("Send later")])])
        let steps = try await run(screen)
        let presses = await screen.presses
        XCTAssertEqual(steps, 1)
        XCTAssertEqual(presses, ["Reply"])
    }

    func testNoVisibleChangeFailsAfterOnePress() async throws {
        let screen = Screen([.success([control("Reply")])])
        do { _ = try await run(screen); XCTFail("expected a failure") } catch let error as VerifiedPlanError {
            XCTAssertEqual(error.reason, .nothingChanged)
        }
        let presses = await screen.presses
        XCTAssertEqual(presses, ["Reply"])
    }

    func testAMissingDisabledOrRepeatedTargetIsNeverPressed() async throws {
        for controls in [[], [control("Reply", enabled: false)], [control("Reply"), control("Reply")], [control("Reply", role: "AXLink")]] {
            let screen = Screen([.success(controls)])
            do { _ = try await run(screen); XCTFail("expected a refusal") } catch let error as VerifiedPlanError {
                XCTAssertFalse(error.possibleSideEffect)
            }
            let presses = await screen.presses
            XCTAssertEqual(presses, [])
        }
    }

    private final class Asked: Sendable {
        let count = OSAllocatedUnfairLock(initialState: 0)
        func bump() { count.withLock { $0 += 1 } }
        var value: Int { count.withLock { $0 } }
    }

    func testAnEarlyAnswerCountsOnlyForTheSameQuestion() async {
        let early = EarlyAnswers<String, Int>(), asked = Asked()
        await early.ask("open mail") { asked.bump(); return 4 }
        await early.ask("open mail") { asked.bump(); return 9 }
        let same = await early.answer(to: "open mail"), other = await early.answer(to: "open maps")
        XCTAssertEqual(same, 4)
        XCTAssertNil(other)
        XCTAssertEqual(asked.value, 1, "the same words are not asked twice")
        early.forget()
        let gone = await early.answer(to: "open mail")
        XCTAssertNil(gone)
    }

    func testNewWordsCancelTheEarlierQuestionAndALateAnswerIsWaitedFor() async {
        let early = EarlyAnswers<String, Int>(), started = AsyncStream<Void>.makeStream()
        let first = Task {
            await early.ask("open") {
                started.continuation.yield()
                try? await Task.sleep(for: .seconds(20))
                return Task.isCancelled ? -1 : 1
            }
        }
        for await _ in started.stream { break }
        let second = Task { await early.ask("open mail") { try? await Task.sleep(for: .milliseconds(60)); return 2 } }
        await first.value
        let answer = await early.answer(to: "open mail")
        XCTAssertEqual(answer, 2)
        await second.value
    }

    func testWordsHeardDifferentlyButMeaningTheSameShareOneQuestion() {
        let controls = [control("Reply")]
        XCTAssertEqual(QuickPick.prompt("answer her", controls: controls), QuickPick.prompt("Answer her.", controls: controls))
        XCTAssertNotEqual(QuickPick.prompt("answer her", controls: controls), QuickPick.prompt("answer her brother", controls: controls))
        XCTAssertNotEqual(QuickPick.prompt("answer her", controls: controls), QuickPick.prompt("answer her", controls: controls + [control("Forward")]))
    }
}
