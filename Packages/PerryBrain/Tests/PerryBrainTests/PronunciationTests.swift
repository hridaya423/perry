import XCTest
@testable import PerryBrain

final class PronunciationTests: XCTestCase {
    func testRespellingReplacesWholeWordsOnly() {
        let entries = [Pronunciation(written: "Hridya", spoken: "Hrid-yah"), Pronunciation(written: "Siobhan", spoken: "Shi-vawn")]
        XCTAssertEqual(PronunciationStore.respell("Hi Hridya, Siobhan's notes are ready. Hridyas?", with: entries),
                       "Hi Hrid-yah, Shi-vawn's notes are ready. Hridyas?")
    }
}
