import Foundation
import PerryCore

public struct CodexRuntime: Sendable {
    public let id = "cli.codex"

    /// The first version whose isolated threads give the model Perry's tools and nothing else.
    public static let minimumVersion = "0.179.0"

    public static func authenticationStatus(executable: URL, runtimeHome: URL?) async throws -> RuntimeAuthenticationStatus {
        try Task.checkCancellation()
        guard let runtimeHome else {
            return .unknown(reason: "Perry could not prepare its Codex runtime directory")
        }
        do {
            let result = try await CLIRuntime.runProcess(
                executable: executable,
                arguments: ["login", "status"],
                timeout: 3,
                profile: .codex(runtimeHome: runtimeHome)
            )
            try Task.checkCancellation()
            return authenticationStatus(stderr: result.stderr, exitCode: result.exitCode)
        } catch is CancellationError {
            throw CancellationError()
        } catch {
            return .unknown(reason: "Codex could not verify its official login state")
        }
    }

    static func authenticationStatus(stderr: String, exitCode: Int32) -> RuntimeAuthenticationStatus {
        let lines = stderr.split(whereSeparator: \.isNewline).map {
            $0.trimmingCharacters(in: .whitespacesAndNewlines)
        }
        let signedIn = lines.filter {
            $0 == "Logged in using ChatGPT" || $0 == "Logged in using access token"
                || ($0.hasPrefix("Logged in using an API key - ") && $0.count > "Logged in using an API key - ".count)
        }
        let signedOut = lines.filter { $0 == "Not logged in" }
        if exitCode == 0, signedIn.count == 1, signedOut.isEmpty {
            return .authenticated
        }
        if exitCode == 1, signedOut.count == 1, signedIn.isEmpty {
            return .missing
        }
        return .unknown(reason: "Codex returned an unrecognized login status")
    }

    private let locateExecutable: @Sendable () throws -> URL
    private let invokeCommand: @Sendable (URL, [String]) async throws -> String
    private let timeout: TimeInterval
    private let workingDirectory: URL?

    public init(
        executableLocator: @escaping @Sendable () throws -> URL = { try CodexRuntime.locateExecutable() },
        commandRunner: (@Sendable (URL, [String]) async throws -> String)? = nil,
        timeout: TimeInterval = 300,
        workingDirectory: URL? = nil,
        runtimeHome: URL? = nil
    ) {
        self.locateExecutable = executableLocator
        self.timeout = timeout
        self.workingDirectory = workingDirectory
        if let commandRunner {
            self.invokeCommand = commandRunner
        } else {
            self.invokeCommand = { @Sendable executable, arguments in
                let profile = runtimeHome.map(CLIRuntime.ProcessProfile.codex) ?? .standard
                let result = try await CLIRuntime.runProcess(
                    executable: executable,
                    arguments: arguments,
                    timeout: timeout,
                    workingDirectory: workingDirectory,
                    profile: profile
                )
                guard result.exitCode == 0 else {
                    throw ExecutionError(message: "codex exited \(result.exitCode): \(result.stderr)")
                }
                return result.stdout
            }
        }
    }

    public func runCodingTask(prompt: String) async throws -> String {
        guard workingDirectory != nil else {
            throw ExecutionError(message: "delegated execution requires an explicit workspace boundary")
        }
        let output = try await invoke(
            arguments: ["exec", "--json", "--skip-git-repo-check", "-s", "workspace-write", "--ephemeral", "--ignore-user-config", prompt]
        )
        return Self.finalMessage(from: output) ?? output
    }

    func invoke(arguments: [String]) async throws -> String {
        let executable = try locateExecutable()
        return try await invokeCommand(executable, arguments)
    }

    static func finalMessage(from jsonlOutput: String) -> String? {
        jsonlOutput
            .components(separatedBy: .newlines)
            .compactMap { line -> String? in
                guard let data = line.data(using: .utf8),
                      let event = try? JSONDecoder().decode(CodexJSONLEvent.self, from: data) else { return nil }
                return event.agentMessage
            }
            .last
    }
}

struct CodexJSONLEvent: Decodable {
    private(set) var agentMessage: String?

    private enum TopKeys: String, CodingKey { case msg }
    private enum MsgKeys: String, CodingKey { case type, payload }
    private enum PayloadKeys: String, CodingKey { case itemType = "type", text, content }
    private enum ContentKeys: String, CodingKey { case text }

