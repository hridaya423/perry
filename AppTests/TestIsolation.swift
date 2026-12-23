import Foundation
import ObjectiveC
import XCTest

/// Test classes run in parallel processes that share one app defaults domain, so each process gets its own.
@objc(PerryTestIsolation)
final class PerryTestIsolation: NSObject {
    private nonisolated(unsafe) static var defaults: UserDefaults?

    override init() {
        super.init()
        guard Self.defaults == nil else { return }
        let suite = "dev.perry.tests.worker\(Self.claimSlot())"
        let isolated = UserDefaults(suiteName: suite)!
        isolated.removePersistentDomain(forName: suite)
        Self.defaults = isolated
        let replacement: @convention(block) (AnyObject) -> UserDefaults = { _ in Self.defaults! }
        let method = class_getClassMethod(UserDefaults.self, NSSelectorFromString("standardUserDefaults"))!
        method_setImplementation(method, imp_implementationWithBlock(replacement))
    }

    /// A slot is held until the process exits, so the domains are reused from run to run instead of piling up.
    private static func claimSlot() -> Int {
        for slot in 0..<64 {
            let lock = open("/tmp/perry-test-slot-\(slot).lock", O_CREAT | O_RDWR, 0o644)
            if lock >= 0, flock(lock, LOCK_EX | LOCK_NB) == 0 { return slot }
            if lock >= 0 { close(lock) }
        }
        return Int(ProcessInfo.processInfo.processIdentifier)
    }
}
