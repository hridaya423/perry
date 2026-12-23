import XCTest
@testable import Perry

@MainActor
final class StreamingSpeechInstallTests: XCTestCase {
    func testAHalfDownloadedModelDoesNotCountAsInstalled() throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: directory) }
        try FileManager.default.createDirectory(at: directory.appendingPathComponent("decoder.mlmodelc"), withIntermediateDirectories: true)
        try Data().write(to: directory.appendingPathComponent("vocab.json"))
        XCTAssertFalse(StreamingSpeech.isModel(directory))
        for model in ["streaming_encoder.mlmodelc", "joint_decision.mlmodelc"] {
            try FileManager.default.createDirectory(at: directory.appendingPathComponent(model), withIntermediateDirectories: true)
        }
        XCTAssertTrue(StreamingSpeech.isModel(directory))
    }
}
