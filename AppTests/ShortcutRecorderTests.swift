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
}
