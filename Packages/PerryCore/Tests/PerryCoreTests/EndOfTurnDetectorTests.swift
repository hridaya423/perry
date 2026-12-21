import Foundation
import XCTest
@testable import PerryCore

final class EndOfTurnDetectorTests: XCTestCase {
    struct Fixture: Decodable {
        struct Transcript: Decodable {
            let t: Double
            let text: String
            let lastWordEnd: Double
        }
        let name: String
        let frames: [[Double]]
        let transcripts: [Transcript]
        let speechEnd: Double?
    }

    struct Outcome {
        let fixture: Fixture
        let event: EndOfTurnDetector.Event?
        let at: Double
        var latency: Double? { fixture.speechEnd.map { at - $0 } }
        var cutOff: Bool { (latency ?? 0) < 0 }
    }

    static func fixtures() throws -> [Fixture] {
        let directory = try XCTUnwrap(Bundle.module.url(forResource: "Fixtures/turns", withExtension: nil))
        return try FileManager.default.contentsOfDirectory(at: directory, includingPropertiesForKeys: nil)
            .filter { $0.pathExtension == "json" }
            .sorted { $0.lastPathComponent < $1.lastPathComponent }
            .map { try JSONDecoder().decode(Fixture.self, from: Data(contentsOf: $0)) }
    }

    static func replay(_ fixture: Fixture) -> Outcome {
        var detector = EndOfTurnDetector(startedAt: 0)
        var transcripts = fixture.transcripts[...]
        for frame in fixture.frames {
            let t = frame[0]
            while let next = transcripts.first, next.t <= t {
                transcripts = transcripts.dropFirst()
                _ = detector.transcript(at: next.t, text: next.text, lastWordEnd: next.lastWordEnd)
            }
            switch detector.frame(at: t, rms: frame[1]) {
            case let event? where event.isTerminal: return Outcome(fixture: fixture, event: event, at: t)
            default: continue
            }
        }
        return Outcome(fixture: fixture, event: nil, at: fixture.frames.last?[0] ?? 0)
    }

    func testEveryFixtureEndsTheWayItShould() throws {
        let outcomes = try Self.fixtures().map(Self.replay)
        XCTAssertEqual(outcomes.count, 14)
        for outcome in outcomes {
            if outcome.fixture.speechEnd == nil {
                XCTAssertEqual(outcome.event, .abort(.noSpeech), outcome.fixture.name)
                XCTAssertEqual(outcome.at, 8, accuracy: 0.03, outcome.fixture.name)
            } else {
                XCTAssertEqual(outcome.event, .commit(.silence), outcome.fixture.name)
                XCTAssertFalse(outcome.cutOff, "\(outcome.fixture.name) committed \(-(outcome.latency ?? 0)) s before the speech ended")
            }
        }
    }

    func testSpeechFromTheFirstFrameIsNotCutOff() throws {
        for fixture in try Self.fixtures() where fixture.speechEnd != nil {
            let quiet = fixture.frames[0][1]
            let onset = try XCTUnwrap(fixture.frames.firstIndex { $0[1] > quiet * 4 }, fixture.name)
            let shift = fixture.frames[onset][0] - 0.02
            let trimmed = Fixture(
                name: fixture.name,
                frames: fixture.frames[onset...].map { [$0[0] - shift, $0[1]] },
                transcripts: fixture.transcripts.map { .init(t: $0.t - shift, text: $0.text, lastWordEnd: $0.lastWordEnd - shift) },
                speechEnd: fixture.speechEnd.map { $0 - shift }
            )
            let outcome = Self.replay(trimmed)
            XCTAssertEqual(outcome.event, .commit(.silence), fixture.name)
            XCTAssertFalse(outcome.cutOff, "\(fixture.name) committed \(-(outcome.latency ?? 0)) s before the speech ended")
        }
    }

