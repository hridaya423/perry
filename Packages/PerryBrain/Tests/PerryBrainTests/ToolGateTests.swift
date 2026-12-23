@testable import PerryBrain
import XCTest

final class ToolGateTests: XCTestCase {
    func testTalkIsOfferedEveryAgentTool() {
        let agentOnly = ToolSpec(name: "app.launch", description: "", inputSchema: .object([:]), surfaces: [.agent])
        XCTAssertTrue(agentOnly.isOffered(on: .talk))
        XCTAssertFalse(agentOnly.isOffered(on: .guide))
        XCTAssertFalse(agentOnly.isOffered(on: .suggestions))
    }
}
