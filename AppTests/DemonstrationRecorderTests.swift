import XCTest
import PerryGuide
@testable import Perry

@MainActor
final class DemonstrationRecorderTests: XCTestCase {
    private func makeRecorder(elements: [AXElement]) -> DemonstrationRecorder {
        DemonstrationRecorder(
            observe: {
                GuideObservation(snapshot: AXSnapshot(appBundleID: "com.example.app", windowTitle: "Main", elements: elements))
            },
            bundleIDProvider: { "com.example.app" }
        )
    }

    func testTypedTextFollowsLastClickTargetAndSecureFieldsDropText() async {
        let field = AXElement(
            stableID: "ax-field", role: .textField, label: "Notes",
            frame: AXElementFrame(x: 0, y: 0, width: 100, height: 20),
            isActionable: true, sensitivity: .ordinary
        )
        let secret = AXElement(
            stableID: "ax-secret", role: .textField, label: "Password",
            frame: AXElementFrame(x: 0, y: 30, width: 100, height: 20),
            isActionable: true, sensitivity: .secure
        )
        let recorder = makeRecorder(elements: [field, secret])
        recorder.start()
        await recorder.recordClick(axPoint: CGPointShim(x: 10, y: 10))
        recorder.recordKey(characters: "hello", keyCode: 4, modifiers: [])
        await recorder.recordClick(axPoint: CGPointShim(x: 10, y: 40))
        recorder.recordKey(characters: "s3cret", keyCode: 4, modifiers: [])
        let demo = await recorder.stop()
        XCTAssertEqual(demo?.events, [
            .click(RoutineTarget(role: "textField", label: "Notes")),
            .typed(text: "hello", into: RoutineTarget(role: "textField", label: "Notes")),
            .click(RoutineTarget(role: "textField", label: "Password"))
        ])
    }

    func testTypingIntoAFieldOfUnknownSensitivityIsRecordedWithoutItsText() async {
        let field = AXElement(
            stableID: "ax-field", role: .textField, label: "Subject",
            frame: AXElementFrame(x: 0, y: 0, width: 100, height: 20),
            isActionable: true
        )
        let recorder = makeRecorder(elements: [field])
        recorder.start()
        await recorder.recordClick(axPoint: CGPointShim(x: 10, y: 10))
        recorder.recordKey(characters: "h", keyCode: 4, modifiers: [])
        recorder.recordKey(characters: "i", keyCode: 34, modifiers: [])
        let demo = await recorder.stop()
        XCTAssertEqual(demo?.events, [
            .click(RoutineTarget(role: "textField", label: "Subject")),
            .typedWithheld(into: RoutineTarget(role: "textField", label: "Subject")),
        ])
    }

    func testTypingAfterTabOrReturnIsNotRecordedUntilTheNextClick() async {
        let field = AXElement(
            stableID: "ax-field", role: .textField, label: "Notes",
            frame: AXElementFrame(x: 0, y: 0, width: 100, height: 20),
            isActionable: true, sensitivity: .ordinary
        )
        let recorder = makeRecorder(elements: [field])
        recorder.start()
        await recorder.recordClick(axPoint: CGPointShim(x: 10, y: 10))
        recorder.recordKey(characters: "hello", keyCode: 4, modifiers: [])
        recorder.recordKey(characters: "\t", keyCode: 48, modifiers: [])
        recorder.recordKey(characters: "s3cret", keyCode: 4, modifiers: [])
        recorder.recordKey(characters: "\r", keyCode: 36, modifiers: [])
        recorder.recordKey(characters: "more", keyCode: 4, modifiers: [])
        await recorder.recordClick(axPoint: CGPointShim(x: 10, y: 10))
        recorder.recordKey(characters: "again", keyCode: 4, modifiers: [])
        let demo = await recorder.stop()
        let notes = RoutineTarget(role: "textField", label: "Notes")
        XCTAssertEqual(demo?.events, [
            .click(notes),
            .typed(text: "hello", into: notes),
            .keyPress("tab"),
            .keyPress("return"),
            .click(notes),
            .typed(text: "again", into: notes)
        ])
    }
}
