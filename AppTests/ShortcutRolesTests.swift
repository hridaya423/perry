import AppKit
import Carbon.HIToolbox
import PerryCore
import XCTest
@testable import Perry

@MainActor
final class ShortcutRolesTests: XCTestCase {
    private func preserveDefaults() {
        let keys = [
            PerryPreferences.$legacyPttShortcut.key, PerryPreferences.$legacyWakeShortcut.key,
            PerryPreferences.$storedDictateGesture.key, PerryPreferences.$storedWakeGesture.key,
            PerryPreferences.$typeGesture.key,
        ]
        restoreDefaultsAfterTest(keys)
    }

    func testDictateMigratesEachLegacyValueOnFirstRead() {
        preserveDefaults()
        let table: [(String, Gesture)] = [
            ("functionHold", .hold([.function])),
            ("optionCommandSpace", .chord([.option, .command], keyCode: 49)),
            ("capsLockDoubleTap", .doubleTap([.capsLock])),
            ("controlOptionCommandHold", .hold([.control, .option, .command])),
        ]
        for (legacy, expected) in table {
            UserDefaults.standard.removeObject(forKey: PerryPreferences.$storedDictateGesture.key)
            PerryPreferences.legacyPttShortcut = legacy
            XCTAssertEqual(PerryPreferences.dictateGesture, expected, legacy)
            XCTAssertEqual(PerryPreferences.storedDictateGesture, expected.rawValue, legacy)
            XCTAssertNil(PerryPreferences.legacyPttShortcut, legacy)
            XCTAssertEqual(PerryPreferences.dictateGesture, expected, legacy)
        }
    }

    func testWakeMigratesEachLegacyValueOnFirstRead() {
        preserveDefaults()
        let table: [(String, Gesture)] = [
            ("optionCommandP", .chord([.option, .command], keyCode: 35)),
            ("optionCommandO", .chord([.option, .command], keyCode: 31)),
            ("controlCommandP", .chord([.control, .command], keyCode: 35)),
            ("controlCommandO", .chord([.control, .command], keyCode: 31)),
        ]
        for (legacy, expected) in table {
            UserDefaults.standard.removeObject(forKey: PerryPreferences.$storedWakeGesture.key)
            PerryPreferences.legacyWakeShortcut = legacy
            XCTAssertEqual(PerryPreferences.wakeGesture, expected, legacy)
            XCTAssertEqual(PerryPreferences.storedWakeGesture, expected.rawValue, legacy)
            XCTAssertNil(PerryPreferences.legacyWakeShortcut, legacy)
        }
    }

    private func captures(_ gestures: [ShortcutRole: Gesture], hotkeys: [SymbolicHotkey] = []) -> [ShortcutRole: ShortcutCapture] {
        Dictionary(uniqueKeysWithValues: ShortcutRole.allCases.map { ($0, $0.capture(gestures: gestures, hotkeys: hotkeys)) })
    }

    func testEveryRoleConflictsWithTheOtherThreeButNotWithItself() {
        let gestures: [ShortcutRole: Gesture] = [
            .talk: .hold([.control, .option]),
            .type: .doubleTap([.control]),
            .dictate: .hold([.function]),
            .wake: .chord([.option, .command], keyCode: 35),
        ]
        let names: [ShortcutRole: String] = [
            .talk: "Talk to Perry", .type: "Type to Perry",
            .dictate: "Dictate anywhere", .wake: "Open Perry",
        ]
        for role in ShortcutRole.allCases {
            for other in ShortcutRole.allCases {
                var capture = captures(gestures)[role]!
                capture.choose(gestures[other]!)
                if other == role {
                    XCTAssertEqual(capture.state, .captured(gestures[other]!), "\(role) re-picking its own gesture")
                } else {
                    XCTAssertEqual(capture.state, .conflict(gestures[other]!, owner: names[other]!), "\(role) picking \(other)’s gesture")
                }
            }
        }
    }
}

@MainActor
final class DictateAndTypeDetectionTests: XCTestCase {
    private final class Log {
        var presses = 0
        var releases = 0
    }

    private func makeController(_ gesture: Gesture) -> (PushToTalkController, Log) {
        let log = Log()
        return (PushToTalkController(gesture: gesture, onPress: { log.presses += 1 }, onRelease: { log.releases += 1 }), log)
    }

    private func key(_ controller: PushToTalkController, code: Int64, flags: CGEventFlags, down: Bool, at timestamp: TimeInterval = 1) {
        controller.handle(keyCode: code, timestamp: timestamp, flags: flags, isKeyDown: down, isKeyUp: !down, tapDisabled: false)
    }

    private func flags(_ flags: CGEventFlags, on controller: PushToTalkController, at timestamp: TimeInterval = 1) {
        controller.handle(keyCode: 0, timestamp: timestamp, flags: flags, isKeyDown: false, isKeyUp: false, tapDisabled: false)
    }

    func testASavedHoldIgnoresAnySupersetOfItsModifiers() async throws {
        let (controller, log) = makeController(.hold([.control, .shift]))
        flags([.maskControl, .maskShift, .maskCommand], on: controller)
        flags([.maskControl, .maskShift, .maskSecondaryFn], on: controller, at: 1.1)
        flags([.maskControl], on: controller, at: 1.2)
        try await Task.sleep(nanoseconds: 300_000_000)
        XCTAssertEqual(log.presses, 0)
        flags([], on: controller, at: 1.5)
        flags([.maskControl, .maskShift], on: controller, at: 2)
        try await Task.sleep(nanoseconds: 300_000_000)
        XCTAssertEqual(log.presses, 1)
        flags([.maskControl, .maskShift, .maskCommand], on: controller, at: 2.5)
        XCTAssertEqual(log.releases, 1)
    }

    func testCapsLockToggleEventsWithoutKeyUpStillDoubleTap() {
        let (controller, log) = makeController(.doubleTap([.capsLock]))
        controller.capsLockToggled(at: 1.0, flags: .maskAlphaShift)
        XCTAssertEqual(log.presses, 0)
        controller.capsLockToggled(at: 1.2, flags: [])
        XCTAssertEqual(log.presses, 1)
        controller.capsLockToggled(at: 3.0, flags: .maskAlphaShift)
        XCTAssertEqual(log.releases, 1)
    }
}
