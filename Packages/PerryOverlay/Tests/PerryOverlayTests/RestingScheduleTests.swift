import XCTest
@testable import PerryOverlay

final class RestingScheduleTests: XCTestCase {
    func testRestingBirdDrawnOnlyOnScheduleShowsWhatEveryFrameWouldShow() {
        let motion = PerryCharacterMotion()
        let start = 1_000.0
        func pose(at time: TimeInterval) -> PerryCharacterPose {
            motion.rig(at: time, position: .zero, mood: .resting, micLevel: 0, reduceMotion: false).pose
        }
        var shown = pose(at: start)
        let entries = PerryRestingSchedule(position: .zero, motion: motion, reduceMotion: false, paused: false)
            .entries(from: Date(timeIntervalSinceReferenceDate: start), mode: .normal)
        var iterator = entries
        _ = iterator.next()
        var due = iterator.next()!.timeIntervalSinceReferenceDate
        var draws = 0
        var wrong = 0
        for tick in Int(start * 15) + 1..<Int((start + 60) * 15) {
            let time = Double(tick) * PerryRestingSchedule.frame
            while due <= time {
                shown = pose(at: due)
                draws += 1
                due = iterator.next()!.timeIntervalSinceReferenceDate
            }
            if time < start + PerryCharacterRig.sleepAfter, shown != pose(at: time) { wrong += 1 }
        }
        XCTAssertEqual(wrong, 0)
        XCTAssertEqual(shown.face, .asleep)
        XCTAssertLessThan(draws, 60 + 45 * 3 + 8 * 4 + 16 * 15)
    }
}
