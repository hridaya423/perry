import AppKit
import ApplicationServices
import Foundation
import Security

/// Identifies a file by inode, size and change times, so a replaced or rewritten file never matches an older reading.
/// `ctime` cannot be set from user space, which keeps a restored `mtime` from hiding a change.
enum CuaFileSignature {
    static func describe(_ url: URL) -> String? {
        var info = stat()
        guard stat(url.path, &info) == 0 else { return nil }
        return "\(url.path)|\(info.st_dev)|\(info.st_ino)|\(info.st_size)|"
            + "\(info.st_mtimespec.tv_sec).\(info.st_mtimespec.tv_nsec)|\(info.st_ctimespec.tv_sec).\(info.st_ctimespec.tv_nsec)"
    }
}

/// Remembers one verified driver for as long as every file the verdict depends on is unchanged.
/// Concurrent lookups share a single verification.
final class CuaDiscoveryCache: @unchecked Sendable {
    static let shared = CuaDiscoveryCache()

    private let lock = NSLock()
    private var entry: (key: [String], configuration: CuaDriverConfiguration)?

    func resolve(key: [String], compute: () -> CuaDriverConfiguration?) -> CuaDriverConfiguration? {
        lock.lock()
        defer { lock.unlock() }
        if let entry, entry.key == key { return entry.configuration }
        entry = nil
        guard let configuration = compute() else { return nil }
        entry = (key, configuration)
        return configuration
    }

    func reset() {
        lock.lock()
        entry = nil
        lock.unlock()
    }
}

struct CuaDriverConfiguration: Sendable {
    let executableURL: URL
    var capabilityManifestURL: URL
    let hostBundleID: String

    private static let driverRequirement = "identifier \"cua-driver\" and anchor apple generic and certificate leaf[subject.OU] = \"YCK386LBJ7\""

    static func warmAccessibility(of processID: pid_t? = nil) {
        guard let app = processID.flatMap(NSRunningApplication.init(processIdentifier:)) ?? NSWorkspace.shared.frontmostApplication,
              app.processIdentifier != ProcessInfo.processInfo.processIdentifier else { return }
        let pid = app.processIdentifier
        Task.detached(priority: .utility) {
            let element = AXUIElementCreateApplication(pid)
            AXUIElementSetAttributeValue(element, "AXManualAccessibility" as CFString, kCFBooleanTrue)
        }
    }

    static func discoverWithInstalledApps() -> CuaDriverConfiguration? {
        PerfMark.mark("cua.discover.begin")
        defer { PerfMark.mark("cua.discover.end") }
        guard var configuration = discover(cache: .shared) else { return nil }
        if let supportDirectory = AppController.supportDirectory,
           let generated = CuaCapabilityManifest.materialize(
               into: supportDirectory.appendingPathComponent("CuaDriver", isDirectory: true),
               hostBundleID: configuration.hostBundleID
           ) {
            configuration.capabilityManifestURL = generated
        }
        return configuration
    }

    static func discover(
        environment _: [String: String] = [:],
        fileManager: FileManager = .default,
        bundle: Bundle = .main,
        identityVerifier: (URL) -> Bool = { verifyIdentity(at: $0) },
        codeIdentityReader: (URL) -> ScreenCodeIdentity? = { ScreenCodeIdentity.read(at: $0) },
        cache: CuaDiscoveryCache? = nil
    ) -> CuaDriverConfiguration? {
        guard let cache else {
            return discoverUncached(
                fileManager: fileManager, bundle: bundle,
                identityVerifier: identityVerifier, codeIdentityReader: codeIdentityReader
            )
        }
        let driver = bundle.url(forResource: "cua-driver", withExtension: nil, subdirectory: "CuaDriver/bin")
        let manifest = bundle.url(forResource: "capabilities", withExtension: "yaml", subdirectory: "CuaDriver")
        let hostSignature = bundle.bundleURL.appendingPathComponent("Contents/_CodeSignature/CodeResources")
        let inputs = [driver, manifest, bundle.executableURL, hostSignature].map {
            $0.map { $0.resolvingSymlinksInPath().standardizedFileURL }
        }
        let described = inputs.map { $0.flatMap(CuaFileSignature.describe) }
        guard described[0] != nil, described[1] != nil, described[2] != nil else {
            return discoverUncached(
                fileManager: fileManager, bundle: bundle,
                identityVerifier: identityVerifier, codeIdentityReader: codeIdentityReader
            )
        }
        let key = described.map { $0 ?? "-" } + [bundle.bundleURL.path, bundle.bundleIdentifier ?? ""]
        return cache.resolve(key: key) {
            discoverUncached(
                fileManager: fileManager, bundle: bundle,
                identityVerifier: identityVerifier, codeIdentityReader: codeIdentityReader
            )
        }
    }

