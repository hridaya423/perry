import XCTest
import PerryBrain
@testable import Perry

@MainActor
final class TaskSteeringTests: XCTestCase {
    private var delivered: [(id: String, instruction: String, context: String)] = []
    private var said: [String] = []
    private var candidates: [SteerRouter.Candidate] = []

    private func steering() -> TaskSteering {
        TaskSteering(actions: .init(
            candidates: { self.candidates },
            deliver: { self.delivered.append(($0, $1, $2)) },
            say: { self.said.append($0) }
        ))
    }

    private let sheet = SteerRouter.Candidate(id: "sheet", goal: "total the spreadsheet", windowIDs: [1])
    private let mail = SteerRouter.Candidate(id: "mail", goal: "draft a reply to Priya", windowIDs: [2])

    func testAnAmbiguousCorrectionIsHeldUntilTheUserPicksATask() {
        candidates = [sheet, mail]
        let steering = steering()
        let pointer = SteerPointer(context: "What the user pointed at")

        XCTAssertTrue(steering.handle("no, that column", pointer: pointer))
        XCTAssertTrue(delivered.isEmpty)
        XCTAssertEqual(said, ["Which task: “total the spreadsheet” or “draft a reply to Priya”?"])

        XCTAssertTrue(steering.handle("the spreadsheet one"))
        XCTAssertEqual(delivered.map(\.id), ["sheet"])
        XCTAssertEqual(delivered.first?.instruction, "no, that column")
        XCTAssertEqual(delivered.first?.context, "What the user pointed at")
    }

    func testACorrectionForAPausedTaskIsReportedAndNotDelivered() {
        var paused = sheet
        paused.state = .paused
        candidates = [paused, mail]

        XCTAssertTrue(steering().handle("no, the spreadsheet needs March"))
        XCTAssertTrue(delivered.isEmpty)
        XCTAssertEqual(said, ["“total the spreadsheet” is paused, so I didn’t send that. Resume it, then say it again."])
    }

    func testAnUnreadCorrectionStaysReportable() {
        var pending = PendingCorrections()
        pending.add(sent: "use column C\n\ncontext", said: "use column C")

        XCTAssertFalse(pending.applied(note: "paused after 1 tool calls"))
        XCTAssertEqual(pending.unread, "“use column C”")
        XCTAssertTrue(pending.applied(note: "steer: use column C\n\ncontext"))
        XCTAssertNil(pending.unread)
    }
}
