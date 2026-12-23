import Foundation
import XCTest
@testable import Perry

final class KokoroLineBufferTests: XCTestCase {
    func testKokoroLineBufferParsesSplitAndCombinedFrames() {
        var buffer = KokoroLineBuffer()
        let firstHeader = Data("{\"bytes\":4,\"rate\":24000}\n".utf8)
        let firstPayload = Data([1, 2, 3, 4])
        let secondHeader = Data("{\"bytes\":2,\"rate\":24000}\n".utf8)
        let secondPayload = Data([5, 6])
        let combined = firstHeader + firstPayload + secondHeader + secondPayload

        for chunkSize in [1, 3, 7, 19, combined.count] {
            buffer.clear()
            var offset = 0
            var decodedPayloads: [Data] = []
            var expectedRemaining = 0
            var currentPayload = Data()
            var readingHeader = true

            while offset < combined.count {
                let end = min(offset + chunkSize, combined.count)
                buffer.append(Data(combined[offset..<end]))
                offset = end

                while true {
                    if readingHeader {
                        guard let line = buffer.nextLine() else { break }
                        let json = (try? JSONSerialization.jsonObject(with: line) as? [String: Any]) ?? [:]
                        expectedRemaining = json["bytes"] as? Int ?? 0
                        currentPayload = Data()
                        readingHeader = false
                    } else {
                        guard let piece = buffer.takeBytes(upTo: expectedRemaining) else { break }
                        currentPayload.append(piece)
                        expectedRemaining -= piece.count
                        if expectedRemaining == 0 {
                            decodedPayloads.append(currentPayload)
                            readingHeader = true
                        }
                    }
                }
            }
            XCTAssertEqual(decodedPayloads, [firstPayload, secondPayload], "chunkSize=\(chunkSize)")
        }
    }
}