    private static func discoverUncached(
        fileManager: FileManager,
        bundle: Bundle,
        identityVerifier: (URL) -> Bool,
        codeIdentityReader: (URL) -> ScreenCodeIdentity?
    ) -> CuaDriverConfiguration? {
        let bundledURL = bundle.url(forResource: "cua-driver", withExtension: nil, subdirectory: "CuaDriver/bin")
        guard let manifestURL = bundle.url(
            forResource: "capabilities",
            withExtension: "yaml",
            subdirectory: "CuaDriver"
        ) else {
            return nil
        }

        let hostBundleURL = bundle.bundleURL.resolvingSymlinksInPath().standardizedFileURL
        let capabilityManifestURL = manifestURL.resolvingSymlinksInPath().standardizedFileURL
        guard ScreenCodeIdentity.isBundled(capabilityManifestURL, inside: hostBundleURL),
              fileManager.isReadableFile(atPath: capabilityManifestURL.path) else {
            return nil
        }
        let hostBundleID = bundle.bundleIdentifier ?? "dev.perry.Perry"

        return bundledConfiguration(
            bundledURL,
            hostBundleURL: hostBundleURL,
            hostBundleID: hostBundleID,
            capabilityManifestURL: capabilityManifestURL,
            fileManager: fileManager,
            identityVerifier: identityVerifier,
            codeIdentityReader: codeIdentityReader
        )
    }

    private static func verifyIdentity(at url: URL) -> Bool {
        var staticCode: SecStaticCode?
        guard SecStaticCodeCreateWithPath(url as CFURL, SecCSFlags(), &staticCode) == errSecSuccess,
              let staticCode else {
            return false
        }
        var requirement: SecRequirement?
        guard SecRequirementCreateWithString(driverRequirement as CFString, SecCSFlags(), &requirement) == errSecSuccess,
              let requirement else {
            return false
        }
        return SecStaticCodeCheckValidity(staticCode, SecCSFlags(), requirement) == errSecSuccess
    }

    static func bundledDriverIsAllowed(
        driverURL: URL,
        hostBundleURL: URL,
        upstreamIdentityVerified: Bool,
        hostIdentity: ScreenCodeIdentity?,
        driverIdentity: ScreenCodeIdentity?
    ) -> Bool {
        guard ScreenCodeIdentity.isBundled(driverURL, inside: hostBundleURL) else { return false }
        if upstreamIdentityVerified {
            return true
        }
        guard case let .appleDeveloperID(_, hostTeam) = hostIdentity,
              case let .appleDeveloperID(identifier, driverTeam) = driverIdentity,
              !hostTeam.isEmpty,
              identifier == "cua-driver",
              !driverTeam.isEmpty,
              driverTeam == hostTeam else {
            return false
        }
        return true
    }

    private static func bundledConfiguration(
        _ bundledURL: URL?,
        hostBundleURL: URL,
        hostBundleID: String,
        capabilityManifestURL: URL,
        fileManager: FileManager,
        identityVerifier: (URL) -> Bool,
        codeIdentityReader: (URL) -> ScreenCodeIdentity?
    ) -> CuaDriverConfiguration? {
        guard let bundledURL else { return nil }
        let executableURL = bundledURL.resolvingSymlinksInPath().standardizedFileURL
        guard fileManager.isExecutableFile(atPath: executableURL.path),
              ScreenCodeIdentity.isBundled(executableURL, inside: hostBundleURL) else {
            return nil
        }
        let upstreamIdentityVerified = identityVerifier(executableURL)
        let hostIdentity = upstreamIdentityVerified ? nil : codeIdentityReader(hostBundleURL)
        let driverIdentity = upstreamIdentityVerified ? nil : codeIdentityReader(executableURL)
        guard bundledDriverIsAllowed(
            driverURL: executableURL,
            hostBundleURL: hostBundleURL,
            upstreamIdentityVerified: upstreamIdentityVerified,
            hostIdentity: hostIdentity,
            driverIdentity: driverIdentity
        ) else {
            return nil
        }
        return CuaDriverConfiguration(
            executableURL: executableURL,
            capabilityManifestURL: capabilityManifestURL,
            hostBundleID: hostBundleID
        )
    }
}
