import Foundation
import XCTest
@testable import Perry

final class CuaDiscoveryCacheTests: XCTestCase {
    private var directory: URL!

    override func setUpWithError() throws {
        directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("CuaDiscoveryCacheTests-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws {
        try? FileManager.default.removeItem(at: directory)
    }

    func testRepeatedDiscoveryVerifiesTheDriverOnce() throws {
        let bundle = try makeBundle()
        let cache = CuaDiscoveryCache()
        let verifications = Counter()

        let first = CuaDriverConfiguration.discover(bundle: bundle, identityVerifier: { _ in verifications.bump(); return true }, codeIdentityReader: { _ in nil }, cache: cache)
        let second = CuaDriverConfiguration.discover(bundle: bundle, identityVerifier: { _ in verifications.bump(); return true }, codeIdentityReader: { _ in nil }, cache: cache)

        XCTAssertNotNil(first)
        XCTAssertEqual(first?.executableURL, second?.executableURL)
        XCTAssertEqual(verifications.value, 1)
    }

    func testReplacedDriverIsVerifiedAgain() throws {
        let bundle = try makeBundle()
        let cache = CuaDiscoveryCache()
        let verifications = Counter()
        let discover = {
            CuaDriverConfiguration.discover(bundle: bundle, identityVerifier: { _ in verifications.bump(); return true }, codeIdentityReader: { _ in nil }, cache: cache)
        }
        XCTAssertNotNil(discover())

        let driver = try XCTUnwrap(bundle.url(forResource: "cua-driver", withExtension: nil, subdirectory: "CuaDriver/bin"))
        try Data([1, 2, 3, 4]).write(to: driver)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: driver.path)

        XCTAssertNotNil(discover())
        XCTAssertEqual(verifications.value, 2)
    }

    func testChangedManifestIsCheckedAgain() throws {
        let bundle = try makeBundle()
        let cache = CuaDiscoveryCache()
        let verifications = Counter()
        let discover = {
            CuaDriverConfiguration.discover(bundle: bundle, identityVerifier: { _ in verifications.bump(); return true }, codeIdentityReader: { _ in nil }, cache: cache)
        }
        XCTAssertNotNil(discover())
        let manifest = try XCTUnwrap(bundle.url(forResource: "capabilities", withExtension: "yaml", subdirectory: "CuaDriver"))
        try Data("changed capabilities".utf8).write(to: manifest)

        XCTAssertNotNil(discover())
        XCTAssertEqual(verifications.value, 2)
    }

    func testRejectedDriverIsNeverRemembered() throws {
        let bundle = try makeBundle()
        let cache = CuaDiscoveryCache()
        let verifications = Counter()
        for _ in 0..<2 {
            XCTAssertNil(CuaDriverConfiguration.discover(bundle: bundle, identityVerifier: { _ in verifications.bump(); return false }, codeIdentityReader: { _ in nil }, cache: cache))
        }
        XCTAssertEqual(verifications.value, 2)
    }

    func testUnchangedManifestIsNotRewritten() throws {
        let apps = directory.appendingPathComponent("Applications", isDirectory: true)
        try makeApp("One.app", bundleID: "com.example.One", in: apps)
        let support = directory.appendingPathComponent("CuaDriver", isDirectory: true)
        func materialize() throws -> URL {
            try XCTUnwrap(CuaCapabilityManifest.materialize(
                into: support, hostBundleID: "dev.perry.Perry", applicationDirectories: [apps], extraBundleIDs: []
            ))
        }
        let url = try materialize()
        let written = CuaFileSignature.describe(url)

        XCTAssertEqual(try materialize(), url)
        XCTAssertEqual(CuaFileSignature.describe(url), written)

        try makeApp("Two.app", bundleID: "com.example.Two", in: apps)
        _ = try materialize()
        XCTAssertNotEqual(CuaFileSignature.describe(url), written)
        XCTAssertTrue(try String(contentsOf: url, encoding: .utf8).contains("com.example.Two"))
    }

    func testBundleIDCacheReadsAChangedInfoPlist() throws {
        let apps = directory.appendingPathComponent("Applications", isDirectory: true)
        try makeApp("Swap.app", bundleID: "com.example.Before", in: apps)
        let app = apps.appendingPathComponent("Swap.app")
        XCTAssertEqual(CuaAppBundleIDCache.bundleID(for: app), "com.example.Before")
        XCTAssertEqual(CuaAppBundleIDCache.bundleID(for: app), "com.example.Before")

        try makeApp("Swap.app", bundleID: "com.example.AfterTheChange", in: apps)

        XCTAssertEqual(CuaAppBundleIDCache.bundleID(for: app), "com.example.AfterTheChange")
    }

    func testExitBellWakesAWaiterBeforeItsLimit() async {
        let bell = CuaExitBell()
        let seen = bell.count
        Task {
            try? await Task.sleep(for: .milliseconds(20))
            bell.ring()
        }
        let began = ContinuousClock.now
        await bell.wait(after: seen, limit: .seconds(5))
        XCTAssertLessThan(began.duration(to: .now), .seconds(2))
    }

    func testExitBellRemembersARingThatArrivedBeforeTheWait() async {
        let bell = CuaExitBell()
        let seen = bell.count
        bell.ring()
        let began = ContinuousClock.now
        await bell.wait(after: seen, limit: .seconds(5))
        XCTAssertLessThan(began.duration(to: .now), .seconds(1))
    }

    func testExitBellStopsWaitingAtItsLimitWithoutARing() async {
        let bell = CuaExitBell()
        let began = ContinuousClock.now
        await bell.wait(after: bell.count, limit: .milliseconds(40))
        XCTAssertGreaterThanOrEqual(began.duration(to: .now), .milliseconds(30))
    }

    private final class Counter: @unchecked Sendable {
        private let lock = NSLock()
        private var count = 0
        var value: Int { lock.withLock { count } }
        func bump() { lock.withLock { count += 1 } }
    }

    private func makeApp(_ name: String, bundleID: String, in directory: URL) throws {
        let contents = directory.appendingPathComponent(name).appendingPathComponent("Contents")
        try FileManager.default.createDirectory(at: contents, withIntermediateDirectories: true)
        let plist: [String: Any] = ["CFBundleIdentifier": bundleID]
        try (plist as NSDictionary).write(to: contents.appendingPathComponent("Info.plist"), atomically: true)
    }

    private func makeBundle() throws -> Bundle {
        let bundleURL = directory.appendingPathComponent("Perry.app", isDirectory: true)
        let contents = bundleURL.appendingPathComponent("Contents", isDirectory: true)
        let cua = contents.appendingPathComponent("Resources/CuaDriver", isDirectory: true)
        let bin = cua.appendingPathComponent("bin", isDirectory: true)
        let macOS = contents.appendingPathComponent("MacOS", isDirectory: true)
        try FileManager.default.createDirectory(at: bin, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: macOS, withIntermediateDirectories: true)
        let info: [String: Any] = [
            "CFBundleExecutable": "Perry", "CFBundleIdentifier": "dev.perry.Perry.cachefixture", "CFBundlePackageType": "APPL",
        ]
        try (info as NSDictionary).write(to: contents.appendingPathComponent("Info.plist"), atomically: true)
        try Data("capabilities".utf8).write(to: cua.appendingPathComponent("capabilities.yaml"))
        for url in [macOS.appendingPathComponent("Perry"), bin.appendingPathComponent("cua-driver")] {
            try Data([1]).write(to: url)
            try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: url.path)
        }
        return try XCTUnwrap(Bundle(url: bundleURL))
    }
}
