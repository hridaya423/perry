import AVFoundation
import os

/// A single spoken reply can span many clauses, requests, buffers and even a fallback voice.
@MainActor
final class SpeechTrace {
    @TaskLocal static var current: SpeechTrace?
    let id: UUID
    private var seen: Set<String> = []

    init?(_ id: UUID) {
        guard PerfMark.isRecording else { return nil }
        self.id = id
    }

    @discardableResult
    func first(_ event: String, at time: UInt64 = DispatchTime.now().uptimeNanoseconds) -> Bool {
        guard seen.insert(event).inserted else { return false }
        PerfMark.write(event, runID: id, atUptimeNS: time)
        return true
    }
}

/// Diagnostic only. The player tap is upstream of the mixer, device and speaker.
/// It retains neither the audio nor a reference to the voice controller.
final class SpeechRenderProbe: Sendable {
    private struct Request: Equatable, Sendable {
        let run: UUID
        let start: UInt64
    }
    private let pending = OSAllocatedUnfairLock<Request?>(initialState: nil)

    init?(_ player: AVAudioPlayerNode) {
        guard PerfMark.isRecording else { return nil }
        player.installTap(onBus: 0, bufferSize: 256, format: nil) { [weak self] buffer, time in
            self?.observe(buffer, time)
        }
    }

    @MainActor func arm(_ trace: SpeechTrace?) {
        guard let trace, trace.first("speech.scheduled") else { return }
        let request = Request(run: trace.id, start: DispatchTime.now().uptimeNanoseconds)
        pending.withLock { $0 = request }
    }

    func cancel() { pending.withLock { $0 = nil } }

    private func observe(_ buffer: AVAudioPCMBuffer, _ time: AVAudioTime) {
        guard let request = pending.withLock({ $0 }), time.isHostTimeValid else { return }
        let start = AVAudioTime.seconds(forHostTime: time.hostTime)
        let rate = buffer.format.sampleRate
        guard rate > 0, start.isFinite else { return }
        let skip = max(0, (Double(request.start) / 1e9 - start) * rate)
        guard skip < Double(buffer.frameLength) else { return }
        let frames = Int(skip.rounded(.up))..<Int(buffer.frameLength)
        let frame: Int?
        if let samples = buffer.floatChannelData?[0] {
            frame = frames.first { abs(samples[$0]) > 0.0001 }
        } else if let samples = buffer.int16ChannelData?[0] {
            frame = frames.first { abs(Int(samples[$0])) > 3 }
        } else { return }
        guard let frame else { return }
        let won = pending.withLock { pending in
            guard request == pending else { return false }
            pending = nil
            return true
        }
        guard won else { return }
        let stamp = UInt64((start + Double(frame) / rate) * 1e9)
        let observed = DispatchTime.now().uptimeNanoseconds
        Task.detached(priority: .utility) {
            PerfMark.display("speech.rendered", runID: request.run, presentationNS: stamp)
            PerfMark.write("speech.render_callback", runID: request.run, atUptimeNS: observed)
        }
    }
}
