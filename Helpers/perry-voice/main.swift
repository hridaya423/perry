import Accelerate
import FluidAudio
import Foundation

struct Request: Decodable {
    let text: String
    let voice: String?
    let speed: Float?
}

let arguments = CommandLine.arguments
let directory = arguments.firstIndex(of: "--models").flatMap { arguments.indices.contains($0 + 1) ? URL(fileURLWithPath: arguments[$0 + 1]) : nil }
let preloadVoice = arguments.firstIndex(of: "--voice").flatMap { arguments.indices.contains($0 + 1) ? arguments[$0 + 1] : nil } ?? "af_heart"
let output = FileHandle.standardOutput

func send(_ header: [String: Any], payload: Data = Data()) {
    var packet = (try? JSONSerialization.data(withJSONObject: header)) ?? Data("{}".utf8)
    packet.append(0x0A)
    if !payload.isEmpty { packet.append(payload) }
    output.write(packet)
}

func encodeInt16PCM(_ samples: [Float]) -> Data {
    let count = samples.count
    guard count > 0 else { return Data() }
    var pcm = Data(count: count * MemoryLayout<Int16>.size)
    #if _endian(little)
    var scaled = [Float](repeating: 0, count: count)
    var lower: Float = -1
    var upper: Float = 1
    var gain: Float = 32_767
    samples.withUnsafeBufferPointer { src in
        scaled.withUnsafeMutableBufferPointer { dst in
            vDSP_vclip(src.baseAddress!, 1, &lower, &upper, dst.baseAddress!, 1, vDSP_Length(count))
            vDSP_vsmul(dst.baseAddress!, 1, &gain, dst.baseAddress!, 1, vDSP_Length(count))
        }
    }
    pcm.withUnsafeMutableBytes { raw in
        let out = raw.bindMemory(to: Int16.self)
        scaled.withUnsafeBufferPointer { src in
            vDSP_vfix16(src.baseAddress!, 1, out.baseAddress!, 1, vDSP_Length(count))
        }
    }
    #else
    pcm.withUnsafeMutableBytes { buffer in
        for (index, sample) in samples.enumerated() {
            let value = Int16(max(-1, min(1, sample)) * 32_767).littleEndian
            buffer.storeBytes(of: value, toByteOffset: index * MemoryLayout<Int16>.size, as: Int16.self)
        }
    }
    #endif
    return pcm
}

/// Drops the silence Kokoro puts around speech. Only samples quieter than -60 dBFS are removed.
func trimSilence(_ samples: [Float], rate: Int, text: String) -> [Float] {
    let audible: (Float) -> Bool = { abs($0) > 0.001 }
    guard let first = samples.firstIndex(where: audible), let last = samples.lastIndex(where: audible) else { return samples }
    let closing = text.unicodeScalars.reversed().first {
        !($0.properties.isWhitespace || $0.properties.isQuotationMark || $0.properties.generalCategory == .closePunctuation)
    }
    let endsSentence = closing.map { $0.properties.isSentenceTerminal || $0 == "…" } ?? false
    let start = max(0, first - rate * 30 / 1_000)
    let end = min(samples.count, last + 1 + rate * (endsSentence ? 250 : 60) / 1_000)
    return Array(samples[start..<end])
}

func makeStore() -> KokoroAneModelStore {
    if #available(macOS 15, *), !arguments.contains("--legacy") {
        return KokoroAneModelStore(directory: directory, version: .v3)
    }
    return KokoroAneModelStore(directory: directory)
}

let store = makeStore()
let manager = KokoroAneManager(modelStore: store)
let semaphore = DispatchSemaphore(value: 0)

func elapsedMilliseconds(since start: ContinuousClock.Instant) -> Int {
    let parts = (ContinuousClock.now - start).components
    return Int(parts.seconds * 1_000 + parts.attoseconds / 1_000_000_000_000_000)
}

Task {
    do {
        let clock = ContinuousClock()
        let launch = clock.now
        var phases: [String: Int] = [:]
        async let models: Void = store.loadIfNeeded()
        try await manager.prepareEnglishFrontend()
        phases["pronunciation"] = elapsedMilliseconds(since: launch)
        try await models
        phases["weights"] = elapsedMilliseconds(since: launch)
        try await manager.initialize(preloadVoices: [preloadVoice])
        phases["initialize"] = elapsedMilliseconds(since: launch)
        if arguments.contains("--warm") && !arguments.contains("--install") {
            _ = try await manager.synthesizeDetailed(text: "Hi.", voice: preloadVoice)
            phases["first_inference"] = elapsedMilliseconds(since: launch)
        }
        send(["ready": true, "phases": phases])
    } catch {
        send(["error": "\(error)"])
        exit(1)
    }
    if arguments.contains("--install") { exit(0) }
    while let line = readLine(strippingNewline: true) {
        guard let request = try? JSONDecoder().decode(Request.self, from: Data(line.utf8)) else {
            send(["error": "bad request"])
            continue
        }
        do {
            let result = try await manager.synthesizeDetailed(text: request.text, voice: request.voice, speed: request.speed ?? 1)
            let pcm = encodeInt16PCM(trimSilence(result.samples, rate: result.sampleRate, text: request.text))
            send(["bytes": pcm.count, "rate": result.sampleRate], payload: pcm)
        } catch {
            send(["error": "\(error)", "bytes": 0])
        }
    }
    semaphore.signal()
}
semaphore.wait()
