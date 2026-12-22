import PerryBrain
import XCTest
@testable import Perry

final class MachineProfileTests: XCTestCase {
    func testCurrentProfileReadsThisMachine() {
        let profile = MachineProfile.current()
        XCTAssertEqual(profile.memoryBytes, ProcessInfo.processInfo.physicalMemory)
        XCTAssertGreaterThan(profile.workingSetBytes, 0)
        XCTAssertLessThanOrEqual(profile.workingSetBytes, profile.memoryBytes)
        XCTAssertGreaterThan(profile.chip.generation, 0)
        XCTAssertGreaterThan(profile.gpuCores ?? 0, 0)
    }
}
