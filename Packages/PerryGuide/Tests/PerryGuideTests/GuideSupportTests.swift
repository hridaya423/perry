import XCTest
@testable import PerryGuide
import PerryOverlay
import PerryCore

final class GuideSupportTests: XCTestCase {
    private func button(_ id: String, x: Double, label: String?) -> AXElement {
        AXElement(
            stableID: id,
            role: .button,
            label: label,
            frame: AXElementFrame(x: x, y: 40, width: 90, height: 30),
            isActionable: true
        )
    }

    func testEverythingViewBuildsNumberedMarkers() {
        let snapshot = AXSnapshot(
            appBundleID: "com.apple.finder",
            windowTitle: "Desktop",
            elements: [button("a", x: 0, label: "First"), button("b", x: 200, label: "Second")]
        )
        let steps = [
            GuideStep(instruction: "this one First", target: .axElement(stableID: "a")),
            GuideStep(instruction: "next one Second", target: .axElement(stableID: "b")),
        ]

        let viewPlan = EverythingViewBuilder.build(steps: steps, snapshot: snapshot)

        XCTAssertNotNil(viewPlan)
        XCTAssertEqual(viewPlan?.markers.map(\.number), [1, 2])
        XCTAssertEqual(viewPlan?.markers.count, 2)
        XCTAssertEqual(viewPlan?.markers[1].position.x ?? 0, 245)
    }

    func testEverythingViewSkipsMissingTargetsAndVerbalSteps() {
        let snapshot = AXSnapshot(
            appBundleID: "x",
            windowTitle: "W",
            elements: [button("exists", x: 10, label: nil)]
        )
        let steps = [
            GuideStep(instruction: "gone", target: .axElement(stableID: "missing")),
            GuideStep(instruction: "just words", target: .verbalOnly),
            GuideStep(instruction: "real one", target: .axElement(stableID: "exists")),
        ]

        let viewPlan = EverythingViewBuilder.build(steps: steps, snapshot: snapshot)
        XCTAssertEqual(viewPlan?.markers.count, 1)
    }

    func testEverythingViewNilWhenNothingDrawable() {
        let snapshot = AXSnapshot(appBundleID: "x", windowTitle: "W", elements: [])
        let steps = [GuideStep(instruction: "words", target: .verbalOnly)]
        XCTAssertNil(EverythingViewBuilder.build(steps: steps, snapshot: snapshot))
    }
}

final class GuideIntentParserTests: XCTestCase {
    func testGuideTriggers() {
        XCTAssertEqual(GuideIntentParser.parse("show me how to tag files"), .guide(goal: "how to tag files"))
        XCTAssertEqual(GuideIntentParser.parse("teach me the export flow"), .guide(goal: "the export flow"))
        XCTAssertEqual(GuideIntentParser.parse("how do I rename a clip"), .guide(goal: "rename a clip"))
    }

    func testShowMeTeachesOnlyWhenAskedHow() {
        for goal in ["how to tag files", "how I add a column", "the steps to export this", "where to change the font", "where I turn that on", "what to click"] {
            XCTAssertEqual(GuideIntentParser.parse("Show me \(goal)"), .guide(goal: goal))
        }
        for text in ["show me my downloads", "show me the biggest file in here", "show me next week", "show me what’s using the battery", "show me where Lisbon is"] {
            XCTAssertEqual(GuideIntentParser.parse(text), .notAGuideRequest, text)
        }
    }

    func testShowEverythingTriggerWinsOverGuide() {
        XCTAssertEqual(
            GuideIntentParser.parse("show me everything for exporting"),
            .showEverything(goal: "for exporting")
        )
    }

    func testShowingEverythingInAnAppIsNotALesson() {
        for text in ["Show me everything as a list rather than big icons", "show me everything in Downloads", "show me everything I’ve saved", "show me everything that’s running"] {
            XCTAssertEqual(GuideIntentParser.parse(text), .notAGuideRequest, text)
        }
        for text in ["show me everything", "Show me everything, please", "show me everything I need to do", "show all steps"] {
            guard case .showEverything = GuideIntentParser.parse(text) else { return XCTFail(text) }
        }
    }

    func testDoTrigger() {
        XCTAssertEqual(GuideIntentParser.parse("Perry, do the weekly backup"), .doTask(goal: "the weekly backup"))
    }

    func testDismissals() {
        XCTAssertEqual(GuideIntentParser.parse("stop"), .dismiss)
        XCTAssertEqual(GuideIntentParser.parse("cancel"), .dismiss)
    }

    func testNonRequestsAreRejected() {
        XCTAssertEqual(GuideIntentParser.parse(""), .notAGuideRequest)
        XCTAssertEqual(GuideIntentParser.parse("what a lovely day"), .notAGuideRequest)
        XCTAssertEqual(GuideIntentParser.parse("help me write a poem"), .notAGuideRequest)
    }
}
