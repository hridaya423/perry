import XCTest
@testable import Perry

final class PlanMemoryTests: XCTestCase {
    private let app = "com.apple.FontBook"
    private let menlo: [OnePlan.Step] = [.press("View as Grid"), .press("Search"), .type("Menlo")]

    private func folder() throws -> URL {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("plan-memory-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        addTeardownBlock { try? FileManager.default.removeItem(at: folder) }
        return folder
    }

    private func learned(_ goal: String, _ steps: [OnePlan.Step], say: String? = nil) -> PlanMemory {
        let memory = PlanMemory(directory: nil)
        memory.learn(goal, app: app, steps: steps, say: say, screen: 1)
        return memory
    }

    func testTheSameRequestInOtherWordsForNumbersCapitalsAndCourtesy() {
        let memory = learned("Turn on dark mode for twenty minutes", [.press("Dark")], say: "Dark mode is on.")
        let found = memory.find("please turn on dark mode for 20 minutes.", app: app, screen: 2)
        XCTAssertEqual(found?.plan.steps, [.press("Dark")])
        XCTAssertEqual(found?.plan.say, "Dark mode is on.")
        XCTAssertNil(memory.find("turn on dark mode for 30 minutes", app: app, screen: 2))
        XCTAssertNil(memory.find("turn on dark mode for 20 minutes", app: "com.apple.Safari", screen: 2), "another app has other buttons")
    }

    func testOneSearchTeachesEverySearch() {
        let memory = learned("Switch to the grid and search for Menlo", menlo, say: "Switched to the grid and searched for Menlo.")
        let found = memory.find("switch to the grid and search for Gill Sans", app: app, screen: 2)?.plan
        XCTAssertEqual(found?.steps, [.press("View as Grid"), .press("Search"), .type("Gill Sans")])
        XCTAssertEqual(found?.say, "Switched to the grid and searched for Gill Sans.")
        for other in ["switch to the grid and search for cats then open mail", "switch to the grid and search for it", "switch to the list and search for Menlo", "search for Menlo",
                      "switch to the grid and search for"] {
            XCTAssertNil(memory.find(other, app: app, screen: 2), other)
        }
    }

    func testNothingTheUserSaidOrTypedIsWritten() throws {
        let folder = try folder(), memory = PlanMemory(directory: folder)
        memory.learn("Switch to the grid and search for Aunt Rosalind", app: app, steps: [.press("View as Grid"), .press("Search"), .type("Aunt Rosalind")],
                     say: "Found Rosalind in the grid.", screen: 1)
        let file = try XCTUnwrap(memory.file)
        memory.write(to: file)
        let bytes = try Data(contentsOf: file)
        for word in ["Rosalind", "rosalind", "Aunt", "aunt", "switch", "Switch", app] {
            XCTAssertNil(bytes.range(of: Data(word.utf8)), word)
            XCTAssertNil(bytes.range(of: try XCTUnwrap(word.data(using: .utf16BigEndian))), word)
        }
        XCTAssertEqual(try FileManager.default.attributesOfItem(atPath: file.path)[.posixPermissions] as? Int, 0o600)
        XCTAssertNotNil(PlanMemory(directory: folder).find("switch to the grid and search for Menlo", app: app, screen: 2), "a new start still knows it")
    }

    func testWhatIsNeverLearned() {
        for (goal, steps) in [
            ("open the trash", [OnePlan.Step.press("Empty Trash")]),
            ("put my name in", [.press("Name"), .type("something never said")]),
            ("Menlo", [.type("Menlo")]),
            ("type Menlo into Menlo", [.press("Search"), .type("Menlo")]),
            ("fill in A and B", [.press("One"), .type("A"), .press("Two"), .type("B")]),
            ("do nothing", []),
        ] { XCTAssertEqual(learned(goal, steps).count, 0, goal) }
    }

    /// Asking again while nothing has moved means the first try was wrong, so the model decides again. If it agrees, that is settled.
    func testSayingItAgainAsksAgain() {
        let memory = learned("show it as a grid", [.press("View as Sample")])
        XCTAssertNil(memory.find("show it as a grid", app: app, screen: 1))
        XCTAssertNotNil(memory.find("show it as a grid", app: app, screen: 2), "the user has done something since")
        memory.learn("show it as a grid", app: app, steps: [.press("View as Grid")], say: nil, screen: 3)
        XCTAssertEqual(memory.count, 1)
        XCTAssertNil(memory.find("show it as a grid", app: app, screen: 3))
        memory.learn("show it as a grid", app: app, steps: [.press("View as Grid")], say: nil, screen: 3)
        XCTAssertEqual(memory.find("show it as a grid", app: app, screen: 3)?.plan.steps, [.press("View as Grid")])
    }

    func testForgetting() throws {
        let folder = try folder(), memory = PlanMemory(directory: folder), file = try XCTUnwrap(memory.file)
        memory.learn("Switch to the grid and search for Menlo", app: app, steps: menlo, say: nil, screen: 1)
        memory.learn("show it as a grid", app: app, steps: [.press("View as Grid")], say: nil, screen: 1)
        memory.write(to: file)
        let key = try XCTUnwrap(memory.find("show it as a grid", app: app, screen: 2)).key
        memory.forget(key)
        XCTAssertNil(memory.find("show it as a grid", app: app, screen: 2))
        XCTAssertEqual(memory.count, 1)
        try memory.forgetEverything()
        XCTAssertEqual(memory.count, 0)
        XCTAssertNil(memory.find("switch to the grid and search for Menlo", app: app, screen: 2))
        XCTAssertFalse(FileManager.default.fileExists(atPath: file.path))
        XCTAssertEqual(PlanMemory(directory: folder).count, 0)
    }

    func testRequestsMadeOnceNeverPushOutTheOnesInUse() {
        let memory = PlanMemory(directory: nil)
        for _ in 0..<2 { memory.learn("show it as a grid", app: app, steps: [.press("View as Grid")], say: nil, screen: 1) }
        for index in 0..<500 { memory.learn("open page \(index)", app: app, steps: [.press("Page")], say: nil, screen: index) }
        XCTAssertEqual(memory.count, PlanMemory.trialLimit + 1)
        XCTAssertNotNil(memory.find("show it as a grid", app: app, screen: 2))
        XCTAssertNotNil(memory.find("open page 499", app: app, screen: -1), "the newest are the ones on trial")
        XCTAssertNil(memory.find("open page 1", app: app, screen: -1))
    }

    func testWhatIsNotUsedAgainExpires() throws {
        let folder = try folder(), memory = PlanMemory(directory: folder)
        memory.learn("open page 1", app: app, steps: [.press("Page")], say: nil, screen: 1)
        for _ in 0..<10 { memory.learn("show it as a grid", app: app, steps: [.press("View as Grid")], say: nil, screen: 1) }
        memory.flush()
        func count(after days: Double) -> Int { PlanMemory(directory: folder, now: .now.addingTimeInterval(days * 86_400)).count }
        XCTAssertEqual([13, 15, 89, 91].map(count(after:)), [2, 1, 1, 0])
    }

    func testLearningWritesOnceForMany() throws {
        let folder = try folder(), memory = PlanMemory(directory: folder), file = try XCTUnwrap(memory.file)
        for index in 0..<20 { memory.learn("open page \(index)", app: app, steps: [.press("Page")], say: nil, screen: index) }
        XCTAssertFalse(FileManager.default.fileExists(atPath: file.path))
        memory.flush()
        XCTAssertEqual(PlanMemory(directory: folder).count, 20)
        try FileManager.default.removeItem(at: file)
        memory.flush()
        XCTAssertFalse(FileManager.default.fileExists(atPath: file.path), "nothing new to write")
    }

    func testAFullMemoryStaysSmallAndQuick() throws {
        let folder = try folder(), memory = PlanMemory(directory: folder), clock = ContinuousClock()
        for index in 0..<(PlanMemory.limit + 50) * 2 {
            memory.learn("switch page \(index / 2) to the grid and search for Menlo", app: app, steps: menlo, say: "Switched to the grid and searched for Menlo.", screen: index)
        }
        XCTAssertEqual(memory.count, PlanMemory.limit - PlanMemory.trialLimit)
        var hits = 0
        let finding = clock.measure {
            for index in 0..<1000 where memory.find("switch page \(400 + index % 40) to the grid and search for Gill Sans", app: app, screen: -1) != nil { hits += 1 }
        }
        XCTAssertEqual(hits, 1000)
        let file = try XCTUnwrap(memory.file)
        let writing = clock.measure { memory.write(to: file) }
        let size = try XCTUnwrap(FileManager.default.attributesOfItem(atPath: file.path)[.size] as? Int)
        var again: PlanMemory?
        let loading = clock.measure { again = PlanMemory(directory: folder) }
        XCTAssertEqual(again?.count, memory.count)
        memory.learn("show it as a grid", app: app, steps: [.press("View as Grid")], say: nil, screen: 1)
        XCTAssertNotNil(memory.find("show it as a grid", app: app, screen: 2), "a full memory still learns")
        print("PLANMEMORY find \(finding / 1000) write \(writing) load \(loading) file \(size) bytes")
        XCTAssertLessThan(finding / 1000, .milliseconds(1))
        XCTAssertLessThan(size, 200_000)
    }
}
