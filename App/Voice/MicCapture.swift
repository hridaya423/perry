import Accelerate
import AudioToolbox
import AVFoundation
import os

struct MicReusePolicy: Equatable {
    var deviceID: AudioDeviceID?
    var defaultInputID: AudioDeviceID?
    var format: AVAudioFormat
    var preparedAt: TimeInterval

    func isReusable(
        for deviceID: AudioDeviceID?, defaultInputID: AudioDeviceID?, format: AVAudioFormat, now: TimeInterval,
        maximumAge: TimeInterval = MicCapture.reuseWindow
    ) -> Bool {
        self.deviceID == deviceID && self.defaultInputID == defaultInputID && self.format == format
            && now - preparedAt <= maximumAge
    }
}

/// An engine whose input route is already configured. It is invalidated by any configuration change.
final class PreparedRoute: @unchecked Sendable {
    let engine: AVAudioEngine
    let policy: MicReusePolicy
    private let valid = OSAllocatedUnfairLock(initialState: true)
    private var observer: NSObjectProtocol?

    init(engine: AVAudioEngine, policy: MicReusePolicy) {
        self.engine = engine
        self.policy = policy
        observer = NotificationCenter.default.addObserver(
            forName: .AVAudioEngineConfigurationChange, object: engine, queue: nil
        ) { [weak self] _ in self?.invalidate() }
    }

    deinit {
        if let observer { NotificationCenter.default.removeObserver(observer) }
    }

    var isValid: Bool { valid.withLock { $0 } }

    func invalidate() { valid.withLock { $0 = false } }
}

/// One stopped engine kept for the next capture, so back-to-back turns skip route setup. It holds no tap and is not running.
enum IdleRouteSlot {
    private static let slot = OSAllocatedUnfairLock<PreparedRoute?>(initialState: nil)

    static func deposit(_ route: PreparedRoute) {
        guard route.isValid else { return }
        let replaced = slot.withLock { current -> PreparedRoute? in
            defer { current = route }
            return current
        }
        replaced?.engine.stop()
        DispatchQueue.global(qos: .utility).asyncAfter(deadline: .now() + MicCapture.reuseWindow) {
            slot.withLock { current in
                if current === route { current = nil }
            }
        }
    }

    static func take(deviceID: AudioDeviceID?, defaultInputID: AudioDeviceID?, now: TimeInterval) -> PreparedRoute? {
        let candidate = slot.withLock { current -> PreparedRoute? in
            defer { current = nil }
            return current
        }
        guard let candidate, candidate.isValid else { return nil }
        let live = candidate.engine.inputNode.outputFormat(forBus: 0)
        return candidate.policy.isReusable(for: deviceID, defaultInputID: defaultInputID, format: live, now: now) ? candidate : nil
    }
}

final class MicCapture: @unchecked Sendable {
    static let reuseWindow: TimeInterval = 20
    static let defaultTapFrames: AVAudioFrameCount = 1024
    static let speechTapFrames: AVAudioFrameCount = {
#if DEBUG
        if let raw = ProcessInfo.processInfo.environment["PERRY_MIC_TAP_FRAMES"], let frames = AVAudioFrameCount(raw), frames >= 128 {
            return frames
        }
#endif
        return 192
    }()

    private struct CallbackStats {
        private(set) var count = 0
        private(set) var minimumFrames = Int.max
        private(set) var maximumFrames = 0
        private(set) var totalFrames = 0
        private(set) var firstBufferNS: UInt64?

        mutating func note(_ frames: Int) {
            if frames > 0, firstBufferNS == nil { firstBufferNS = DispatchTime.now().uptimeNanoseconds }
            count += 1
            totalFrames += frames
            minimumFrames = min(minimumFrames, frames)
            maximumFrames = max(maximumFrames, frames)
        }

        var summary: String {
            count == 0 ? "none" : "n\(count).min\(minimumFrames).max\(maximumFrames).mean\(totalFrames / count)"
        }
    }

