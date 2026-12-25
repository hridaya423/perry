import ApplicationServices
import Foundation
import PDFKit
import PerryBrain
import PerryGuide

struct DocumentTools {
    let workers: ScreenWorkerService
    let lease: ForegroundWorkerLease?
    let observations: AgentObservationStore

    var executors: [any ToolExecutor] {
        [DocumentReadExecutor(worker: ToolWorkerContext(workers: workers, lease: lease, observations: observations))]
    }
}

struct DocumentReadExecutor: ToolExecutor {
    let worker: ToolWorkerContext

    private static let maxChars = 20_000
    private static let textRoles: Set<String> = [
        "AXTextArea", "AXWebArea", "AXTextField", "AXStaticText", "AXScrollArea",
    ]

    var spec: ToolSpec {
        ToolSpec(
            name: "document.read",
            description: "Read the full text of the selected document window (editor, note, PDF, page). screen.observe cuts each value at 200 characters; this returns up to 20,000.",
            inputSchema: .object([
                "type": .string("object"),
                "properties": .object([
                    "bundleID": .object(["type": .string("string")]),
                    "maxChars": .object(["type": .string("integer")]),
                ]),
            ]),
            surfaces: [.talk, .guide, .agent]
        )
    }

    func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
        let bundleID = call.arguments["bundleID"]?.stringValue
        let maxChars = Self.characterLimit(call.arguments["maxChars"]?.doubleValue)
        let observations = worker.observations
        let hint = try observations.prepareCapture(runID: context.runID, bundleID: bundleID)
        let resources: Set<BackgroundTaskResource> = bundleID.map { [.application($0.lowercased())] } ?? []

        return try await worker.withWorker(runID: context.runID, resources: resources) { handle in
            let captured = try await handle.capture(target: hint, .controls)
            observations.setTarget(captured.target.hint, runID: context.runID)
            let elements = captured.accessibilitySnapshotModel?.elements ?? []
            let edited = elements.contains { $0.rawRole == kAXStaticTextRole && captured.values[$0.stableID] == "Edited" }
            let file = Self.openFileText(of: captured.target, isEdited: edited, maxChars: maxChars)
            guard var text = file ?? Self.accessibilityText(elements: elements, values: captured.values) else {
                return .text(
                    call.id,
                    "document.read: no text-bearing element in \(captured.target.title) (\(captured.target.bundleID))",
                    isError: true
                )
            }
            var truncated = false
            if let end = Self.truncationIndex(in: text, maxChars: maxChars) {
                text = String(text[..<end])
                truncated = true
            }
            var header = "document: \(captured.target.title) (\(captured.target.bundleID))"
            if truncated { header += " — truncated at \(maxChars) chars" }
            return .text(call.id, "\(header)\n\(text)")
        }
    }

    /// A negative, huge or non-finite model-supplied value must not trap `Int(_:)` or `String.prefix`.
    static func characterLimit(_ requested: Double?) -> Int {
        guard let requested, requested.isFinite else { return maxChars }
        return Int(min(max(requested, 1), Double(maxChars)))
    }

    private static func accessibilityText(elements: [AXElement], values: [String: String]) -> String? {
        let field = elements.filter { Self.textRoles.contains($0.rawRole ?? "") }.compactMap { values[$0.stableID] }.max { $0.count < $1.count }
        // A web page or a message has no one field that holds it all.
        let page = elements.filter { $0.rawRole == kAXStaticTextRole }.compactMap { values[$0.stableID] }.joined(separator: "\n")
        if page.isEmpty { return field }
        return page.count > (field?.count ?? 0) ? page : field
    }

    private static func truncationIndex(in text: String, maxChars: Int) -> String.Index? {
        guard let end = text.index(text.startIndex, offsetBy: maxChars, limitedBy: text.endIndex),
              end < text.endIndex else { return nil }
        return end
    }

    private static func openFileText(of target: ScreenWindowTarget, isEdited: Bool, maxChars: Int) -> String? {
        let app = AXUIElementCreateApplication(target.processID)
        guard let window = AXQuery.elements(app, kAXWindowsAttribute).first(where: {
            AXQuery.point($0, kAXPositionAttribute).map { abs($0.x - target.x) < 2 && abs($0.y - target.y) < 2 } ?? false
        }),
              let path = AXQuery.string(window, kAXDocumentAttribute), let url = URL(string: path), url.isFileURL,
              url.pathExtension.lowercased() == "pdf", let pdf = PDFDocument(url: url)
        else { return nil }
        var text = ""
        var nextCheck = maxChars
        for index in 0..<pdf.pageCount {
            guard let page = pdf.page(at: index)?.string else { continue }
            if text.isEmpty {
                if isEdited { text += "As it was last saved. What was changed since then isn't in it, such as pages that were moved, so look at the window for that.\n" }
            } else {
                text += "\n\n"
            }
            text += "[Page \(index + 1)]\n"
            text += page
            // Each additional character needs at least one byte. Skip checks until overflow is possible.
            if text.utf8.count > nextCheck {
                if truncationIndex(in: text, maxChars: maxChars) != nil { break }
                nextCheck = text.utf8.count + maxChars - text.count
            }
        }
        return text.isEmpty ? nil : text
    }
}
