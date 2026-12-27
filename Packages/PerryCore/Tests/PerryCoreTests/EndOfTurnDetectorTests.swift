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

    func testCutOffRateAndMedianLatencyMeetTheTargets() throws {
        let spoken = try Self.fixtures().map(Self.replay).filter { $0.fixture.speechEnd != nil }
        let cutOffRate = Double(spoken.filter(\.cutOff).count) / Double(spoken.count)
        let latencies = spoken.compactMap(\.latency).sorted()
        let median = latencies[latencies.count / 2]
        print("endofturn cutoff=\(cutOffRate) median=\(median) latencies=\(spoken.map { "\($0.fixture.name):\(String(format: "%.2f", $0.latency ?? -1))" })")
        XCTAssertLessThan(cutOffRate, 0.05)
        XCTAssertLessThan(median, 0.9)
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

    /// A microphone starts with digital silence, and a fan or music may start later. Neither is the user still talking.
    func testNoiseIsNotTakenForSpeechThatNeverEnds() {
        for (name, opening, room) in [("silent start", 0.0, 0.004), ("fan starts", 0.0004, 0.012)] {
            var detector = EndOfTurnDetector(startedAt: 0), t = 0.0, committedAt: Double?
            func level(_ t: Double) -> Double {
                if t < 0.3 { return opening }
                return (2..<5).contains(t) && t.truncatingRemainder(dividingBy: 0.5) < 0.4 ? 0.08 : room
            }
            while t < 12, committedAt == nil {
                t += 0.02
                if abs(t - 2.5) < 0.01 { _ = detector.transcript(at: t, text: "Go to my browser", lastWordEnd: 0) }
                if abs(t - 4) < 0.01 { _ = detector.transcript(at: t, text: "Go to my browser and then", lastWordEnd: 0) }
                if abs(t - 5.1) < 0.01 { _ = detector.transcript(at: t, text: "Go to my browser and then go to my Gmail.", lastWordEnd: 0) }
                if case .commit = detector.frame(at: t, rms: level(t)) { committedAt = t }
            }
            XCTAssertGreaterThan(committedAt ?? 0, 5, name)
            XCTAssertLessThan(committedAt ?? 99, 6.5, name)
        }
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
}

private extension EndOfTurnDetector.Event {
    var isSilenceTick: Bool {
        if case .silence = self { true } else { false }
    }

    var isTerminal: Bool {
        switch self {
        case .commit, .abort: true
        case .speechStarted, .silence, .pending, .resumed: false
        }
    }
}
