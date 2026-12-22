import CoreGraphics
import PerryBrain
import XCTest
@testable import Perry

final class QuickPickTests: XCTestCase {
    private func control(_ label: String, role: String = "AXButton", enabled: Bool = true, value: String? = nil, id: String = UUID().uuidString) -> VerifiedControl {
        VerifiedControl(id: id, role: role, label: label, value: value, enabled: enabled, frame: CGRect(x: 10, y: 10, width: 80, height: 24))
    }

    func testOnlyShortSingleRequestsAreEligible() {
        for goal in ["Open settings", "answer everyone on this thread", "Can you open the April bill from Priya", "remind me about this tomorrow", "Go to the general tab."] {
            XCTAssertTrue(QuickPick.eligible(goal), goal)
        }
        for goal in ["don't open settings", "Don\u{2019}t open settings", "open settings, no wait", "open mail then click reply", "open mail and click reply",
                     "what is this", "show me how to add a layer", "type hello", "is it on?", "delete this", "send it", "please never do that",
                     "actually open mail", "stop", "", String(repeating: "a ", count: 80)] {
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

    func testAnswerMustBeExactlyOneListedNumber() {
        XCTAssertEqual(QuickPick.answer(" 2.\n", count: 3), .control(2))
        XCTAssertEqual(QuickPick.answer("none", count: 3), .none)
        for text in ["3", "-1", "2 90", "I pick 2", "", "\u{0662}", "1\n2"] {
            XCTAssertEqual(QuickPick.answer(text, count: 3), .invalid, text)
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
}
