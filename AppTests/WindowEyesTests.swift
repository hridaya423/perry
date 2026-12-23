import AppKit
import CoreGraphics
import PerryBrain
import PerryOverlay
import XCTest
@testable import Perry

final class WindowEyesTests: XCTestCase {
    private func word(_ text: String, x: CGFloat, width: CGFloat = 40, y: CGFloat = 10) -> WindowEyes.SeenText {
        .init(text: text, box: CGRect(x: x, y: y, width: width, height: 14))
    }

    private struct Scripted: ModelProvider {
        let id = ProviderID(rawValue: "scripted"), displayName = "Scripted", capabilities: ModelCapabilities = [.streaming]
        let answers: @Sendable (_ prompt: String) -> (String, Duration)
        func warm() async {}
        func stream(_ request: ModelRequest) -> AsyncThrowingStream<ModelEvent, Error> {
            guard case .user(let parts) = request.messages.first, case .text(let prompt) = parts.last else { return .init { $0.finish() } }
            let (text, wait) = answers(prompt)
            return AsyncThrowingStream { continuation in
                Task {
                    try? await Task.sleep(for: wait)
                    continuation.yield(.textDelta(text))
                    continuation.finish()
                }
            }
        }
    }

    private let size = CGSize(width: 1000, height: 1000)

    private func blank() throws -> CGImage {
        let context = try XCTUnwrap(CGContext(data: nil, width: 1000, height: 1000, bitsPerComponent: 8, bytesPerRow: 0,
                                              space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue))
        return try XCTUnwrap(context.makeImage())
    }

    private func page(_ lines: [(String, CGFloat)], bold: Bool = false, size: CGFloat = 24) throws -> CGImage {
        let context = try XCTUnwrap(CGContext(data: nil, width: 2000, height: 1200, bitsPerComponent: 8, bytesPerRow: 0,
                                              space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue))
        context.setFillColor(.white)
        context.fill(CGRect(x: 0, y: 0, width: 2000, height: 1200))
        NSGraphicsContext.saveGraphicsState()
        defer { NSGraphicsContext.restoreGraphicsState() }
        NSGraphicsContext.current = NSGraphicsContext(cgContext: context, flipped: false)
        for (text, y) in lines {
            (text as NSString).draw(at: CGPoint(x: 300, y: 1200 - y), withAttributes: [.font: bold ? NSFont.boldSystemFont(ofSize: size) : .systemFont(ofSize: size), .foregroundColor: NSColor.black])
        }
        return try XCTUnwrap(context.makeImage())
    }

    func testPerryReadsItsOwnTypingOffThePage() throws {
        let empty = try page([]), wanted = WindowEyes.Writing.lines("Village Hall Summer Fete")
        XCTAssertTrue(WindowEyes.Writing.isNew(wanted, from: empty, to: try page([("village hall summer fete", 200)])))
        XCTAssertTrue(WindowEyes.Writing.isNew(wanted, from: empty, to: try page([("Village Hall", 200), ("Summer Fete", 240)], bold: true)), "wrapped")
        XCTAssertFalse(WindowEyes.Writing.isNew(wanted, from: empty, to: try page([("Village Hall", 200)])), "only some of it")
        XCTAssertFalse(WindowEyes.Writing.isNew(wanted, from: empty, to: empty))
        let once = try page([("Village Hall Summer Fete", 200)])
        XCTAssertFalse(WindowEyes.Writing.isNew(wanted, from: once, to: try page([("Village Hall Summer Fete", 200), ("Page 1", 900)])), "it was there before")
        XCTAssertTrue(WindowEyes.Writing.isNew(wanted, from: once, to: try page([("Village Hall Summer Fete", 200), ("Village Hall Summer Fete", 300)])))
        XCTAssertEqual(WindowEyes.Writing.lines("eggs\noat milk"), ["eggs", "oatmilk"])
        XCTAssertTrue(WindowEyes.Writing.holds("villagehallsummerfete", in: "bodyvillaghallsummerfeteformat"), "a letter missed")
        XCTAssertFalse(WindowEyes.Writing.holds("villagehallsummerfete", in: "bodyvillagehallsummerformat"), "a word missed")
        XCTAssertFalse(WindowEyes.Writing.holds("eggs", in: "eggz"), "too short to guess")
        for size in [11.0, 13] {
            XCTAssertTrue(WindowEyes.Writing.isNew(wanted, from: empty, to: try page([("Village Hall Summer Fete", 200)], size: size)), "small print")
        }
        XCTAssertEqual(WindowEyes.Writing.lines("12\n30\n8"), ["12308"], "one right after the other")
        XCTAssertEqual(WindowEyes.Writing.lines("5\n8"), [], "too short to be sure of")
        XCTAssertTrue(NamedStepsTool.namesPlace("stick the numbers down the first column"))
        XCTAssertFalse(NamedStepsTool.namesPlace("write Shopping for Saturday and make it bold"))
    }

