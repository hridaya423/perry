import AppKit
import PerryBrain

/// What Perry is doing, in the words a person would use.
enum ToolWords {
    /// "Pressing Save", for a call that is running, failed or can't be undone.
    static func doing(_ call: ToolCall) -> String {
        func named(_ keys: String...) -> String? { keys.lazy.compactMap { call.arguments[$0]?.stringValue }.first { !$0.isEmpty } }
        let file = named("path").map { URL(filePath: $0).lastPathComponent }
        switch call.name {
        case NamedStepsTool.name: return call.arguments["steps"]?.arrayValue?.first?.stringValue.flatMap(NamedStepsTool.parse)?.first.map(doing) ?? "Working in the window"
        case VerifiedPlanTool.name: return "Working in the window"
        case AppUndoTool.name: return "Undoing my changes"
        case AppTools.launchName: return "Opening \(named("name") ?? named("bundleID").map(app) ?? "an app")"
        case "screen.observe", "screen.zoom", "screen.desktop": return "Looking at the screen"
        case "clipboard.read": return "Reading the clipboard"
        case "document.read": return "Reading the document"
        case "files.list": return "Looking through your files"
        case "files.read": return "Reading \(file ?? "a file")"
        case "files.table": return "Preparing \(file ?? "a table")"
        case "numbers.sheet": return "Adding a sheet in Numbers"
        case "files.sheet": return "Adding a worksheet"
        case "files.undoSheet": return "Restoring the workbook"
        case "files.write": return "Creating \(file ?? "a file")"
        case "files.overwrite": return "Replacing \(file ?? "a file")"
        case "files.move": return "Moving \(file ?? "a file")"
        case "files.trash": return "Moving \(file ?? "a file") to the Trash"
        case "files.mkdir": return "Creating \(file.map { "the folder \($0)" } ?? "a folder")"
        case "memory.read": return "Checking what I remember"
        case "memory.write": return "Remembering that"
        case "perry.createPerry": return "Making a new helper"
        case "perry.schedule": return "Scheduling that"
        case "perry.tasks": return "Checking background tasks"
        case "perry.routines": return "Checking your routines"
        case "calendar.upcoming": return "Reading your calendar"
        case "browser.page", "browser.text", "browser.screenshot", "browser.tabs", "browser.wait": return "Reading the page"
        case "browser.js": return "Running a script on the page"
        case let name where name.hasPrefix("browser."): return "Working in the browser"
        default: return "Taking the next step"
        }
    }

    /// The same inside a sentence.
    static func within(_ call: ToolCall) -> String {
        let words = doing(call)
        return words.prefix(1).lowercased() + words.dropFirst()
    }

    private static func doing(_ step: OnePlan.Step) -> String {
        switch step {
        case .open(let name): "Opening \(name)"
        case .press(let name): "Pressing \(name)"
        case .type: "Typing"
        case .menu(let path): "Choosing \(path)"
        case .key(let keys): "Pressing \(keys)"
        case .keepText: "Reading the selection"
        case .pasteText: "Inserting the selection"
        case .sum: "Working it out"
        case .find(let text): text.isEmpty ? "Looking for a file" : "Looking for \(text)"
        case .file(let step): step.action == .bin ? "Putting it in the Bin" : step.action == .folder ? "Making a folder" : step.action == .attach ? "Adding a file" : step.action == .copy ? "Copying a file" : "Moving a file"
        case .hold(let keys, _): "Holding \(keys)"
        case .wait(_, let text): text.map { "Waiting for \($0)" } ?? "Waiting"
        case .spot(let spot):
            switch spot.action {
            case .scroll: "Scrolling"
            case .drag: "Dragging"
            case .chase: "Clicking each one as it shows"
            case .hover: "Pointing"
            case .click, .doubleclick, .tripleclick, .rightclick: spot.control.map { "Clicking \($0)" } ?? "Clicking"
            }
        }
    }

    private static func app(_ bundleID: String) -> String {
        NSWorkspace.shared.urlForApplication(withBundleIdentifier: bundleID).map(QuickPick.shownName) ?? "an app"
    }
}
