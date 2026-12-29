import CoreGraphics
import os
import PerryBrain
import XCTest
@testable import Perry

final class QuickPickTests: XCTestCase {
    private func control(_ label: String, role: String = "AXButton", enabled: Bool = true, value: String? = nil, id: String = UUID().uuidString) -> VerifiedControl {
        VerifiedControl(id: id, role: role, label: label, value: value, enabled: enabled, frame: CGRect(x: 10, y: 10, width: 80, height: 24))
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
        XCTAssertNil(QuickPick.call(for: 0, in: [control("Reply"), control("Reply…", enabled: false)]))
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

    func testNoVisibleChangeFailsAfterOnePress() async throws {
        let same = Result<[VerifiedControl], VerifiedAXSession.Failure>.success([control("Reply")])
        for after in [same, .failure(.notFrontmost), .failure(.ambiguousWindow)] {
            let screen = Screen([same, after])
            do { _ = try await run(screen); XCTFail("A lost target cannot prove a click") } catch let error as VerifiedPlanError {
                if case .success = after { XCTAssertEqual(error.reason, .nothingChanged) }
                XCTAssertTrue(error.possibleSideEffect)
            }
            let presses = await screen.presses
            XCTAssertEqual(presses, ["Reply"])
        }
    }

    func testAMissingDisabledOrRepeatedTargetIsNeverPressed() async throws {
        for controls in [[], [control("Reply", enabled: false)], [control("Reply"), control("Reply")],
                         [control("Reply"), control("Reply…", role: "AXLink", enabled: false)],
                         [control("Reply", role: "AXLink")]] {
            let screen = Screen([.success(controls)])
            do { _ = try await run(screen); XCTFail("expected a refusal") } catch let error as VerifiedPlanError {
                XCTAssertFalse(error.possibleSideEffect)
            }
            let presses = await screen.presses
            XCTAssertEqual(presses, [])
        }

        let click = try XCTUnwrap(VerifiedPlanCompiler.compile("Click Reply and wait for Draft"))
        let plan = try VerifiedPlan(wire: click.call.arguments)
        for lost in [[], [control("Reply", enabled: false)]] {
            let replacement = Screen([.success(lost), .success([control("Reply")]), .success([control("Draft")])])
            do {
                _ = try await plan.run(anchored: true, read: { _ in try await replacement.read() },
                                       perform: { _, button in await replacement.press(button) })
                XCTFail("The original button is no longer available")
            } catch let error as VerifiedPlanError {
                XCTAssertNotNil(error.blockedReason)
            }
            let presses = await replacement.presses
            XCTAssertEqual(presses, [])
        }
    }
}