    private func find(strict: String, point: String, closeUp: String) async throws -> WindowEyes.Found? {
        let image = try blank()
        return await WindowEyes.find("the memory tab", in: image, size: size, provider: Scripted { prompt in
            prompt.contains("zoomed-in") ? (closeUp, .milliseconds(10)) : prompt.hasPrefix("You are clicking") ? (strict, .milliseconds(5)) : (point, .milliseconds(20))
        })
    }

    func testToolbarLabelsReadAsOneLineAreSeparated() {
        XCTAssertEqual(WindowEyes.split(["CPU", "Memory", "Energy"], into: [24, 50, 44]), ["CPU", "Memory", "Energy"])
        XCTAssertEqual(WindowEyes.split(["CPU", "Memory", "Used", "Energy"], into: [24, 84, 44]), ["CPU", "Memory Used", "Energy"])
        XCTAssertEqual(WindowEyes.split(["Memory", "Used"], into: [90]), ["Memory Used"])
        XCTAssertEqual(WindowEyes.split(["Memory"], into: []), ["Memory"])
    }

    func testABlankGapWiderThanASpaceSplitsInk() {
        var grey = [UInt8](repeating: 255, count: 100 * 10)
        for x in Array(5..<20) + Array(23..<40) + Array(60..<80) { grey[5 * 100 + x] = 0 }
        let runs = WindowEyes.Ink(width: 100, height: 10, grey: grey).runs(in: CGRect(x: 0, y: 0, width: 100, height: 10))
        XCTAssertEqual(runs.map(\.start), [5, 60])
        XCTAssertEqual(runs.map(\.length), [35, 20])
    }

    func testTextMustMatchOnceAndBeHarmless() {
        XCTAssertEqual(WindowEyes.named("go to the memory tab", in: [word("CPU", x: 0), word("Memory", x: 90)])?.text, "Memory")
        XCTAssertNil(WindowEyes.named("go to the memory tab", in: [word("Memory", x: 0), word("Memory", x: 90)]))
        XCTAssertNil(WindowEyes.named("go to the memory tab", in: [word("Memory Used", x: 0)]))
        XCTAssertNil(WindowEyes.named("click delete", in: [word("Delete", x: 0)]))
        XCTAssertEqual(WindowEyes.named("click ok", in: [word("OK", x: 0), word("Export finished", x: 90)])?.text, "OK")
        XCTAssertNil(WindowEyes.named("click ok", in: [word("OK", x: 0), word("This will erase the disk", x: 90)]))
    }

    func testOneMisreadLetterStillMatchesButADigitNeverDoes() {
        XCTAssertEqual(WindowEyes.named("sculpting", in: [word("Sculptina", x: 0), word("Modeling", x: 90)])?.text, "Sculptina")
        XCTAssertNil(WindowEyes.named("sculpting", in: [word("Sculptina", x: 0), word("Sculptinq", x: 90)]))
        XCTAssertNil(WindowEyes.named("column 2", in: [word("Column 1", x: 0)]))
        XCTAssertNil(WindowEyes.named("import", in: [word("Export", x: 0)]))
    }

