import SwiftUI
import XCTest
@testable import Perry

private final class AnswerBox<Answer> {
    var answer: ((Answer) -> Void)?
}

@MainActor
final class NotchAskTests: XCTestCase {
    private func waitForEntry(in presentation: NotchPresentation) async -> UUID? {
        for _ in 0..<200 where presentation.current == nil {
            await Task.yield()
        }
        return presentation.current?.id
    }

    func testCancelAskResolvesWithTheCancelledValue() async throws {
        let presentation = NotchPresentation()
        let id = UUID()
        let asking = Task {
            await presentation.ask(id: id, priority: .approval, cancelled: false) { _ in Text("Confirm") }
        }
        _ = await waitForEntry(in: presentation)
        presentation.cancelAsk(id)
        let result = await asking.value
        XCTAssertFalse(result)
        XCTAssertFalse(presentation.contains(id))
    }

    func testAnswerAfterCancelAskIsIgnored() async throws {
        let presentation = NotchPresentation()
        let id = UUID()
        let box = AnswerBox<Bool>()
        let asking = Task {
            await presentation.ask(id: id, priority: .approval, cancelled: false) { answer in
                box.answer = answer
                return Text("Confirm")
            }
        }
        _ = await waitForEntry(in: presentation)
        presentation.cancelAsk(id)
        box.answer?(true)
        let result = await asking.value
        XCTAssertFalse(result)
    }
}