    func testAKnownNoiseFloorLetsSpeechStartOnTheFirstFrame() {
        var detector = EndOfTurnDetector(startedAt: 0, noiseFloor: 0.001)
        var events: [EndOfTurnDetector.Event] = []
        for index in 1...10 {
            if let event = detector.frame(at: Double(index) * 0.02, rms: 0.06) { events.append(event) }
        }
        XCTAssertEqual(events, [.speechStarted])
        for index in 11...60 {
            if let event = detector.frame(at: Double(index) * 0.02, rms: 0.06), event.isTerminal { events.append(event) }
        }
        XCTAssertEqual(events, [.speechStarted])
    }

    func testShortQuestionCommitsWithin900msOfTheLastWord() throws {
        let fixture = try XCTUnwrap(Self.fixtures().first { $0.name == "short-question" })
        let latency = try XCTUnwrap(Self.replay(fixture).latency)
        XCTAssertLessThan(latency, 0.9)
    }

    func testCutOffRateAndMedianLatencyMeetTheTargets() throws {
        let spoken = try Self.fixtures().map(Self.replay).filter { $0.fixture.speechEnd != nil }
        let cutOffRate = Double(spoken.filter(\.cutOff).count) / Double(spoken.count)
        let latencies = spoken.compactMap(\.latency).sorted()
        let median = latencies[latencies.count / 2]
        print("endofturn cutoff=\(cutOffRate) median=\(median) latencies=\(spoken.map { "\($0.fixture.name):\(String(format: "%.2f", $0.latency ?? -1))" })")
        XCTAssertLessThan(cutOffRate, 0.05)
        XCTAssertLessThan(median, 0.9)
    }

    func testTrailingCuesWaitLongerThanClearEnds() {
        var detector = EndOfTurnDetector(startedAt: 0)
        _ = detector.transcript(at: 1, text: "Draft a reply and", lastWordEnd: 0.9)
        XCTAssertEqual(detector.requiredSilence, 1.2)
        _ = detector.transcript(at: 2, text: "Draft a reply and keep it short.", lastWordEnd: 1.9)
        XCTAssertEqual(detector.requiredSilence, 0.5)
        _ = detector.transcript(at: 3, text: "Stop reading.", lastWordEnd: 2.9)
        XCTAssertEqual(detector.requiredSilence, 0.7)
        _ = detector.transcript(at: 4, text: "Stop reading. Remind me to", lastWordEnd: 3.9)
        XCTAssertEqual(detector.requiredSilence, 1.2)
        _ = detector.transcript(at: 5, text: "Stop reading. Remind me to call Maya", lastWordEnd: 4.9)
        XCTAssertEqual(detector.requiredSilence, 1.0)
    }

    private struct Clock {
        var detector = EndOfTurnDetector(startedAt: 0, noiseFloor: 0.001)
        var t = 0.0
        var events: [EndOfTurnDetector.Event] = []

        mutating func voice(frames: Int) {
            for _ in 0..<frames { step(rms: 0.06) }
        }

        mutating func quiet(frames: Int) {
            for _ in 0..<frames where !detector.finished { step(rms: 0.0004) }
        }

        mutating func step(rms: Double) {
            t += 0.02
            if let event = detector.frame(at: t, rms: rms), !event.isSilenceTick { events.append(event) }
        }

        mutating func say(_ text: String) {
            if let event = detector.transcript(at: t, text: text, lastWordEnd: t) { events.append(event) }
        }
    }

    func testAClearEndGoesPendingBeforeItCommits() {
        var clock = Clock()
        clock.voice(frames: 20)
        clock.say("Open my calendar please.")
        let spoke = clock.t
        clock.quiet(frames: 60)
        XCTAssertEqual(clock.events.count, 3)
        XCTAssertEqual(clock.events[0], .speechStarted)
        guard case .pending(let since) = clock.events[1] else { return XCTFail("expected pending, got \(clock.events[1])") }
        XCTAssertEqual(since, spoke, accuracy: 0.001)
        XCTAssertEqual(clock.events[2], .commit(.silence))
        XCTAssertEqual(clock.t - spoke, 0.5, accuracy: 0.03)
    }

