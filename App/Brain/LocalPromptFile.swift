import CryptoKit
import Foundation
import zlib

/// The instructions and tools as llama-server read them, kept so that a server with nothing in its slot need not read them again.
/// llama-server takes a damaged or foreign file without complaint and then answers nonsense or dies, so the file's name says
/// what it was made for and what its bytes add up to, and both are checked before it sees the file.
struct LocalPromptFile: Sendable {
    let directory: URL
    let key: String

    private static let writing = "writing"
    private static let spareBytes = 2_000_000_000

    init(directory: URL, parts: [Data]) {
        var hash = SHA256()
        for part in parts {
            withUnsafeBytes(of: part.count) { hash.update(bufferPointer: $0) }
            hash.update(data: part)
        }
        self.directory = directory
        key = hash.finalize().map { String(format: "%02x", $0) }.joined()
    }

    private var files: [URL] { (try? FileManager.default.contentsOfDirectory(at: directory, includingPropertiesForKeys: nil)) ?? [] }
    private var saved: URL? { files.first { $0.lastPathComponent.hasPrefix(key + "-") } }
    var exists: Bool { saved != nil }

    func discard() {
        for file in files { try? FileManager.default.removeItem(at: file) }
    }

    /// The name to hand llama-server. A file that is not what was written is deleted instead.
    func verifiedName() -> String? {
        guard let saved else { return nil }
        guard let sum = Self.checksum(saved), saved.lastPathComponent == "\(key)-\(sum)" else {
            discard()
            return nil
        }
        return saved.lastPathComponent
    }

    /// Empties the folder, so there is never a second file, and says whether the disk has room to write one.
    func makeRoom() -> Bool {
        discard()
        let free = (try? directory.resourceValues(forKeys: [.volumeAvailableCapacityKey]))?.volumeAvailableCapacity
        return free ?? 0 >= Self.spareBytes
    }

    /// Names the finished file for what its bytes add up to.
    func keep() {
        let written = directory.appendingPathComponent(Self.writing)
        do {
            try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: written.path)
            guard let sum = Self.checksum(written) else { return discard() }
            try FileManager.default.moveItem(at: written, to: directory.appendingPathComponent("\(key)-\(sum)"))
        } catch {
            discard()
        }
    }

    func restore(at server: LocalEngine.Endpoint) async -> Bool {
        guard let name = verifiedName() else { return false }
        if await server.slot("restore", file: name) { return true }
        if !Task.isCancelled { discard() }
        return false
    }

    func save(at server: LocalEngine.Endpoint) async -> Bool {
        guard makeRoom(), await server.slot("save", file: Self.writing) else {
            discard()
            return false
        }
        keep()
        return true
    }

    private static func checksum(_ file: URL) -> String? {
        guard let handle = try? FileHandle(forReadingFrom: file) else { return nil }
        defer { try? handle.close() }
        var sum = crc32(0, nil, 0)
        var size = 0
        do {
            while let chunk = try handle.read(upToCount: 4 << 20), !chunk.isEmpty {
                sum = chunk.withUnsafeBytes { crc32(sum, $0.bindMemory(to: UInt8.self).baseAddress, uInt($0.count)) }
                size += chunk.count
            }
        } catch {
            return nil
        }
        return size > 0 ? "\(sum)-\(size)" : nil
    }
}

extension LocalEngine.Endpoint {
    private func request(_ url: URL) -> URLRequest {
        var request = URLRequest(url: url, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 10)
        request.setValue("Bearer \(apiKey)", forHTTPHeaderField: "Authorization")
        return request
    }

    /// An idle server that has dropped the model, and its slot with it. Asking does not wake it.
    func isSleeping() async -> Bool {
        let url = baseURL.deletingLastPathComponent().appendingPathComponent("props")
        guard let (data, _) = try? await URLSession.shared.data(for: request(url)) else { return false }
        return (try? JSONSerialization.jsonObject(with: data) as? [String: Any])?["is_sleeping"] as? Bool == true
    }

    func slot(_ action: String, file: String) async -> Bool {
        let url = baseURL.deletingLastPathComponent().appendingPathComponent("slots/0")
            .appending(queryItems: [URLQueryItem(name: "action", value: action)])
        var request = request(url)
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = try? JSONSerialization.data(withJSONObject: ["filename": file])
        guard let (_, response) = try? await URLSession.shared.data(for: request) else { return false }
        return (response as? HTTPURLResponse)?.statusCode == 200
    }
}
