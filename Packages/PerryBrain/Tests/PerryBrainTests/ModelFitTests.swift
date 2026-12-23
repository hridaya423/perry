import XCTest
@testable import PerryBrain

final class ModelFitTests: XCTestCase {
    private let gib: UInt64 = 1 << 30

    private func profile(_ chip: String, gb: UInt64, workingSetShare: Double = 0.78) -> MachineProfile {
        let memory = gb * gib
        return MachineProfile(
            memoryBytes: memory,
            workingSetBytes: UInt64(Double(memory) * workingSetShare),
            chip: Chip(brandString: "Apple \(chip)"),
            gpuCores: nil,
            powerSource: .ac,
            lowPowerMode: false,
            thermalState: .nominal,
            appleIntelligenceAvailable: false
        )
    }

    private func offers(gb: UInt64, workingSetShare: Double = 0.75, freeGB: Double) -> [ModelOffer] {
        ModelFit.offers(profile: profile("M4 Pro", gb: gb, workingSetShare: workingSetShare), freeDiskBytes: Int64(freeGB * 1e9))
    }

    func testRecommendationStepsDownWhenTheDiskIsTooSmall() {
        let result = offers(gb: 48, freeGB: 4)
        XCTAssertEqual(result[0].blocker, .disk(neededGB: 5.74))
        XCTAssertEqual(ModelFit.recommended(result)?.size, .small)
    }

    func testEightGigabytesWithASmallWorkingSetBlocksHoloOnMemory() {
        let result = offers(gb: 8, workingSetShare: 0.67, freeGB: 100)
        XCTAssertEqual(result.map(\.blocker), [.memory, nil])
        XCTAssertEqual(ModelFit.recommended(result)?.size, .small)
    }
}
