import Foundation
import os

/// One partial transcript is parsed many times over, and each parse asks the same things. The answers are kept only while
/// that partial is handled, so an app installed, renamed or removed is seen by the next one.
enum OnePartial {
    enum Key: Hashable {
        case apps
        case appName(URL)
        case opens(String)
        case drawing(String)
        case firstApp(String)
        case steps(String)
    }

    private final class Memo: Sendable {
        /// `nil` once the partial is over. A task started while handling it still holds this.
        let answers = OSAllocatedUnfairLock<[Key: any Sendable]?>(initialState: [:])
    }

    @TaskLocal private static var memo: Memo?

    static func reading<T>(_ work: () throws -> T) rethrows -> T {
        if memo?.answers.withLock({ $0 != nil }) == true { return try work() }
        let memo = Memo()
        defer { memo.answers.withLock { $0 = nil } }
        return try $memo.withValue(memo, operation: work)
    }

    static func answer<T: Sendable>(_ key: Key, _ find: () -> T) -> T {
        if let stored = memo?.answers.withLock({ $0?[key] }), let known = stored as? T { return known }
        let found = find()
        memo?.answers.withLock { $0?[key] = found }
        return found
    }
}
