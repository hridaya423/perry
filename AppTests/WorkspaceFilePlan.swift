import Foundation
import PerryCore
import PerryRuntimes

/// A task that writes one file, for tests of how tasks are approved, run and undone. The goal reads: create file "a.txt" with "words".
func workspaceFilePlan(goal: String, workspace: URL, taskID: TaskID) throws -> ExecutionPlan {
    let quoted = goal.split(separator: "\"", omittingEmptySubsequences: false).map(String.init), contents = quoted[3]
    let action = try ExecutableAction(
        id: ActionID(UUID().uuidString), summary: goal, approvalRequirement: .action,
        operation: .transform(workspace: workspace, command: .createUTF8File(path: quoted[1], contents: contents)),
        postcondition: .fileContents(contents)
    )
    return try ExecutionPlan(taskID: taskID, goal: goal, actions: [action], requestedScopes: [.workspaceWrite])
}
