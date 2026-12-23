import AppKit
import PerryBrain
import SwiftUI
import XCTest
@testable import Perry

@MainActor
final class FirstGoalTests: XCTestCase {
    func testOnlyScreenTasksNeedScreenRecording() {
        XCTAssertTrue(FirstGoal.guide(app: "Figma").needsScreen)
        XCTAssertTrue(FirstGoal.make.needsScreen)
        XCTAssertFalse(FirstGoal.ask.needsScreen)
    }
}
