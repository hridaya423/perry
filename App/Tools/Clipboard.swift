import AppKit
import PerryBrain

/// The clipboard for the length of one paste. What the user had copied is back afterwards.
@MainActor
enum Clipboard {
    private static var isLent = false

    struct Unconfirmed: ToolEffectError { let needsReconciliation = true }

    /// False only before dispatch. A timeout after Command-V is not permission to type again.
    static func lend(_ things: [[NSPasteboard.PasteboardType: String]], to pid: pid_t, within limit: Duration) async throws -> Bool {
        guard !things.isEmpty, let focus = await Task.detached(priority: .userInitiated, operation: { CursorText.Focus(pid) }).value else {
            throw ScreenError.targetMismatch
        }
        guard !isLent else { throw ScreenError.targetMismatch }
        isLent = true
        defer { isLent = false }
        let board = NSPasteboard.general
        let original = board.changeCount
        let token = UUID().uuidString
        let marker = NSPasteboard.PasteboardType("app.perry.temporary-paste")
        var kept: [NSPasteboardItem] = []
        let originalItems = board.pasteboardItems ?? []
        guard !originalItems.isEmpty || board.types?.isEmpty != false else { return false }
        for item in originalItems {
            let copy = NSPasteboardItem()
            for type in item.types {
                guard let data = item.data(forType: type), copy.setData(data, forType: type) else { return false }
            }
            kept.append(copy)
        }
        let changes = SurfaceChanges()
        let givers = things.map { Giver($0, changes: changes) }, items = givers.map { giver in
            let item = NSPasteboardItem()
            item.setDataProvider(giver, forTypes: Array(giver.contents.keys))
            item.setString(token, forType: marker)
            // Clipboard histories leave out what carries this mark.
            item.setData(Data(), forType: NSPasteboard.PasteboardType("org.nspasteboard.TransientType"))
            return item
        }
        try await ToolContext.current?.checkContinuation()
        guard await Task.detached(priority: .userInitiated, operation: { focus.stillMatches() }).value,
              board.changeCount == original else { throw ScreenError.targetMismatch }
        try ToolContext.requireDispatch()
        var own = board.clearContents()
        defer {
            if board.changeCount == own {
                board.clearContents()
                if !kept.isEmpty { board.writeObjects(kept) }
            }
        }
        guard board.writeObjects(items) else { return false }
        let written = board.changeCount
        guard board.string(forType: marker) == token, board.changeCount == written else { throw ScreenError.targetMismatch }
        own = written
        guard Keys.send(Keys.Press(name: "v", flags: CGEventFlags.maskCommand.rawValue), to: pid) else { return false }
        let deadline = ContinuousClock.now + limit
        while true {
            let mark = changes.revision
            if givers.allSatisfy(\.isTaken) { break }
            guard ContinuousClock.now < deadline, board.changeCount == own, !Task.isCancelled else { throw Unconfirmed() }
            await changes.wait(after: mark, within: min(deadline - .now, .milliseconds(50)))
        }
        await Keys.awaken(pid, within: .seconds(5))
        guard !Task.isCancelled, board.changeCount == own, NSWorkspace.shared.frontmostApplication?.processIdentifier == pid else {
            throw Unconfirmed()
        }
        return true
    }

    private final class Giver: NSObject, NSPasteboardItemDataProvider {
        let contents: [NSPasteboard.PasteboardType: String]
        private(set) var isTaken = false

        private let changes: SurfaceChanges

        init(_ contents: [NSPasteboard.PasteboardType: String], changes: SurfaceChanges) {
            self.contents = contents
            self.changes = changes
        }

        func pasteboard(_ pasteboard: NSPasteboard?, item: NSPasteboardItem, provideDataForType type: NSPasteboard.PasteboardType) {
            guard let value = contents[type], item.setString(value, forType: type) else { return }
            isTaken = true
            changes.signal()
        }
    }
}
