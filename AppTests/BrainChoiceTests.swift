import PerryBrain
import XCTest
@testable import Perry

@MainActor
final class BrainChoiceTests: XCTestCase {
    private let cursor = AcpAgent(id: "cursor", name: "Cursor", command: "cursor-agent", arguments: ["acp"])

    func testTheSavedChoiceWinsThenTheFirstReadyRow() {
        let rows = CloudBrainList.rows(claudeCodeInstalled: true, agents: [cursor])
        var states: [BrainController.ModelChoice: SetupState] = [.chatGPT: .needsSignIn, .claudeCode: .ready(detail: "Signed in"), .acp: .ready(detail: "Installed")]
        XCTAssertEqual(CloudBrainList.preselected(saved: .chatGPT, savedAgent: nil, rows: rows, states: states, hasProfile: false), .chatGPT)
        XCTAssertEqual(CloudBrainList.preselected(saved: .acp, savedAgent: cursor, rows: rows, states: states, hasProfile: false), .agent(cursor))
        XCTAssertNil(CloudBrainList.preselected(saved: .local, savedAgent: nil, rows: rows, states: states, hasProfile: false))
        XCTAssertEqual(CloudBrainList.preselected(saved: nil, savedAgent: nil, rows: rows, states: states, hasProfile: false), .claudeCode)
        states = [.chatGPT: .needsSignIn, .claudeCode: .needsSignIn, .acp: .notInstalled]
        XCTAssertEqual(CloudBrainList.preselected(saved: nil, savedAgent: nil, rows: rows, states: states, hasProfile: true), .apiKey)
        XCTAssertNil(CloudBrainList.preselected(saved: nil, savedAgent: nil, rows: rows, states: states, hasProfile: false))
    }

    func testTheRemovedSmallBrainChoiceCountsAsUnloadWhenIdle() {
        let saved = PerryPreferences.localMemoryBudget
        defer { PerryPreferences.localMemoryBudget = saved }
        PerryPreferences.localMemoryBudget = "upTo2GB"
        XCTAssertEqual(LocalBrain.Budget.saved, .nothing)
    }

    static func profile(gb: UInt64, chip: String, appleIntelligence: Bool = true) -> MachineProfile {
        MachineProfile(
            memoryBytes: gb << 30, workingSetBytes: (gb << 30) * 3 / 4, chip: Chip(brandString: chip), gpuCores: 20,
            powerSource: .ac, lowPowerMode: false, thermalState: .nominal, appleIntelligenceAvailable: appleIntelligence
        )
    }
}