    init(from decoder: Decoder) throws {
        agentMessage = nil

        let top = try decoder.container(keyedBy: TopKeys.self)
        guard let msg = try? top.nestedContainer(keyedBy: MsgKeys.self, forKey: .msg),
              try msg.decodeIfPresent(String.self, forKey: .type) == "item.completed",
              let payload = try? msg.nestedContainer(keyedBy: PayloadKeys.self, forKey: .payload),
              try payload.decodeIfPresent(String.self, forKey: .itemType) == "agent_message" else { return }

        if let text = try payload.decodeIfPresent(String.self, forKey: .text), !text.isEmpty {
            agentMessage = text
            return
        }
        if let contents = try? payload.decodeIfPresent([ContentBlock].self, forKey: .content) {
            agentMessage = contents.compactMap(\.text).joined()
        }
    }

    struct ContentBlock: Decodable {
        let text: String?
    }
}

extension CodexRuntime {
    /// The newest Codex on this Mac that OpenAI signed. The link itself is returned, so an update is picked up in place.
    public static func locateExecutable(
        searching paths: [String] = CLIRuntime.searchPaths().map { "\($0)/codex" } + [
            "/Applications/ChatGPT.app/Contents/Resources/codex-cli/bin/codex",
        ],
        isTrusted: (URL) -> Bool = CodeSignature.isOpenAI
    ) throws -> URL {
        let found = paths
            .compactMap { path in native(URL(fileURLWithPath: path)) }
            .compactMap { url in version(of: url).map { (url, $0) } }
            .filter { $0.1.compare(minimumVersion, options: .numeric) != .orderedAscending }
            .sorted { $0.1.compare($1.1, options: .numeric) == .orderedDescending }
        guard let newest = found.first(where: { isTrusted($0.0) }) else { throw CLIUnavailableError(searchedPaths: paths) }
        return newest.0
    }

    /// Runs OpenAI's own installer, which checks what it downloads and puts `codex` in `~/.local/bin`.
    public static func install() async throws {
        let result = try await CLIRuntime.runProcess(
            executable: URL(fileURLWithPath: "/bin/sh"),
            arguments: ["-c", """
            script=$(/usr/bin/curl --proto '=https' -fsSL https://chatgpt.com/codex/install.sh) || exit 1
            printf '%s\\n' "$script" | CODEX_NON_INTERACTIVE=1 /bin/sh
            """],
            timeout: 600
        )
        guard result.exitCode == 0 else {
            throw ExecutionError(message: "codex installer exited \(result.exitCode): \(result.stderr)")
        }
    }

    /// npm's `codex` is a Node script, and an app started from the Dock often has no Node to run it with.
    private static func native(_ url: URL) -> URL? {
        let files = FileManager.default
        guard files.isExecutableFile(atPath: url.path) else { return nil }
        let script = url.resolvingSymlinksInPath()
        guard script.lastPathComponent == "codex.js" else { return url }
        let package = script.deletingLastPathComponent().deletingLastPathComponent()
        return [package.appendingPathComponent("node_modules/@openai"), package.deletingLastPathComponent()]
            .map { $0.appendingPathComponent("codex-darwin-arm64/vendor/aarch64-apple-darwin/bin/codex") }
            .first { files.isExecutableFile(atPath: $0.path) }
    }

    /// Homebrew and OpenAI's installer name the folder after the version. npm and the ChatGPT app keep it in a file.
    static func version(of executable: URL) -> String? {
        let resolved = executable.resolvingSymlinksInPath()
        if let match = resolved.path.range(of: #"(?<=/)\d+\.\d+\.\d+"#, options: .regularExpression) {
            return String(resolved.path[match])
        }
        struct Package: Decodable { let version: String }
        var folder = resolved.deletingLastPathComponent()
        for _ in 0..<4 {
            folder.deleteLastPathComponent()
            for name in ["codex-package.json", "package.json"] {
                guard let data = try? Data(contentsOf: folder.appendingPathComponent(name)),
                      let package = try? JSONDecoder().decode(Package.self, from: data),
                      let match = package.version.range(of: #"^\d+\.\d+\.\d+"#, options: .regularExpression) else { continue }
                return String(package.version[match])
            }
        }
        return nil
    }
}
