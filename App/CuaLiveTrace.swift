import Foundation

enum CuaLiveTrace {
    private static let lock = NSLock()

    static let path: String? = {
        let value = ProcessInfo.processInfo.environment["PERRY_CUA_LIVE_TRACE"]
        return value?.isEmpty == false ? value : nil
    }()

    static func record(_ event: String, run: UUID, _ fields: @autoclosure () -> [String: Any] = [:]) {
        PerfMark.markDynamic("cua.live.\(event)")
        guard let path else { return }
        var row = fields()
        row["event"] = event
        row["run"] = String(run.uuidString.prefix(8))
        row["wall"] = Date().timeIntervalSince1970
        row["mono_ns"] = DispatchTime.now().uptimeNanoseconds
        guard let data = try? JSONSerialization.data(withJSONObject: row, options: [.sortedKeys]) else { return }
        lock.withLock {
            if !FileManager.default.fileExists(atPath: path) {
                FileManager.default.createFile(atPath: path, contents: nil)
            }
            guard let handle = FileHandle(forWritingAtPath: path) else { return }
            defer { try? handle.close() }
            _ = try? handle.seekToEnd()
            try? handle.write(contentsOf: data + Data([0x0A]))
        }
    }

    static func milliseconds(_ duration: Duration) -> Double {
        let parts = duration.components
        return Double(parts.seconds) * 1000 + Double(parts.attoseconds) / 1e15
    }
}

extension ScreenLiveError {
    var traceName: String {
        switch self {
        case .disabled: "disabled"
        case .unsupported: "unsupported"
        case .unavailable: "unavailable"
        case .stopped: "stopped"
        case .busy: "busy"
        case .noView: "no_view"
        case .staleView: "stale_view"
        case .windowMismatch: "window_mismatch"
        case .protectedTarget: "protected_target"
        case .invalidAction: "invalid_action"
        case .outcomeUncertain: "outcome_uncertain"
        }
    }
}
