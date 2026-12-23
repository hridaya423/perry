import Foundation
import ObjectiveC
import XCTest
@testable import Perry

/// Test classes run in parallel processes that share one app defaults domain, so each process gets its own.
/// Which classes share a process changes from run to run, so no test may see another's leftovers either.
@objc(PerryTestIsolation)
final class PerryTestIsolation: NSObject, XCTestObservation {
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
        XCTestObservationCenter.shared.addTestObserver(self)
    }

    func testCaseWillStart(_ testCase: XCTestCase) {
        MainActor.assumeIsolated {
            for entry in NotchPresentation.shared.entries { NotchPresentation.shared.remove(entry.id) }
        }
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
