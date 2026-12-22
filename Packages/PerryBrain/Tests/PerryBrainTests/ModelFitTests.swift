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

    func testOffersHoloAsRecommendedAndGuiOwlAsSmall() {
        let result = offers(gb: 48, freeGB: 100)
        XCTAssertEqual(result.map(\.rung.id), ["Holo-3.1-4B-Q4_K_M", "GUI-Owl-1.5-2B-Q4_K_M"])
        XCTAssertEqual(ModelFit.recommended(result)?.size, .recommended)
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

    func testChipParsing() {
        XCTAssertEqual(Chip(brandString: "Apple M4 Pro"), Chip(generation: 4, kind: .pro))
        XCTAssertEqual(Chip(brandString: "Apple M1"), Chip(generation: 1, kind: .base))
        XCTAssertEqual(Chip(brandString: "Apple M2 Max"), Chip(generation: 2, kind: .max))
        XCTAssertEqual(Chip(brandString: "Apple M3 Ultra"), Chip(generation: 3, kind: .ultra))
        XCTAssertEqual(Chip(brandString: "Apple M5"), Chip(generation: 5, kind: .base))
        XCTAssertEqual(Chip(brandString: "Intel(R) Core(TM) i9"), Chip(generation: 0, kind: .base))
    }

    func testFitRuleIsSeventyFivePercentOfTheWorkingSet() {
        let model = ModelRung.guiOwl15_2B_Q4KM
        let limit = UInt64(model.activeGB * 1e9 / 0.75)
        var spec = profile("M4 Pro", gb: 16)
        spec.workingSetBytes = limit - 1_000_000
        XCTAssertFalse(ModelFit.fits(model, on: spec))
        spec.workingSetBytes = limit + 1_000_000
        XCTAssertTrue(ModelFit.fits(model, on: spec))
    }

    func testOnlyMacsBelowSixteenGigabytesUseTheCompactSize() {
        let model = ModelRung.holo31_4B_Q4KM
        for (gb, fits) in [(UInt64(8), true), (UInt64(16), false)] {
            var spec = profile("M2", gb: gb)
            spec.workingSetBytes = 6_300_000_000
            XCTAssertEqual(ModelFit.fits(model, on: spec), fits, "\(gb) GB")
        }
    }
}
