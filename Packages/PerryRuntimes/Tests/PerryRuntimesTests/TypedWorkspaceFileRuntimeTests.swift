import Darwin
import Foundation
import XCTest
import PerryCore
@testable import PerryRuntimes

final class TypedWorkspaceFileRuntimeTests: XCTestCase {
    private var directory: URL!

    override func setUpWithError() throws {
        try super.setUpWithError()
        directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("perry-typed-workspace-runtime-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws {
        defer { directory = nil }
        if let directory {
            try FileManager.default.removeItem(at: directory)
        }
        try super.tearDownWithError()
    }

    func testTypedExecutorRejectsUnapprovedActionBeforeSideEffect() async throws {
        let plan = try makePlan(workspace: directory, path: "unapproved.txt", contents: "blocked")
        let action = try XCTUnwrap(plan.actions.first)

        do {
            _ = try await WorkspaceFileRuntime(baseURL: directory).execute(action)
            XCTFail("unapproved typed execution must fail")
        } catch let error as ExecutionApprovalError {
            XCTAssertEqual(error, .grantRequired)
        } catch {
            XCTFail("unexpected error: \(error)")
        }

        XCTAssertFalse(FileManager.default.fileExists(atPath: directory.appendingPathComponent("unapproved.txt").path))
    }

    func testDefaultTrashLandsInWorkspaceTrashAndRestores() async throws {
        let source = directory.appendingPathComponent("report.txt")
        try Data("report".utf8).write(to: source)
        var sourceIdentity = stat()
        XCTAssertEqual(lstat(source.path, &sourceIdentity), 0)
        let device = UInt64(sourceIdentity.st_dev)
        let inode = UInt64(sourceIdentity.st_ino)
        let trashAction = try ExecutableAction(
            id: "trash",
            summary: "Move report to the workspace trash",
            approvalRequirement: .action,
            operation: .transform(workspace: directory, command: .moveToTrash(path: "report.txt")),
            postcondition: .trashedItem(device: device, inode: inode)
        )
        let trashPlan = try PerryRuntimes.ExecutionPlan(
            taskID: "default-trash-task",
            goal: "Move report to the workspace trash",
            actions: [trashAction],
            requestedScopes: [.workspaceWrite]
        )
        let trashGrant = try ExecutionApprovalGrant(plan: trashPlan, scope: .action(trashAction.id))
        let approved = try ApprovedExecutableAction(plan: trashPlan, actionID: trashAction.id, grant: trashGrant)
        let runtime = WorkspaceFileRuntime(baseURL: directory)
        let verifier = WorkspaceFileVerifier(baseURL: directory)

        XCTAssertFalse(FileManager.default.fileExists(atPath: directory.appendingPathComponent(".trash").path))
        let result = try await runtime.execute(approved)
        guard case .workspaceFile(let receipt) = result.evidence,
              case .trashed(_, let entryName, let receiptDevice, let receiptInode) = receipt.effect else {
            return XCTFail("typed execution must return a trash receipt")
        }
        XCTAssertEqual(receiptDevice, device)
        XCTAssertEqual(receiptInode, inode)
        XCTAssertFalse(FileManager.default.fileExists(atPath: source.path))
        XCTAssertTrue(FileManager.default.fileExists(
            atPath: directory.appendingPathComponent(".trash/\(entryName)").path
        ))
        let verified = await verifier.verify(approvedAction: approved, result: result, context: ScreenContext.empty)
        XCTAssertEqual(verified, .verified(evidence: "the trashed item was read back with its approved identity"))

        let restoreAction = try ExecutableAction(
            id: "restore",
            summary: "Restore report from the workspace trash",
            approvalRequirement: .action,
            operation: .transform(
                workspace: directory,
                command: .restoreFromTrash(entryName: entryName, destination: "report.txt")
            ),
            postcondition: .renamedItem(device: device, inode: inode)
        )
        let restorePlan = try PerryRuntimes.ExecutionPlan(
            taskID: "default-restore-task",
            goal: "Restore report from the workspace trash",
            actions: [restoreAction],
            requestedScopes: [.workspaceWrite]
        )
        let restoreGrant = try ExecutionApprovalGrant(plan: restorePlan, scope: .action(restoreAction.id))
        let restoreApproved = try ApprovedExecutableAction(
            plan: restorePlan, actionID: restoreAction.id, grant: restoreGrant
        )
        _ = try await runtime.execute(restoreApproved)
        XCTAssertEqual(try String(contentsOf: source, encoding: .utf8), "report")
        XCTAssertFalse(FileManager.default.fileExists(
            atPath: directory.appendingPathComponent(".trash/\(entryName)").path
        ))
    }

    func testRenameRequiresSourceIdentityAndDoesNotOverwriteDestination() async throws {
        let source = directory.appendingPathComponent("source.txt")
        let destination = directory.appendingPathComponent("destination.txt")
        try Data("source".utf8).write(to: source)
        var sourceInfo = stat()
        XCTAssertEqual(Darwin.lstat(source.path, &sourceInfo), 0)
        let plan = try makeRenamePlan(
            source: "source.txt",
            destination: "destination.txt",
            device: UInt64(sourceInfo.st_dev),
            inode: UInt64(sourceInfo.st_ino)
        )
        let registry = ExecutionApprovalRegistry()
        let grant = try await registry.issue(plan: plan, scope: .action("rename"))

        let receipt = try await WorkspaceFileRuntime(baseURL: directory).execute(
            plan: plan,
            actionID: "rename",
            grantID: grant.id,
            registry: registry
        )

        XCTAssertFalse(FileManager.default.fileExists(atPath: source.path))
        XCTAssertEqual(try Data(contentsOf: destination), Data("source".utf8))
        XCTAssertEqual(receipt.path, "destination.txt")
        XCTAssertEqual(receipt.byteCount, 0)
        XCTAssertEqual(
            receipt.effect,
            .renamed(
                source: "source.txt",
                destination: "destination.txt",
                device: UInt64(sourceInfo.st_dev),
                inode: UInt64(sourceInfo.st_ino)
            )
        )

        try Data("replacement".utf8).write(to: source)
        var replacementInfo = stat()
        XCTAssertEqual(Darwin.lstat(source.path, &replacementInfo), 0)
        let collisionPlan = try makeRenamePlan(
            source: "source.txt",
            destination: "destination.txt",
            device: UInt64(replacementInfo.st_dev),
            inode: UInt64(replacementInfo.st_ino)
        )
        let collisionGrant = try await registry.issue(plan: collisionPlan, scope: .action("rename"))
        do {
            _ = try await WorkspaceFileRuntime(baseURL: directory).execute(
                plan: collisionPlan,
                actionID: "rename",
                grantID: collisionGrant.id,
                registry: registry
            )
            XCTFail("Rename must not overwrite an existing destination")
        } catch is ExecutionError {
        }
        XCTAssertEqual(try Data(contentsOf: source), Data("replacement".utf8))
        XCTAssertEqual(try Data(contentsOf: destination), Data("source".utf8))
    }

    func testMoveToTrashRejectsReplacedSourceIdentity() async throws {
        let trash = FileManager.default.temporaryDirectory
            .appendingPathComponent("perry-typed-trash-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: trash, withIntermediateDirectories: false)
        addTeardownBlock { try FileManager.default.removeItem(at: trash) }
        let source = directory.appendingPathComponent("obsolete.txt")
        try Data("obsolete".utf8).write(to: source)
        var sourceInfo = stat()
        XCTAssertEqual(Darwin.lstat(source.path, &sourceInfo), 0)
        let plan = try makeTrashPlan(
            path: "obsolete.txt",
            device: UInt64(sourceInfo.st_dev),
            inode: UInt64(sourceInfo.st_ino)
        )
        let registry = ExecutionApprovalRegistry()
        let grant = try await registry.issue(plan: plan, scope: .action("trash"))
        try FileManager.default.removeItem(at: source)
        try Data("replacement".utf8).write(to: source)

        do {
            _ = try await WorkspaceFileRuntime(baseURL: directory, trashURL: trash).execute(
                plan: plan,
                actionID: "trash",
                grantID: grant.id,
                registry: registry
            )
            XCTFail("A replacement source must not inherit trash approval")
        } catch is ExecutionError {
        }
        XCTAssertEqual(try Data(contentsOf: source), Data("replacement".utf8))
        XCTAssertTrue(try FileManager.default.contentsOfDirectory(atPath: trash.path).isEmpty)
    }

    func testExistingFileRemainsUnchanged() async throws {
        let file = directory.appendingPathComponent("existing.txt")
        try Data("original".utf8).write(to: file)
        let plan = try makePlan(workspace: directory, path: "existing.txt", contents: "replacement")
        let registry = ExecutionApprovalRegistry()
        let grant = try await registry.issue(plan: plan, scope: .action("write"))

        do {
            _ = try await WorkspaceFileRuntime(baseURL: directory).execute(
                plan: plan,
                actionID: "write",
                grantID: grant.id,
                registry: registry
            )
            XCTFail("an existing file must not be overwritten")
        } catch is ExecutionError {
        }
        XCTAssertEqual(try Data(contentsOf: file), Data("original".utf8))
    }

    func testSymlinkEscapeIsRejectedWithoutWritingOutsideWorkspace() async throws {
        let outside = FileManager.default.temporaryDirectory
            .appendingPathComponent("perry-typed-workspace-outside-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: outside, withIntermediateDirectories: true)
        addTeardownBlock { try FileManager.default.removeItem(at: outside) }
        try FileManager.default.createSymbolicLink(
            at: directory.appendingPathComponent("link"),
            withDestinationURL: outside
        )
        let plan = try makePlan(workspace: directory, path: "link/escaped.txt", contents: "escape")
        let registry = ExecutionApprovalRegistry()
        let grant = try await registry.issue(plan: plan, scope: .action("write"))

        do {
            _ = try await WorkspaceFileRuntime(baseURL: directory).execute(
                plan: plan,
                actionID: "write",
                grantID: grant.id,
                registry: registry
            )
            XCTFail("a symlink path must not escape the workspace")
        } catch is ExecutionError {
        }
        XCTAssertFalse(FileManager.default.fileExists(atPath: outside.appendingPathComponent("escaped.txt").path))
    }

    private func makePlan(workspace: URL, path: String, contents: String) throws -> PerryRuntimes.ExecutionPlan {
        let action = try ExecutableAction(
            id: "write",
            summary: "Create a UTF-8 file",
            approvalRequirement: .action,
            operation: .transform(
                workspace: workspace,
                command: .createUTF8File(path: path, contents: contents)
            ),
            postcondition: .fileContents(contents)
        )
        return try PerryRuntimes.ExecutionPlan(
            taskID: "task",
            goal: "Create a UTF-8 file",
            actions: [action],
            requestedScopes: [.workspaceWrite]
        )
    }

    private func makeRenamePlan(
        source: String,
        destination: String,
        device: UInt64,
        inode: UInt64
    ) throws -> PerryRuntimes.ExecutionPlan {
        let action = try ExecutableAction(
            id: "rename",
            summary: "Rename a workspace item",
            approvalRequirement: .action,
            operation: .transform(
                workspace: directory,
                command: .rename(path: source, destination: destination)
            ),
            postcondition: .renamedItem(device: device, inode: inode)
        )
        return try PerryRuntimes.ExecutionPlan(
            taskID: TaskID("rename-task-\(UUID().uuidString)"),
            goal: "Rename a workspace item",
            actions: [action],
            requestedScopes: [.workspaceWrite]
        )
    }

    private func makeTrashPlan(path: String, device: UInt64, inode: UInt64) throws -> PerryRuntimes.ExecutionPlan {
        let action = try ExecutableAction(
            id: "trash",
            summary: "Move a workspace item to Trash",
            approvalRequirement: .action,
            operation: .transform(workspace: directory, command: .moveToTrash(path: path)),
            postcondition: .trashedItem(device: device, inode: inode)
        )
        return try PerryRuntimes.ExecutionPlan(
            taskID: TaskID("trash-task-\(UUID().uuidString)"),
            goal: "Move a workspace item to Trash",
            actions: [action],
            requestedScopes: [.workspaceWrite]
        )
    }
}
