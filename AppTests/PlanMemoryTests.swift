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
}
