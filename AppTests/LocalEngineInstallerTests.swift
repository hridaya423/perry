import CryptoKit
import PerryBrain
import XCTest
@testable import Perry

private final class DownloadServer: URLProtocol {
    nonisolated(unsafe) static var bodies: [String: Data] = [:]
    nonisolated(unsafe) static var requested: [String] = []

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func stopLoading() {}

    override func startLoading() {
        let name = request.url!.lastPathComponent
        Self.requested.append(name)
        let body = Self.bodies[name]
        let response = HTTPURLResponse(url: request.url!, statusCode: body == nil ? 404 : 200, httpVersion: "HTTP/1.1", headerFields: nil)!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: body ?? Data())
        client?.urlProtocolDidFinishLoading(self)
    }
}

@MainActor
final class LocalEngineInstallerTests: XCTestCase {
    private var root: URL!
    private var installer: LocalEngineInstaller!
    private var downloader: ModelDownloader!
    private let rung = ModelRung.guiOwl15_2B_Q4KM

    override func setUp() async throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        let archive = try makeArchive(leaving: [])
        installer = LocalEngineInstaller(directory: root.appendingPathComponent("LocalEngine"), archive: Self.file("engine.tar.gz", archive))
        let weights = Data("weights".utf8)
        let tree = rung.files.map { #"{"path":"\#($0)","lfs":{"oid":"\#(Self.hex(weights))","size":\#(weights.count)}}"# }
        DownloadServer.requested = []
        DownloadServer.bodies = ["engine.tar.gz": archive, "main": Data("[\(tree.joined(separator: ","))]".utf8)]
        for file in rung.files { DownloadServer.bodies[file] = weights }
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [DownloadServer.self]
        downloader = ModelDownloader(session: URLSession(configuration: configuration), freeSpace: { _ in 100 << 30 })
    }

    override func tearDown() async throws {
        try? FileManager.default.removeItem(at: root)
    }

    func testTheEngineArrivesWithTheFirstModelAndTheOldOneGoes() async throws {
        let old = installer.directory.appendingPathComponent("b1", isDirectory: true)
        try FileManager.default.createDirectory(at: old, withIntermediateDirectories: true)
        let key = installer.directory.appendingPathComponent("api-key")
        try Data("key".utf8).write(to: key)
        let local = makeBrain()
        XCTAssertEqual(local.phase, .notSetUp)

        await local.setUp(rung)

        XCTAssertEqual(local.phase, .ready)
        XCTAssertEqual(local.installed, rung)
        XCTAssertNotNil(local.provider)
        XCTAssertFalse(FileManager.default.fileExists(atPath: old.path))
        XCTAssertTrue(FileManager.default.fileExists(atPath: key.path))
        XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: installer.directory.path).sorted(), ["api-key", LocalEngineInstaller.version])
        let library = installer.binary.deletingLastPathComponent().appendingPathComponent("libllama.0.dylib")
        XCTAssertEqual(try FileManager.default.attributesOfItem(atPath: library.path)[.type] as? FileAttributeType, .typeRegular, "A link would point at a file that was not kept")
    }

    func testADownloadedModelFetchesOnlyTheMissingEngine() async throws {
        try placeModel()
        let local = makeBrain()
        XCTAssertNil(local.provider)
        await local.fetchMissingEngine()
        XCTAssertEqual(local.phase, .ready)
        XCTAssertEqual(DownloadServer.requested, ["engine.tar.gz"])
    }

    func testNothingDownloadsAtLaunchWithoutAModel() async {
        let local = makeBrain()
        await local.fetchMissingEngine()
        XCTAssertEqual(local.phase, .notSetUp)
        XCTAssertEqual(DownloadServer.requested, [])
    }

    func testAnIncompleteArchiveNeverLooksInstalled() async throws {
        try placeModel()
        let archive = try makeArchive(leaving: ["libggml.0.dylib"])
        installer.archive = Self.file("engine.tar.gz", archive)
        DownloadServer.bodies["engine.tar.gz"] = archive
        let local = makeBrain()
        await local.fetchMissingEngine()
        guard case .failed = local.phase else { return XCTFail("Expected a failure, got \(local.phase)") }
        XCTAssertFalse(installer.isInstalled)
        XCTAssertNil(local.provider)
    }

    func testTheRealEngineDownloadsAndRuns() async throws {
        guard ProcessInfo.processInfo.environment["PERRY_LIVE_ENGINE"] == "1" else { throw XCTSkip("Set PERRY_LIVE_ENGINE=1") }
        try placeModel()
        let real = LocalEngineInstaller(directory: root.appendingPathComponent("Real"))
        let local = LocalBrain(installer: real, modelsDirectory: root.appendingPathComponent("Models"))
        await local.fetchMissingEngine()
        XCTAssertEqual(local.phase, .ready)
        let process = Process()
        let output = Pipe()
        process.executableURL = real.binary
        process.arguments = ["--version"]
        process.standardError = output
        process.standardOutput = output
        try process.run()
        let text = String(decoding: output.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
        process.waitUntilExit()
        XCTAssertEqual(process.terminationStatus, 0, text)
        XCTAssertTrue(text.contains(LocalEngineInstaller.version.dropFirst()), text)
    }

    private func makeBrain() -> LocalBrain {
        LocalBrain(installer: installer, modelsDirectory: root.appendingPathComponent("Models"), downloader: downloader)
    }

    private func placeModel() throws {
        let folder = root.appendingPathComponent("Models/\(rung.id)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        for file in rung.files { try Data([1]).write(to: folder.appendingPathComponent(file)) }
    }

    private func makeArchive(leaving missing: Set<String>) throws -> Data {
        let folder = root.appendingPathComponent("make-\(UUID().uuidString)/llama-test")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        for file in LocalEngineInstaller.files where !missing.contains(file) {
            let url = folder.appendingPathComponent(file)
            if file == "libllama.0.dylib" {
                try Data(file.utf8).write(to: folder.appendingPathComponent("libllama.0.1.dylib"))
                try FileManager.default.createSymbolicLink(atPath: url.path, withDestinationPath: "libllama.0.1.dylib")
            } else {
                try Data(file.utf8).write(to: url)
            }
        }
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: folder.appendingPathComponent("llama-server").path)
        let archive = folder.deletingLastPathComponent().appendingPathComponent("engine.tar.gz")
        let tar = Process()
        tar.executableURL = URL(fileURLWithPath: "/usr/bin/tar")
        tar.arguments = ["-czf", archive.path, "-C", folder.deletingLastPathComponent().path, folder.lastPathComponent]
        try tar.run()
        tar.waitUntilExit()
        return try Data(contentsOf: archive)
    }

    private static func file(_ name: String, _ body: Data) -> ModelFile {
        ModelFile(path: name, url: URL(string: "https://example.com/\(name)")!, size: Int64(body.count), sha256: hex(body))
    }

    private static func hex(_ data: Data) -> String {
        SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
    }
}
