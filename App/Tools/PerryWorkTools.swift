import Foundation
import PerryBrain
import PerryCore
import PerryGuide

/// The user asks for these instead of opening a page: what Perry is doing in the background, and what it was shown.
@MainActor
struct PerryWork {
    var tasks: () -> [TaskRecord]
    var note: (TaskID) -> String?
    var startTask: (String) -> Void
    var pauseTask: (TaskID) -> Void
    var resumeTask: (TaskID) -> Void
    var stopTask: (TaskID) -> Void
    var routines: () -> [LearnedRoutine]
    var runRoutine: (LearnedRoutine) -> Void
    var deleteRoutine: (LearnedRoutine) -> Void
    var recordRoutine: () -> Void

    nonisolated static func tools(_ work: PerryWork) -> [any ToolExecutor] { [TasksTool(work: work), RoutinesTool(work: work)] }

    struct Problem: LocalizedError {
        let errorDescription: String?
        init(_ text: String) { errorDescription = text }
    }

    /// Words the user gave for one of several things. "The backup one" has to find "Back up my photos every night".
    nonisolated static func match<Item>(_ said: String?, in items: [Item], name: (Item) -> String) throws -> Item {
        let list = items.map { "“\(name($0))”" }.joined(separator: ", ")
        guard !items.isEmpty else { throw Problem("There are none.") }
        guard let said, !said.isEmpty else {
            if items.count == 1 { return items[0] }
            throw Problem("Say which one: \(list)")
        }
        if let exact = items.first(where: { name($0).localizedCaseInsensitiveCompare(said) == .orderedSame }) { return exact }
        let held = items.filter { name($0).localizedCaseInsensitiveContains(said) || said.localizedCaseInsensitiveContains(name($0)) }
        guard held.count == 1 else { throw Problem("\(held.isEmpty ? "Nothing is called" : "More than one matches") “\(said)”. There is \(list)") }
        return held[0]
    }

    nonisolated static func schema(_ actions: [String], _ field: String, _ detail: String) -> JSONValue {
        .object([
            "type": .string("object"),
            "properties": .object([
                "action": .object(["type": .string("string"), "enum": .array(actions.map(JSONValue.string))]),
                field: .object(["type": .string("string"), "description": .string(detail)]),
            ]),
            "required": .array([.string("action")]),
        ])
    }
}

private struct TasksTool: ToolExecutor {
    let work: PerryWork
    let spec = ToolSpec(
        name: "perry.tasks",
        description: "Work Perry does in the background while the user does something else. Start one, or list, pause, resume or stop what is there.",
        inputSchema: PerryWork.schema(["list", "start", "pause", "resume", "stop"], "task", "What to do, for start. Otherwise words from the task."),
        surfaces: [.talk, .agent]
    )

    func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
        let action = call.arguments["action"]?.stringValue ?? "list"
        let said = call.arguments["task"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines)
        return .text(call.id, try await perform(action, said))
    }

    @MainActor private func perform(_ action: String, _ said: String?) throws -> String {
        let tasks = work.tasks()
        let open = tasks.filter { !$0.isTerminal }
        func find() throws -> TaskRecord { try PerryWork.match(said, in: open, name: \.goal) }
        switch action {
        case "start":
            guard let said, !said.isEmpty else { throw PerryWork.Problem("Say what to do.") }
            work.startTask(said)
            return "Started in the background."
        case "pause": let task = try find(); work.pauseTask(task.id); return "Pausing “\(task.goal)”."
        case "resume": let task = try find(); work.resumeTask(task.id); return "Resuming “\(task.goal)”."
        case "stop": let task = try find(); work.stopTask(task.id); return "Stopping “\(task.goal)”."
        default:
            let shown = open + tasks.filter(\.isTerminal).suffix(5)
            guard !shown.isEmpty else { return "No background tasks." }
            return shown.map { task in
                "\(task.goal): \(task.checkpoint.isAwaitingApproval ? "needs the user’s OK" : task.state.rawValue)" + (work.note(task.id).map { " (\($0))" } ?? "")
            }.joined(separator: "\n")
        }
    }
}

private struct RoutinesTool: ToolExecutor {
    let work: PerryWork
    let spec = ToolSpec(
        name: "perry.routines",
        description: "Routines the user taught Perry by showing the steps once. List, run or delete one, or record a new one. For something on a schedule, use perry.createPerry and perry.schedule.",
        inputSchema: PerryWork.schema(["list", "run", "record", "delete"], "routine", "Words from its name."),
        surfaces: [.talk, .agent]
    )

    func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
        let action = call.arguments["action"]?.stringValue ?? "list"
        let said = call.arguments["routine"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines)
        return .text(call.id, try await perform(action, said))
    }

    @MainActor private func perform(_ action: String, _ said: String?) throws -> String {
        let routines = work.routines()
        func find() throws -> LearnedRoutine { try PerryWork.match(said, in: routines, name: \.name) }
        switch action {
        case "run": let routine = try find(); work.runRoutine(routine); return "“\(routine.name)” starts when this turn ends. Say nothing more."
        case "record": work.recordRoutine(); return "Recording starts when this turn ends. Say nothing more."
        case "delete": let routine = try find(); work.deleteRoutine(routine); return "Deleted “\(routine.name)”."
        default:
            guard !routines.isEmpty else { return "No routines yet. The user can show one by asking to record it." }
            return routines.map { "\($0.name): \($0.steps.map(\.summary).joined(separator: "; "))" }.joined(separator: "\n")
        }
    }
}