    func testPendingStartsBeforeTheCommitDeadline() throws {
        var clock = Clock()
        clock.voice(frames: 20)
        clock.say("What time is it in Tokyo?")
        let spoke = clock.t
        var pendingAt: Double?
        while !clock.detector.finished, clock.t - spoke < 2 {
            let before = clock.events.count
            clock.step(rms: 0.0004)
            if pendingAt == nil, clock.events.count > before, case .pending? = clock.events.last { pendingAt = clock.t - spoke }
        }
        let lead = try XCTUnwrap(pendingAt)
        XCTAssertGreaterThanOrEqual(lead, 0.25)
        XCTAssertLessThan(lead, clock.detector.requiredSilence - 0.1)
    }

    func testUnfinishedSyntaxNeverGoesPending() {
        for text in ["Open my calendar and", "Remind me to", "Draft a reply,", "Send it to Maya if", "Open the file\u{2026}"] {
            var clock = Clock()
            clock.voice(frames: 20)
            clock.say(text)
            XCTAssertTrue(clock.detector.isUnfinished, text)
            clock.quiet(frames: 100)
            XCTAssertEqual(clock.events.filter { if case .pending = $0 { true } else { false } }.count, 0, text)
            XCTAssertEqual(clock.events.last, .commit(.silence), text)
        }
    }

    func testVoiceAfterPendingResumesAndPendingCanReturn() {
        var clock = Clock()
        clock.voice(frames: 20)
        clock.say("Turn on do not disturb.")
        clock.quiet(frames: 18)
        XCTAssertTrue(clock.detector.isPending)
        clock.voice(frames: 5)
        XCTAssertFalse(clock.detector.isPending)
        XCTAssertEqual(clock.events.map(\.kindForTest), ["started", "pending", "resumed"])
        clock.quiet(frames: 30)
        XCTAssertTrue(clock.detector.isPending)
        XCTAssertEqual(clock.events.map(\.kindForTest), ["started", "pending", "resumed", "pending"])
    }

    func testNewWordsWhilePendingResumeAndNeverCommitEarly() {
        var clock = Clock()
        clock.voice(frames: 20)
        clock.say("Open my calendar please.")
        clock.quiet(frames: 18)
        XCTAssertTrue(clock.detector.isPending)
        clock.say("Open my calendar please. And add lunch")
        XCTAssertFalse(clock.detector.isPending)
        XCTAssertEqual(clock.events.last, .resumed)
        XCTAssertFalse(clock.detector.finished)
    }

    func testAnUnchangedTranscriptDoesNotCancelPending() {
        var clock = Clock()
        clock.voice(frames: 20)
        clock.say("Open my calendar please.")
        clock.quiet(frames: 18)
        clock.say("Open my calendar please.")
        XCTAssertTrue(clock.detector.isPending)
    }

    func testAPunctuatedSentenceEndingInAContinuationWordIsAClearEnd() {
        var detector = EndOfTurnDetector(startedAt: 0)
        _ = detector.transcript(at: 1, text: "Who am I?", lastWordEnd: 0.9)
        XCTAssertFalse(detector.isUnfinished)
        XCTAssertEqual(detector.requiredSilence, 0.7)
        _ = detector.transcript(at: 2, text: "Tell me about the plan that", lastWordEnd: 1.9)
        XCTAssertTrue(detector.isUnfinished)
        XCTAssertEqual(detector.requiredSilence, 1.2)
    }

    func testTurnCapCommits() {
        var detector = EndOfTurnDetector(startedAt: 0)
        var event: EndOfTurnDetector.Event?
        var t = 0.0
        while event == nil || event == .speechStarted {
            t += 0.02
            event = detector.frame(at: t, rms: t < 0.1 ? 0.0004 : 0.05)
        }
        XCTAssertEqual(event, .commit(.turnCap))
        XCTAssertEqual(t, 60, accuracy: 0.03)
    }
}

private extension EndOfTurnDetector.Event {
    var isSilenceTick: Bool {
        if case .silence = self { true } else { false }
    }

    var kindForTest: String {
        switch self {
        case .speechStarted: "started"
        case .silence: "silence"
        case .pending: "pending"
        case .resumed: "resumed"
        case .commit: "commit"
        case .abort: "abort"
        }
    }

    var isTerminal: Bool {
        switch self {
        case .commit, .abort: true
        case .speechStarted, .silence, .pending, .resumed: false
        }
    }
}
