import Foundation
import XCTest
import PerryBrain
@testable import Perry

private final class FakeCalendarSource: CalendarEventSource, @unchecked Sendable {
    private let lock = NSLock()
    private var current: CalendarAccessState
    private let grants: Bool
    private var window: (Date, Date)?
    let events: [CalendarEventSummary]

    init(state: CalendarAccessState, grants: Bool = true, events: [CalendarEventSummary] = []) {
        current = state
        self.grants = grants
        self.events = events
    }

    var state: CalendarAccessState { lock.withLock { current } }

    func requestAccess() async throws -> Bool {
        lock.withLock { current = grants ? .granted : .denied }
        return grants
    }

    func events(from start: Date, to end: Date) -> [CalendarEventSummary] {
        lock.withLock { window = (start, end) }
        return events
    }
}

@MainActor
final class SystemCalendarTests: XCTestCase {
    private let now = Date(timeIntervalSince1970: 1_792_972_800)
    private var utc: TimeZone { TimeZone(identifier: "UTC")! }

    func testUpcomingRefusesWithoutAccess() {
        let calendar = SystemCalendar(source: FakeCalendarSource(state: .notAsked))

        XCTAssertThrowsError(try calendar.upcoming(days: 7, now: now, timeZone: utc)) { error in
            XCTAssertEqual(error as? SystemCalendarError, .accessNotGranted)
        }
    }

    func testBackendOffersCalendarAsAReadOnlyService() async throws {
        let calendar = SystemCalendar(source: FakeCalendarSource(state: .granted))
        let backend = AppIntegrationBackend(
            client: RemoteIntegrationClient(transport: { _ in throw URLError(.cancelled) }),
            oauth: OAuthCoordinator(credentialStore: OAuthCredentialStore(backend: EmptyBackend())),
            permissionStore: RemoteIntegrationPermissionStore(suiteName: "dev.perry.tests.calendar.\(UUID().uuidString)"),
            calendar: calendar
        )

        let services = try await backend.services()
        let service = try XCTUnwrap(services.first { $0.id == "apple-calendar" })

        XCTAssertTrue(service.connected)
        XCTAssertFalse(service.writeEnabled)
        XCTAssertEqual(service.operations, [IntegrationOperation(name: "upcoming", description: "Read upcoming events", isWrite: false)])
    }
}

private final class EmptyBackend: OAuthCredentialStoreBackend, @unchecked Sendable {
    func readCredential(account: String) throws -> String? { nil }
    func save(_ secret: String, account: String) throws {}
    func deleteCredential(account: String) throws {}
}
