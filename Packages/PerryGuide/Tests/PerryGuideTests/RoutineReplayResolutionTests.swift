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

    func testClickRoutineStillRefusesToPlanWithoutPixels() throws {
        XCTAssertThrowsError(try RoutineReplay.plan(
            routine: try routine([RoutineStep(summary: "Click", target: save, action: .click)]),
            observation: observation([element("ax-save", .button, "Save")], pixels: false),
            taskID: TaskID("t")
        )) { XCTAssertEqual($0 as? RoutineReplayError, .missingVisualBaseline(step: 0)) }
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
}
