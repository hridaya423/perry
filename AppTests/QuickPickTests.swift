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