    private let lock = NSRecursiveLock()
    private var route: PreparedRoute?
    private var tapInstalled = false
    private var stats = OSAllocatedUnfairLock(initialState: CallbackStats())
    private let running = OSAllocatedUnfairLock(initialState: false)

    var isRunning: Bool { running.withLock { $0 } }
    private(set) var lastCallbackSummary = "none"
    private(set) var firstBufferNS: UInt64?

    var inputLatency: TimeInterval {
        guard isRunning else { return 0 }
        lock.lock()
        defer { lock.unlock() }
        return route?.engine.inputNode.presentationLatency ?? 0
    }

    /// Readies the engine and route without capturing. Throws what `start` would throw, so a refused route fails early.
    @discardableResult
    func prepare(deviceID: AudioDeviceID?) throws -> AVAudioFormat {
        lock.lock()
        defer { lock.unlock() }
        let prepared = try prepareLocked(deviceID: deviceID)
        if !isRunning { scheduleRelease(of: prepared) }
        return prepared.policy.format
    }

    /// Moves route preparation off the caller. A Bluetooth route is left alone because opening it can switch the headset profile.
    func prepareInBackground(deviceID: AudioDeviceID?) {
        guard !isRunning, AVCaptureDevice.authorizationStatus(for: .audio) == .authorized else { return }
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            guard let self, !self.isRunning else { return }
            let chosen = deviceID ?? MicrophoneDeviceSelector.insteadOfHeadset()
            if let route = chosen ?? MicrophoneDeviceSelector.defaultInputDeviceID(), MicrophoneDeviceSelector.isBluetooth(route) { return }
            if (try? self.prepare(deviceID: chosen)) != nil { PerfMark.mark("mic.route_ready") }
        }
    }

    func start(deviceID: AudioDeviceID?, frames: AVAudioFrameCount = MicCapture.defaultTapFrames, onBuffer: @escaping AVAudioNodeTapBlock) throws {
        lock.lock()
        defer { lock.unlock() }
        stopLocked()
        let prepared = try prepareLocked(deviceID: deviceID)
        firstBufferNS = nil
        stats = OSAllocatedUnfairLock(initialState: CallbackStats())
        let stats = stats
        let input = prepared.engine.inputNode
        let capture: AVAudioNodeTapBlock = { buffer, time in
            stats.withLock { $0.note(Int(buffer.frameLength)) }
            onBuffer(buffer, time)
        }
        guard Self.installTap(on: input, format: prepared.policy.format, frames: frames, block: capture) ||
                (frames != Self.defaultTapFrames && Self.installTap(on: input, format: prepared.policy.format, block: capture)) else {
            discardLocked()
            throw DictationController.DictationError.deviceUnavailable
        }
        tapInstalled = true
        do {
            try prepared.engine.start()
        } catch {
            discardLocked()
            throw error
        }
        running.withLock { $0 = true }
    }

    func stop() {
        lock.lock()
        defer { lock.unlock() }
        stopLocked()
    }

    private func prepareLocked(deviceID: AudioDeviceID?) throws -> PreparedRoute {
        guard AVCaptureDevice.authorizationStatus(for: .audio) == .authorized else {
            throw DictationController.DictationError.permissionDenied
        }
        let deviceID = deviceID ?? MicrophoneDeviceSelector.insteadOfHeadset()
        let defaultInput = MicrophoneDeviceSelector.defaultInputDeviceID()
        let now = ProcessInfo.processInfo.systemUptime
        if let route, !tapInstalled {
            let live = route.engine.inputNode.outputFormat(forBus: 0)
            if route.isValid, route.policy.isReusable(for: deviceID, defaultInputID: defaultInput, format: live, now: now) {
                return route
            }
            discardLocked()
        }
        if route == nil, let reused = IdleRouteSlot.take(deviceID: deviceID, defaultInputID: defaultInput, now: now) {
            route = reused
            PerfMark.mark("mic.route_reused")
            return reused
        }
        PerfMark.mark("mic.route_cold")
        let engine = AVAudioEngine()
        let input = engine.inputNode
        if let deviceID, !MicrophoneDeviceSelector.select(on: input, deviceID: deviceID) {
            throw DictationController.DictationError.deviceUnavailable
        }
        let format = input.outputFormat(forBus: 0)
        guard format.sampleRate > 0, format.channelCount > 0 else {
            throw DictationController.DictationError.unavailable
        }
        engine.prepare()
        let prepared = PreparedRoute(
            engine: engine,
            policy: MicReusePolicy(deviceID: deviceID, defaultInputID: defaultInput, format: format, preparedAt: now)
        )
        route = prepared
        return prepared
    }

    private func stopLocked() {
        guard let route, tapInstalled || isRunning else { return }
        route.engine.stop()
        if tapInstalled {
            route.engine.inputNode.removeTap(onBus: 0)
            tapInstalled = false
        }
        running.withLock { $0 = false }
        let stats = self.stats.withLock { $0 }
        firstBufferNS = stats.firstBufferNS
        lastCallbackSummary = stats.summary
        if stats.count > 0 { PerfMark.markDynamic("mic.callbacks.\(lastCallbackSummary)") }
        self.route = nil
        IdleRouteSlot.deposit(route)
    }

    private func discardLocked() {
        if let route {
            if tapInstalled { route.engine.inputNode.removeTap(onBus: 0) }
            route.engine.stop()
            route.invalidate()
        }
        tapInstalled = false
        running.withLock { $0 = false }
        route = nil
    }

    /// A route prepared but never started goes back to the idle slot after a short while instead of being held.
    private func scheduleRelease(of prepared: PreparedRoute) {
        DispatchQueue.global(qos: .utility).asyncAfter(deadline: .now() + 2) { [weak self] in
            guard let self else { return }
            self.lock.lock()
            defer { self.lock.unlock() }
            guard self.route === prepared, !self.tapInstalled, !self.isRunning else { return }
            self.route = nil
            IdleRouteSlot.deposit(prepared)
        }
    }

    nonisolated static func installTap(on input: AVAudioNode, format: AVAudioFormat?, frames: AVAudioFrameCount = MicCapture.defaultTapFrames, block: @escaping AVAudioNodeTapBlock) -> Bool {
        PerryCatchException { input.installTap(onBus: 0, bufferSize: frames, format: format, block: block) } == nil
    }

    static func rms(_ buffer: AVAudioPCMBuffer) -> Double {
        if let samples = buffer.int16ChannelData?[0], buffer.frameLength > 0 {
            let floats = vDSP.integerToFloatingPoint(UnsafeBufferPointer(start: samples, count: Int(buffer.frameLength)), floatingPointType: Float.self)
            return Double(vDSP.rootMeanSquare(floats)) / 32_768
        }
        guard let samples = buffer.floatChannelData?[0], buffer.frameLength > 0 else { return 0 }
        var value: Float = 0
        vDSP_rmsqv(samples, 1, &value, vDSP_Length(buffer.frameLength))
        return Double(value)
    }

    static func copy(_ buffer: AVAudioPCMBuffer) -> AVAudioPCMBuffer? {
        guard let copy = AVAudioPCMBuffer(pcmFormat: buffer.format, frameCapacity: buffer.frameLength) else { return nil }
        copy.frameLength = buffer.frameLength
        let channelCount = Int(buffer.format.channelCount)
        let frameCount = Int(buffer.frameLength)
        if let source = buffer.floatChannelData, let destination = copy.floatChannelData {
            let byteCount = frameCount * MemoryLayout<Float>.size
            for channel in 0..<channelCount {
                memcpy(destination[channel], source[channel], byteCount)
            }
            return copy
        }
        if let source = buffer.int16ChannelData, let destination = copy.int16ChannelData {
            let byteCount = frameCount * MemoryLayout<Int16>.size
            for channel in 0..<channelCount {
                memcpy(destination[channel], source[channel], byteCount)
            }
            return copy
        }
        return nil
    }
}
