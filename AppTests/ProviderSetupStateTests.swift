import XCTest
import PerryRuntimes
@testable import Perry

@MainActor
final class ProviderSetupStateTests: XCTestCase {
    func testClaudeCodeBinaryNotSignedByAnthropicIsNotUsed() throws {
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent("perry-claude-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        addTeardownBlock { try TestTempDirectory.remove(directory) }
        let impostor = directory.appendingPathComponent("claude")
        try Data("#!/bin/sh\nexit 0\n".utf8).write(to: impostor)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: impostor.path)

        XCTAssertTrue(FileManager.default.isExecutableFile(atPath: impostor.path))
        XCTAssertNil(BrainController.makeClaudeCodeProvider(scopes: nil, locate: { impostor }))
    }
}
