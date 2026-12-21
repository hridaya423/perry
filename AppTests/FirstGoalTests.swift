import AppKit
import PerryBrain
import SwiftUI
import XCTest
@testable import Perry

@MainActor
final class FirstGoalTests: XCTestCase {
    private let apps = ["Figma", "Xcode", "Visual Studio Code", "Notes"]

    func testAGoalNamingAnInstalledAppRoutesToGuide() {
        XCTAssertEqual(FirstGoal.route("Figma auto layout", installedApps: apps), .guide(app: "Figma"))
        XCTAssertEqual(FirstGoal.route("debugging in visual studio code", installedApps: apps), .guide(app: "Visual Studio Code"))
        XCTAssertEqual(FirstGoal.route("configurations", installedApps: ["Configurator"]), .ask, "a word inside another word is not an app")
    }

    func testATopicRoutesToAskAndAThingToMakeRoutesToDo() {
        XCTAssertEqual(FirstGoal.route("Spanish", installedApps: apps), .ask)
        XCTAssertEqual(FirstGoal.route("how options work", installedApps: apps), .ask)
        XCTAssertEqual(FirstGoal.route("Write a pitch for my startup", installedApps: apps), .make)
        XCTAssertEqual(FirstGoal.route("make a budget spreadsheet", installedApps: apps), .make)
    }

    func testOnlyScreenTasksNeedScreenRecording() {
        XCTAssertTrue(FirstGoal.guide(app: "Figma").needsScreen)
        XCTAssertTrue(FirstGoal.make.needsScreen)
        XCTAssertFalse(FirstGoal.ask.needsScreen)
    }

    func testASavedGoalIsSentInTheUsersOwnTerms() {
        XCTAssertEqual(FirstGoal.request(saved: "Spanish", route: .ask), "I want to learn Spanish.")
        XCTAssertEqual(FirstGoal.request(saved: "Make a budget spreadsheet", route: .make), "Make a budget spreadsheet")
    }

    func testStartingTheFirstTaskFinishesWithTheNotchOpen() throws {
        let name = "perry.firstgoal.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        var finishes: [Bool] = []
        var effects = OnboardingDirector.Effects()
        effects.finish = { finishes.append($0) }
        let director = OnboardingDirector(effects: effects, defaults: defaults)
        director.start()
        director.beginFirstTask()
        XCTAssertEqual(director.beat, .hello, "only the last beat starts a task")
        while director.beat != .firstGoal { director.skip() }
        director.beginFirstTask()
        XCTAssertNil(director.beat)
        XCTAssertEqual(finishes, [true])
        XCTAssertNil(defaults.string(forKey: "perry.onboarding.beat"))
    }

    func testARelaunchResumesAtFirstGoalWithTheGoalIntact() throws {
        let name = "perry.firstgoal.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? FileManager.default.removeItem(at: directory) }
        try MemoryFiles(directory: directory).setProfileField("Learning goal", "Figma auto layout")
        let before = OnboardingDirector(defaults: defaults)
        before.start()
        while before.beat != .firstGoal { before.skip() }
        before.stop()
        let after = OnboardingDirector(defaults: defaults)
        after.start()
        XCTAssertEqual(after.beat, .firstGoal)
        XCTAssertEqual(FirstGoal.savedGoal(in: MemoryFiles(directory: directory)), "Figma auto layout")
    }

}
