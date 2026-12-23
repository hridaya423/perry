import AppKit
import SwiftUI
import XCTest
import PerryBrain
import PerryGuide
@testable import Perry

@MainActor
final class NotchPresentationTests: XCTestCase {
    func testCollapsingDoesNotResolveApprovalAndDismissResolvesCancel() async {
        let presentation = NotchPresentation()
        let presenter = IntentCardPresenter(presentation: presentation)
        let card = IntentCard(title: "Remove file", detail: "Remove selected file", tier: .red, targetSummary: "Selected file")
        let asking = Task { await presenter.present(card: card) }
        for _ in 0..<200 where presentation.current == nil { await Task.yield() }
        presentation.showsInteraction = false
        XCTAssertEqual(presentation.current?.priority, .approval)
        presenter.dismiss()
        presenter.dismiss()
        let decision = await asking.value
        XCTAssertFalse(decision, "Approval must cancel")
        XCTAssertNil(presentation.current)
    }

    func testCancellingAnApprovalResolvesItAndLeavesALaterRequestPending() async {
        let presentation = NotchPresentation()
        let presenter = IntentCardPresenter(presentation: presentation)
        let card = IntentCard(title: "Remove file", detail: nil, tier: .orange, targetSummary: "Selected file")
        let first = Task { await presenter.present(card: card) }
        for _ in 0..<200 where presentation.current == nil { await Task.yield() }
        first.cancel()
        let firstDecision = await first.value
        XCTAssertFalse(firstDecision, "Stop must resolve the pending approval as denied")
        XCTAssertNil(presentation.current)
        let second = Task { await presenter.present(card: card) }
        for _ in 0..<200 where presentation.current == nil { await Task.yield() }
        for _ in 0..<20 { await Task.yield() }
        XCTAssertNotNil(presentation.current, "A late cancel hop from the first request must not dismiss the second")
        presenter.dismiss()
        let secondDecision = await second.value
        XCTAssertFalse(secondDecision)
        XCTAssertNil(presentation.current)
    }

    func testToolApprovalDeniesWhenStoppedWhilePending() async {
        let presentation = NotchPresentation.shared
        let call = ToolCall(id: "1", name: "files.write", arguments: .object([:]))
        let spec = ToolSpec(name: "files.write", description: "write", inputSchema: .object([:]), tier: .orange)
        let pending = Task {
            await ToolApprovalPresenter.present(call: call, spec: spec, consentStore: ToolConsentStore(directory: nil))
        }
        for _ in 0..<200 where presentation.current == nil { await Task.yield() }
        XCTAssertEqual(presentation.current?.priority, .approval)
        pending.cancel()
        let approval = await pending.value
        XCTAssertEqual(approval, .denied)
        XCTAssertNil(presentation.current)
    }
}
