@testable import Perry
import Foundation

final class FlakyCredentialBackend: KeyDeleting, @unchecked Sendable {
    struct Refused: Error {}

    private let lock = NSLock()
    private var values: [String: String] = [:]
    private var refusesDeletes = false

    var accounts: [String] { lock.withLock { values.keys.sorted() } }

    func refuse(deletes: Bool = false) {
        lock.withLock { refusesDeletes = deletes }
    }

    func save(_ secret: String, account: String) {
        lock.withLock { values[account] = secret }
    }

    func deleteChecked(account: String) throws {
        try lock.withLock {
            if refusesDeletes { throw Refused() }
            values[account] = nil
        }
    }
}
