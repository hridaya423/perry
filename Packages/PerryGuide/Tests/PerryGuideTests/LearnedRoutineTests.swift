import XCTest
import CryptoKit
import PerryCore
import PerryRuntimes
@testable import PerryGuide

final class LearnedRoutineTests: XCTestCase {
    private let saveTarget = RoutineTarget(role: "button", label: "Save")
    private let fieldTarget = RoutineTarget(role: "textField", label: "Search")

    func testWithheldTypingBecomesAStepThatAsksEachRun() throws {
        let demo = RecordedDemonstration(bundleID: "com.example.app", events: [
            .click(fieldTarget),
            .typedWithheld(into: fieldTarget),
            .click(saveTarget)
        ])
        let routine = try RoutineInference.infer(demonstration: demo, name: "Search")
        XCTAssertEqual(routine.steps.map(\.action), [
            .typeText(.parameter(name: "text1", prompt: "What should I type into Search?")),
            .click
        ])
        XCTAssertEqual(routine.requiredParameters.map(\.name), ["text1"])
    }

    private func makeObservation(elements: [AXElement], bundleID: String = "com.example.app") -> GuideObservation {
        GuideObservation(
            snapshot: AXSnapshot(appBundleID: bundleID, windowTitle: "Main", elements: elements),
            processID: 42,
            windowID: 7,
            connectionGeneration: 3,
            screenshotData: Data("baseline-pixels".utf8)
        )
    }

    private func makeElement(stableID: String, role: AXElement.Role, label: String) -> AXElement {
        AXElement(
            stableID: stableID,
            role: role,
            label: label,
            frame: AXElementFrame(x: 0, y: 0, width: 10, height: 10),
            isActionable: true
        )
    }

    func testReplayResolvesTargetsAgainstFreshObservation() throws {
        let routine = try RoutineInference.infer(
            demonstration: RecordedDemonstration(bundleID: "com.example.app", events: [
                .click(fieldTarget),
                .typed(text: "report", into: fieldTarget),
                .click(saveTarget)
            ]),
            name: "Save a report"
        )
        let observation = makeObservation(elements: [
            makeElement(stableID: "ax-search", role: .textField, label: "Search"),
            makeElement(stableID: "ax-save", role: .button, label: "Save")
        ])
        let plan = try RoutineReplay.plan(routine: routine, observation: observation, taskID: TaskID("t"))
        XCTAssertEqual(plan.requestedScopes, [.computerControl])
        XCTAssertEqual(plan.actions.count, 2)
        guard case .computer(_, .typeText("report", .accessibilityID("ax-search"))) = plan.actions[0].operation else {
            return XCTFail("type step did not resolve to the fresh field ID")
        }
        XCTAssertEqual(plan.actions[0].postcondition, .elementValue("report"))
        guard case .computer(_, .click(.accessibilityID("ax-save"))) = plan.actions[1].operation,
              case .visualChange(let baseline) = plan.actions[1].postcondition else {
            return XCTFail("click step did not resolve or declare a visual baseline")
        }
        let expected = SHA256.hash(data: Data("baseline-pixels".utf8)).map { String(format: "%02x", $0) }.joined()
        XCTAssertEqual(baseline, expected)
        XCTAssertTrue(plan.actions.allSatisfy { $0.approvalRequirement == .plan })
    }

    func testReplayRefusesMissingAmbiguousAndForeignTargets() throws {
        let clickRoutine = try LearnedRoutine(name: "Click", appBundleIDs: ["com.example.app"], steps: [
            RoutineStep(summary: "Click Save", target: saveTarget, action: .click)
        ])
        XCTAssertThrowsError(try RoutineReplay.plan(
            routine: clickRoutine, observation: makeObservation(elements: [], bundleID: "com.other.app"), taskID: TaskID("t")
        )) { XCTAssertEqual($0 as? RoutineReplayError, .wrongApplication) }
        XCTAssertThrowsError(try RoutineReplay.plan(
            routine: clickRoutine, observation: makeObservation(elements: []), taskID: TaskID("t")
        )) { XCTAssertEqual($0 as? RoutineReplayError, .targetNotFound(step: 0)) }
        let duplicates = [
            makeElement(stableID: "one", role: .button, label: "Save"),
            makeElement(stableID: "two", role: .button, label: "Save")
        ]
        XCTAssertThrowsError(try RoutineReplay.plan(
            routine: clickRoutine, observation: makeObservation(elements: duplicates), taskID: TaskID("t")
        )) { XCTAssertEqual($0 as? RoutineReplayError, .ambiguousTarget(step: 0)) }
        let parameterRoutine = try LearnedRoutine(name: "P", appBundleIDs: ["com.example.app"], steps: [
            RoutineStep(summary: "Type", target: fieldTarget, action: .typeText(.parameter(name: "q", prompt: "?")))
        ])
        let observation = makeObservation(elements: [makeElement(stableID: "f", role: .textField, label: "Search")])
        XCTAssertThrowsError(try RoutineReplay.plan(
            routine: parameterRoutine, observation: observation, taskID: TaskID("t")
        )) { XCTAssertEqual($0 as? RoutineReplayError, .missingParameter("q")) }
    }

    func testLegacyJSONStoreFilesStillDecode() throws {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("perry-routines-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let routinesDir = directory.appendingPathComponent("Routines", isDirectory: true)
        try FileManager.default.createDirectory(at: routinesDir, withIntermediateDirectories: true)
        let legacy = """
        {"schemaVersion":1,"id":"\(UUID().uuidString)","name":"Old","bundleID":"com.example.app","steps":[{"summary":"Click Save","target":{"role":"button","label":"Save"},"action":{"click":{}}}],"createdAt":0}
        """
        try Data(legacy.utf8).write(to: routinesDir.appendingPathComponent("\(UUID().uuidString).json"))
        let loaded = RoutineStore(storageDirectory: directory).all()
        XCTAssertEqual(loaded.count, 1)
        XCTAssertEqual(loaded[0].bundleID, "com.example.app")
        XCTAssertEqual(loaded[0].provenance, .reviewed)
    }

    func testAClickPerryCouldNotIdentifyBecomesAStepThePersonDoes() throws {
        let routine = try RoutineInference.infer(
            demonstration: RecordedDemonstration(bundleID: "com.example.app", events: [
                .click(saveTarget),
                .unrecognizedClick
            ]),
            name: "Mixed"
        )
        XCTAssertEqual(routine.steps.map(\.requiresHuman), [false, true])
        XCTAssertEqual(routine.steps[1].summary, "Click something I could not identify")
    }

    func testReplayPausesOnManualSteps() throws {
        let routine = try LearnedRoutine(name: "Mix", appBundleIDs: ["com.example.app"], steps: [
            RoutineStep(summary: "Click Save", target: saveTarget, action: .click),
            RoutineStep(summary: "Confirm the dialog yourself", action: .click, requiresHuman: true)
        ])
        let observation = makeObservation(elements: [makeElement(stableID: "ax-save", role: .button, label: "Save")])
        let plan = try RoutineReplay.plan(routine: routine, observation: observation, taskID: TaskID("t"))
        XCTAssertEqual(plan.actions.count, 2)
        let manual = try XCTUnwrap(plan.actions.last)
        guard case .askUser(let prompt, _) = manual.operation else {
            return XCTFail("manual step should become an askUser pause")
        }
        XCTAssertTrue(prompt.contains("Confirm the dialog yourself"))
        XCTAssertEqual(manual.approvalRequirement, .action)
    }
}
