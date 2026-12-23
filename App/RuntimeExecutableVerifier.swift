import Foundation
import PerryRuntimes

enum RuntimeExecutableVerifier {
    static func codex(at executable: URL) async throws -> RuntimeInstallationStatus {
        try await verify(executable, name: "Codex", signer: "OpenAI", isTrusted: CodeSignature.isOpenAI)
    }

    static func claude(at executable: URL) async throws -> RuntimeInstallationStatus {
        try await verify(executable, name: "Claude Code", signer: "Anthropic", isTrusted: CodeSignature.isAnthropic)
    }

    private static func verify(
        _ executable: URL, name: String, signer: String, isTrusted: (URL) -> Bool
    ) async throws -> RuntimeInstallationStatus {
        try Task.checkCancellation()
        let resolved = executable.resolvingSymlinksInPath().standardizedFileURL
        guard isTrusted(resolved) else {
            return .unverified(reason: "\(name) is not signed by \(signer)")
        }
        do {
            let result = try await CLIRuntime.runProcess(executable: resolved, arguments: ["--version"], timeout: 3)
            try Task.checkCancellation()
            guard result.exitCode == 0,
                  let match = result.stdout.range(of: #"\d+\.\d+\.\d+"#, options: .regularExpression) else {
                return .unverified(reason: "\(name) did not provide a verifiable version")
            }
            return .verified(RuntimeInstallationIdentity(
                source: .officialCLI, version: String(result.stdout[match]), executablePath: resolved.path
            ))
        } catch is CancellationError {
            throw CancellationError()
        } catch {
            return .unverified(reason: "\(name) identity probe failed")
        }
    }
}
