import AppKit

/// The clipboard for the length of one paste. What the user had copied is back afterwards.
@MainActor
enum Clipboard {
    /// False when the app didn't take any of it.
    static func lend(_ things: [[NSPasteboard.PasteboardType: String]], to pid: pid_t, within limit: Duration) async throws -> Bool {
        let board = NSPasteboard.general
        let kept = (board.pasteboardItems ?? []).map { item in item.types.compactMap { type in item.data(forType: type).map { (type, $0) } } }
        let givers = things.map(Giver.init), items = givers.map { giver in
            let item = NSPasteboardItem()
            item.setDataProvider(giver, forTypes: Array(giver.contents.keys))
            // Clipboard histories leave out what carries this mark.
            item.setData(Data(), forType: NSPasteboard.PasteboardType("org.nspasteboard.TransientType"))
            return item
        }
        board.clearContents()
        guard board.writeObjects(items) else { return false }
        let own = board.changeCount
        defer {
            // Something the user copied in the meantime stays.
            if board.changeCount == own {
                board.clearContents()
                board.writeObjects(kept.map { types in
                    let item = NSPasteboardItem()
                    for (type, data) in types { item.setData(data, forType: type) }
                    return item
                })
            }
        }
        guard Keys.send(Keys.Press(name: "v", flags: CGEventFlags.maskCommand.rawValue), to: pid) else { return false }
        let deadline = ContinuousClock.now + limit
        while !givers.contains(where: \.isTaken) {
            guard ContinuousClock.now < deadline else { return false }
            try await Task.sleep(for: .milliseconds(5))
        }
        // It has read it all once it answers again.
        try await Task.sleep(for: .milliseconds(30))
        await Keys.awaken(pid, within: .seconds(5))
        return true
    }

    private final class Giver: NSObject, NSPasteboardItemDataProvider {
        let contents: [NSPasteboard.PasteboardType: String]
        private(set) var isTaken = false

        init(_ contents: [NSPasteboard.PasteboardType: String]) { self.contents = contents }

        func pasteboard(_ pasteboard: NSPasteboard?, item: NSPasteboardItem, provideDataForType type: NSPasteboard.PasteboardType) {
            isTaken = true
            contents[type].map { _ = item.setString($0, forType: type) }
        }
    }
}