    func testRepliesInEveryKnownFormAreUnderstood() {
        XCTAssertEqual(WindowEyes.look(#"{"x": 500, "y": 250}"#, size: size), .at(CGPoint(x: 500, y: 250)))
        XCTAssertEqual(WindowEyes.look("<\u{FF5C}point\u{FF5C}>[[16,172]]<\u{FF5C}/point\u{FF5C}>", size: size), .at(CGPoint(x: 16, y: 172)))
        XCTAssertEqual(WindowEyes.look("<\u{FF5C}box\u{FF5C}>[[100, 200, 300, 400]]<\u{FF5C}/box\u{FF5C}>", size: size), .at(CGPoint(x: 200, y: 300)))
        XCTAssertEqual(WindowEyes.look(#"{"x": 1366, "y": 250}"#, size: size), .failed)
        XCTAssertEqual(WindowEyes.look(#"{"x": null}"#, size: size), .absent)
        XCTAssertEqual(WindowEyes.look("None.", size: size), .absent)
        XCTAssertEqual(WindowEyes.look(nil, size: size), .failed)
    }

    func testTwoCloseUpsThatAgreeDecideWhereToPress() async throws {
        let found = try await find(strict: #"{"x": 500, "y": 500}"#, point: "[[510,500]]", closeUp: #"{"x": 750, "y": 500}"#)
        XCTAssertEqual(found?.point.x ?? 0, 585, accuracy: 6)
        XCTAssertEqual(found?.point.y ?? 0, 500, accuracy: 1)
    }

    func testLooksThatAgreeAreNotEnoughWithoutTheCloseUps() async throws {
        let refused = try await find(strict: #"{"x": 500, "y": 500}"#, point: "[[500,500]]", closeUp: #"{"x": null}"#)
        XCTAssertNil(refused)
    }

    func testCloseUpsInDifferentPlacesAreRefused() async throws {
        let refused = try await find(strict: "sorry", point: "[[500,500]]", closeUp: #"{"x": 500, "y": 500}"#)
        XCTAssertNil(refused, "one close-up alone")
    }

    func testTextThatNeverComesIsNotWaitedFor() async throws {
        let picture = try blank()
        let text = Task { () -> [WindowEyes.SeenText] in try? await Task.sleep(for: .seconds(8)); return [] }
        defer { text.cancel() }
        let start = ContinuousClock.now
        let found = await WindowEyes.search("Save", in: picture, text: text, size: size, provider: nil)
        XCTAssertNil(found)
        XCTAssertLessThan(start.duration(to: .now), .seconds(3))
    }

    func testCloseUpStaysInsideTheWindow() throws {
        let corner = try XCTUnwrap(WindowEyes.closeUp(try blank(), size: size, at: CGPoint(x: 5, y: 995)))
        XCTAssertEqual(corner.area, CGRect(x: 0, y: 660, width: 340, height: 340))
        let small = try XCTUnwrap(WindowEyes.closeUp(try blank(), size: CGSize(width: 200, height: 200), at: CGPoint(x: 100, y: 100)))
        XCTAssertEqual(small.area, CGRect(x: 0, y: 0, width: 200, height: 200))
    }

    func testAPointOnRiskyWordsIsRefused() {
        let text = [word("Delete account", x: 480, width: 60, y: 490)]
        XCTAssertFalse(WindowEyes.isSafe(.init(point: CGPoint(x: 500, y: 500), name: nil, how: "agreed"), in: text, size: size))
        XCTAssertFalse(WindowEyes.isSafe(.init(point: CGPoint(x: 100, y: 100), name: "Trash can", how: "agreed"), in: text, size: size))
        XCTAssertFalse(WindowEyes.isSafe(.init(point: CGPoint(x: 1000, y: 100), name: nil, how: "agreed"), in: text, size: size))
        XCTAssertTrue(WindowEyes.isSafe(.init(point: CGPoint(x: 100, y: 100), name: "Memory tab", how: "agreed"), in: text, size: size))
    }

    func testOnlyAWindowWithNothingToReadIsLookedAt() {
        let window = ScreenWindowTarget(bundleID: "a", processID: 1, windowID: 1, connectionGeneration: 0, sessionID: "", title: "",
                                        x: 0, y: 0, width: 800, height: 600, zIndex: nil, isOnScreen: true, isOnCurrentSpace: true)
        func control(_ label: String, y: CGFloat) -> VerifiedControl {
            .init(id: label, role: "AXButton", label: label, value: nil, enabled: true, frame: CGRect(x: 10, y: y, width: 40, height: 20))
        }
        let toolbar = ["Back", "Forward", "Reload", "Share"].map { control($0, y: 20) }
        XCTAssertTrue(QuickPick.describesNothing(toolbar, in: window))
        XCTAssertFalse(QuickPick.describesNothing(toolbar + ["One", "Two", "Three"].map { control($0, y: 300) }, in: window))
        XCTAssertFalse(QuickPick.isBlind(toolbar, in: window), "The toolbar's names are enough to choose from without a picture")
        XCTAssertTrue(QuickPick.isBlind(Array(toolbar.prefix(2)), in: window))
        XCTAssertTrue(QuickPick.isBlind([], in: window))
    }

    func testThePillOverARecordedWindowIsNotTheWindow() {
        func row(_ width: CGFloat, _ height: CGFloat) -> [String: Any] {
            [kCGWindowBounds as String: CGRect(x: 246, y: 34, width: width, height: height).dictionaryRepresentation]
        }
        XCTAssertTrue(EnvironmentProbe.isAdornment(row(66, 20)))
        XCTAssertFalse(EnvironmentProbe.isAdornment(row(1686, 975)))
        XCTAssertFalse(EnvironmentProbe.isAdornment(row(260, 24)))
        XCTAssertFalse(EnvironmentProbe.isAdornment([:]))
    }

    func testWhatFloatsAboveAWindowIsNotTheWindow() {
        func row(_ title: String, _ width: CGFloat = 280) -> [String: Any] {
            [kCGWindowBounds as String: CGRect(x: 74, y: 782, width: width, height: 168).dictionaryRepresentation,
             kCGWindowName as String: title, kCGWindowOwnerPID as String: pid_t(5), kCGWindowNumber as String: Int64(9)]
        }
        XCTAssertTrue(EnvironmentProbe.isAdornment(row("")) { $0 == 5 && $1 == 9 })
        XCTAssertFalse(EnvironmentProbe.isAdornment(row("")) { _, _ in false }, "an untitled dialog still counts")
        XCTAssertFalse(EnvironmentProbe.isAdornment(row("Untitled")) { _, _ in XCTFail("no need to ask the app"); return true })
        XCTAssertTrue(EnvironmentProbe.isAdornment(row("", 900)) { _, _ in true }, "TextEdit dims a whole document while it finds a word")
    }

    @MainActor func testTheTaskCursorLeavesAfterTheLastClick() async throws {
        let state = PerryCursorState(), cursor = AgentGhostCursor(overlayState: state, life: .milliseconds(300))
        cursor.track(axPoint: CGPoint(x: 10, y: 10), label: "First")
        try await Task.sleep(for: .milliseconds(200))
        cursor.track(axPoint: CGPoint(x: 20, y: 20), label: "Second")
        try await Task.sleep(for: .milliseconds(200))
        XCTAssertEqual(state.externalSecondaryCursors.map(\.caption), ["Second"])
        try await Task.sleep(for: .milliseconds(400))
        XCTAssertTrue(state.externalSecondaryCursors.isEmpty)
    }

    func testChangesAreFoundWhereTheyHappen() {
        var bytes = [UInt8](repeating: 0, count: WindowEyes.Pixels.columns * 100)
        let before = WindowEyes.Pixels(rows: 100, bytes: bytes)
        bytes[50 * WindowEyes.Pixels.columns + 120] = 200
        XCTAssertEqual(WindowEyes.Pixels(rows: 100, bytes: bytes).changes(from: before), [50 * WindowEyes.Pixels.columns + 120])
    }

    func testACommandIsSeenToWorkOnlyWhenMoreThanACursorChanges() {
        let columns = WindowEyes.Pixels.columns
        let before = WindowEyes.Pixels(rows: 300, bytes: .init(repeating: 0, count: columns * 300))
        func after(_ width: Int, _ height: Int) -> WindowEyes.Pixels {
            var bytes = before.bytes
            for row in 0..<height { for column in 0..<width { bytes[row * columns + column] = 200 } }
            return .init(rows: 300, bytes: bytes)
        }
        func isChange(_ after: WindowEyes.Pixels) -> Bool { WindowEyes.Watch.isChange(from: before, to: after, width: 960, height: 600) }
        XCTAssertFalse(isChange(before))
        XCTAssertFalse(isChange(after(1, 10)), "a blinking cursor")
        XCTAssertTrue(isChange(after(60, 8)), "a line made bold")
    }
}
