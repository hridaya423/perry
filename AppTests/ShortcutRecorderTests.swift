import AppKit
import PerryCore
import SwiftUI
import XCTest
@testable import Perry

@MainActor
final class ShortcutRecorderTests: XCTestCase {
    private func recording(allowsChords: Bool = true) -> ShortcutCapture {
        var capture = ShortcutCapture(saved: .defaultTalk, defaultGesture: .defaultTalk)
        capture.allowsChords = allowsChords
        capture.perryOwners = [.init(gesture: .hold([.function]), name: "Dictate anywhere")]
        capture.systemHotkeys = [SymbolicHotkey(keyCode: 49, modifiers: 0x40000)]
        capture.begin()
        return capture
    }

    func testModifiersHeldAndReleasedBecomeAHoldOfEveryKeyThatWasDown() {
        var capture = recording()
        capture.flagsChanged([.control])
        capture.flagsChanged([.control, .shift])
        capture.flagsChanged([.shift])
        capture.flagsChanged([])
        XCTAssertEqual(capture.state, .captured(.hold([.control, .shift])))
        XCTAssertEqual(capture.saved, .hold([.control, .shift]))
    }

    func testAModifierAndAKeyBecomeAChord() {
        var capture = recording()
        capture.flagsChanged([.option, .command])
        capture.keyDown(2, modifiers: [.option, .command])
        XCTAssertEqual(capture.state, .captured(.chord([.option, .command], keyCode: 2)))
    }

    func testABareKeyIsIgnoredAndHoldsNeedOneToThreeModifiers() {
        var capture = recording()
        capture.keyDown(2, modifiers: [])
        XCTAssertEqual(capture.state, .recording)
        capture.flagsChanged([.control, .option, .command, .shift])
        capture.flagsChanged([])
        XCTAssertEqual(capture.state, .recording)
        capture.flagsChanged([.option, .rightOption])
        capture.flagsChanged([])
        XCTAssertEqual(capture.state, .captured(.hold([.option, .rightOption])))
    }

    func testEscapeCancelsAndDeleteResetsToTheDefault() {
        var capture = recording()
        capture.keyDown(53, modifiers: [])
        XCTAssertEqual(capture.state, .idle)
        XCTAssertEqual(capture.saved, .defaultTalk)
        var reset = ShortcutCapture(saved: .hold([.function]), defaultGesture: .defaultTalk)
        reset.begin()
        reset.keyDown(51, modifiers: [])
        XCTAssertEqual(reset.saved, .defaultTalk)
    }

    func testSpotlightAndFullScreenAreRefusedByName() {
        var capture = recording()
        capture.keyDown(49, modifiers: [.command])
        XCTAssertEqual(capture.state, .rejected(.chord([.command], keyCode: 49), owner: "Spotlight"))
        capture.begin()
        capture.keyDown(3, modifiers: [.command, .control])
        XCTAssertEqual(capture.state, .rejected(.chord([.command, .control], keyCode: 3), owner: "macOS full screen"))
        XCTAssertEqual(capture.saved, .defaultTalk)
    }

    func testCommandLetterChordsAreRefusedBecauseTheFrontAppStillReceiveThem() {
        var capture = recording()
        capture.keyDown(12, modifiers: [.command])
        XCTAssertEqual(
            capture.state,
            .refused(
                .chord([.command], keyCode: 12),
                reason: "⌘Q is already a shortcut in most apps and in macOS. Pick one with Control or Option."
            )
        )
        capture.begin()
        capture.keyDown(13, modifiers: [.command, .shift])
        XCTAssertEqual(
            capture.state,
            .refused(
                .chord([.command, .shift], keyCode: 13),
                reason: "⇧⌘W is already a shortcut in most apps and in macOS. Pick one with Control or Option."
            )
        )
        capture.begin()
        capture.keyDown(18, modifiers: [.command])
        guard case .refused = capture.state else { return XCTFail("Command and a digit was accepted") }
        XCTAssertEqual(capture.saved, .defaultTalk)
    }

    func testCommandChordsWithControlOrOptionStayAllowed() {
        var capture = recording()
        capture.keyDown(12, modifiers: [.option, .command])
        XCTAssertEqual(capture.state, .captured(.chord([.option, .command], keyCode: 12)))
    }

    func testConflictsCheckPerryThenMacOSThenKnownAppsAndCanBeOverridden() {
        var capture = recording()
        capture.flagsChanged([.function])
        capture.flagsChanged([])
        XCTAssertEqual(capture.state, .conflict(.hold([.function]), owner: "Dictate anywhere"))
        XCTAssertEqual(capture.saved, .defaultTalk)
        capture.useAnyway()
        XCTAssertEqual(capture.saved, .hold([.function]))

        capture.begin()
        capture.keyDown(49, modifiers: [.control])
        XCTAssertEqual(capture.state, .conflict(.chord([.control], keyCode: 49), owner: "a macOS keyboard shortcut"))
        capture.pickAnother()
        capture.keyDown(49, modifiers: [.option])
        XCTAssertEqual(capture.state, .conflict(.chord([.option], keyCode: 49), owner: "Raycast and Alfred"))
    }

    func testTheTalkRecorderOnlyTakesHolds() {
        var capture = recording(allowsChords: false)
        capture.keyDown(2, modifiers: [.option, .command])
        XCTAssertEqual(capture.state, .recording)
    }

}
