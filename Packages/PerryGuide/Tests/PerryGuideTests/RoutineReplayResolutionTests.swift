import XCTest
import PerryCore
import PerryRuntimes
@testable import PerryGuide

final class RoutineReplayResolutionTests: XCTestCase {
    private let save = RoutineTarget(role: "button", label: "Save")
    private let field = RoutineTarget(role: "textField", label: "Search")

    private func element(_ id: String, _ role: AXElement.Role, _ label: String, rawRole: String? = nil) -> AXElement {
        AXElement(
            stableID: id, role: role, label: label,
            frame: AXElementFrame(x: 0, y: 0, width: 10, height: 10),
            isActionable: true, rawRole: rawRole
        )
    }

    private func observation(_ elements: [AXElement], pixels: Bool) -> GuideObservation {
        GuideObservation(
            snapshot: AXSnapshot(appBundleID: "com.example.app", windowTitle: "Main", elements: elements),
            processID: 42, windowID: 7, connectionGeneration: 3,
            screenshotData: pixels ? Data("pixels".utf8) : nil
        )
    }

    private func routine(_ steps: [RoutineStep]) throws -> LearnedRoutine {
        try LearnedRoutine(name: "R", appBundleIDs: ["com.example.app"], steps: steps)
    }

    func testOnlyTypingAndHumanStepsSkipTheScreenshot() throws {
        let typing = RoutineStep(summary: "Type", target: field, action: .typeText(.literal("x")))
        let human = RoutineStep(summary: "Sign in", action: .click, requiresHuman: true)
        let wait = RoutineStep(summary: "Wait", action: .wait(milliseconds: 100))
        XCTAssertFalse(RoutineReplay.needsScreenshot(try routine([typing])))
        XCTAssertFalse(RoutineReplay.needsScreenshot(try routine([typing, human, wait])))
        for step in [
            RoutineStep(summary: "Click", target: save, action: .click),
            RoutineStep(summary: "Double", target: save, action: .doubleClick),
            RoutineStep(summary: "Key", action: .pressKey("return")),
            RoutineStep(summary: "Chord", action: .hotkey(key: "s", modifiers: ["command"])),
        ] {
            XCTAssertTrue(RoutineReplay.needsScreenshot(try routine([typing, step])), step.summary)
        }
    }

    func testTypingOnlyRoutinePlansWithoutPixels() throws {
        let plan = try RoutineReplay.plan(
            routine: try routine([RoutineStep(summary: "Type", target: field, action: .typeText(.literal("x")))]),
            observation: observation([element("ax-search", .textField, "Search")], pixels: false),
            taskID: TaskID("t")
        )
        XCTAssertEqual(plan.actions.count, 1)
        XCTAssertEqual(plan.actions[0].postcondition, .elementValue("x"))
    }

    func testClickRoutineStillRefusesToPlanWithoutPixels() throws {
        XCTAssertThrowsError(try RoutineReplay.plan(
            routine: try routine([RoutineStep(summary: "Click", target: save, action: .click)]),
            observation: observation([element("ax-save", .button, "Save")], pixels: false),
            taskID: TaskID("t")
        )) { XCTAssertEqual($0 as? RoutineReplayError, .missingVisualBaseline(step: 0)) }
    }

    func testRawRoleMatchesResolveWithoutDoubleCountingTheSameElement() throws {
        let rawTarget = RoutineTarget(role: "AXButton", label: "Save")
        let plain = RoutineStep(summary: "Click", target: save, action: .click)
        let raw = RoutineStep(summary: "Click raw", target: rawTarget, action: .click)
        let elements = [
            element("ax-save", .button, "Save", rawRole: "AXButton"),
            element("ax-same-raw", .button, "Other", rawRole: "button"),
        ]
        let plan = try RoutineReplay.plan(
            routine: try routine([plain, raw]),
            observation: observation(elements, pixels: true),
            taskID: TaskID("t")
        )
        XCTAssertEqual(plan.actions.count, 2)
        guard case .computer(_, let first) = plan.actions[0].operation,
              case .computer(_, let second) = plan.actions[1].operation else { return XCTFail("computer steps expected") }
        XCTAssertEqual(first, .click(.accessibilityID("ax-save")))
        XCTAssertEqual(second, .click(.accessibilityID("ax-save")))
    }

    func testDuplicateMatchesStayAmbiguousAndLaterStepsDeferUntilBinding() throws {
        let ambiguous = [element("a", .button, "Save"), element("b", .button, "Save")]
        XCTAssertThrowsError(try RoutineReplay.plan(
            routine: try routine([RoutineStep(summary: "Click", target: save, action: .click)]),
            observation: observation(ambiguous, pixels: true),
            taskID: TaskID("t")
        )) { XCTAssertEqual($0 as? RoutineReplayError, .ambiguousTarget(step: 0)) }

        let plan = try RoutineReplay.plan(
            routine: try routine([
                RoutineStep(summary: "Type", target: field, action: .typeText(.literal("x"))),
                RoutineStep(summary: "Click", target: save, action: .click),
            ]),
            observation: observation([element("f", .textField, "Search")], pixels: true),
            taskID: TaskID("t")
        )
        guard case .computer(_, let later) = plan.actions[1].operation else { return XCTFail("computer step expected") }
        XCTAssertEqual(later, .click(.accessibilityID("deferred-step-1")))
    }

    func testVisualBaselineIsHashedOnceForAllSteps() throws {
        let plan = try RoutineReplay.plan(
            routine: try routine([
                RoutineStep(summary: "Click", target: save, action: .click),
                RoutineStep(summary: "Key", action: .pressKey("return")),
            ]),
            observation: observation([element("ax-save", .button, "Save")], pixels: true),
            taskID: TaskID("t")
        )
        XCTAssertEqual(plan.actions[0].postcondition, plan.actions[1].postcondition)
    }
}
