import Foundation

/// llama.cpp's own macOS release, pinned by version and checksum. It downloads with the first model.
struct LocalEngineInstaller: Sendable {
    static let version = "b11927"
    static let release = ModelFile(
        path: "llama-\(version)-bin-macos-arm64.tar.gz",
        url: URL(string: "https://github.com/ggml-org/llama.cpp/releases/download/\(version)/llama-\(version)-bin-macos-arm64.tar.gz")!,
        size: 16_303_048,
        sha256: "6015918064ddf52a4c60bd8c0c01fe030e07ff317d744f1e93cd3e54b10ba08e"
    )
    static let files = [
        "llama-server", "libllama-server-impl.dylib", "libllama-common.0.dylib", "libmtmd.0.dylib", "libllama.0.dylib",
        "libggml.0.dylib", "libggml-base.0.dylib", "libggml-cpu.0.dylib", "libggml-blas.0.dylib", "libggml-metal.0.dylib",
        "libggml-rpc.0.dylib", "LICENSE",
    ]

    enum InstallError: Error, Equatable {
        case unpackFailed
    }

    let directory: URL
    var archive = LocalEngineInstaller.release

    private var home: URL { directory.appendingPathComponent(Self.version, isDirectory: true) }
    var binary: URL { home.appendingPathComponent("llama-server") }
    var isInstalled: Bool { FileManager.default.isExecutableFile(atPath: binary.path) }

    /// Builds the folder aside and moves it into place, so a half-finished install never looks installed.
    func install(from archive: URL) throws {
        let manager = FileManager.default
        let staging = directory.appendingPathComponent(".unpack-\(UUID().uuidString)", isDirectory: true)
        let unpacked = staging.appendingPathComponent("unpacked", isDirectory: true)
        let ready = staging.appendingPathComponent("ready", isDirectory: true)
        defer { try? manager.removeItem(at: staging) }
        try manager.createDirectory(at: unpacked, withIntermediateDirectories: true)
        try manager.createDirectory(at: ready, withIntermediateDirectories: true)
        let tar = Process()
        tar.executableURL = URL(fileURLWithPath: "/usr/bin/tar")
        tar.arguments = ["-xzf", archive.path, "-C", unpacked.path, "--strip-components", "1"]
        tar.standardError = FileHandle.nullDevice
        try tar.run()
        tar.waitUntilExit()
        guard tar.terminationStatus == 0 else { throw InstallError.unpackFailed }
        for file in Self.files {
            let source = unpacked.appendingPathComponent(file).resolvingSymlinksInPath()
            guard manager.fileExists(atPath: source.path) else { throw InstallError.unpackFailed }
            try manager.copyItem(at: source, to: ready.appendingPathComponent(file))
        }
        try? manager.removeItem(at: home)
        try manager.moveItem(at: ready, to: home)
        guard isInstalled else { throw InstallError.unpackFailed }
        try? manager.removeItem(at: archive)
        for old in try manager.contentsOfDirectory(at: directory, includingPropertiesForKeys: nil)
        where old.lastPathComponent != Self.version && old.lastPathComponent.wholeMatch(of: /b\d+/) != nil {
            try? manager.removeItem(at: old)
        }
    }
}
