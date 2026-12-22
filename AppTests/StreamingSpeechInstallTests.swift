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

    func testOnlyEnglishIsOfferedTheEnglishModel() {
        XCTAssertFalse(StreamingSpeechInstaller.isOffered(language: "de-DE"))
        XCTAssertEqual(StreamingSpeechInstaller.isOffered(language: "en-GB"), !StreamingSpeech.isInstalled)
    }

    func testTheRealModelDownloads() async throws {
        guard ProcessInfo.processInfo.environment["PERRY_LIVE_SPEECH_DOWNLOAD"] == "1" else { throw XCTSkip("Set PERRY_LIVE_SPEECH_DOWNLOAD=1") }
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: root) }
        let directory = root.appendingPathComponent("320ms")
        try await StreamingSpeech.install(to: directory) { _ in }
        XCTAssertTrue(StreamingSpeech.isModel(directory))
        XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: root.path), ["320ms"])
        _ = try await StreamingSpeech.decoder(from: directory)
    }
}
