import AppKit

enum FinderColumnSelection {
    static func command(_ transcript: String) -> String? {
        let text = transcript.trimmingCharacters(in: .whitespaces)
        guard text.prefix(7).lowercased() == "select " else { return nil }
        let spoken = text.dropFirst(7)
        let name = String(spoken.last == "." ? spoken.dropLast() : spoken)
        guard CuaFinderRename.validName(name), !name.hasPrefix("."),
              let dot = name.lastIndex(of: "."), dot != name.startIndex else { return nil }
        let suffix = name[name.index(after: dot)...]
        guard (1...10).contains(suffix.count), suffix.allSatisfy({ $0.isLetter || $0.isNumber }),
              (try? PreparedQuery(name)) != nil else { return nil }
        return name
    }

    enum Outcome {
        case unavailable, selected, uncertain
    }

    static func frontWindowID(pid: pid_t) -> Int64? {
        let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)
        return (windows as? [[String: Any]])?.first {
            $0[kCGWindowOwnerPID as String] as? pid_t == pid && $0[kCGWindowLayer as String] as? Int == 0
        }?[kCGWindowNumber as String] as? Int64
    }

    static func file(in group: AXUIElement) -> URL? {
        for child in AXQuery.elements(group, kAXChildrenAttribute) {
            if let url = AXQuery.raw(child, kAXURLAttribute) as? URL, url.isFileURL { return url }
        }
        return nil
    }

    @concurrent static func select(_ name: String, in target: ScreenWindowTarget) async throws -> Outcome {
        guard target.bundleID == "com.apple.finder",
              NSRunningApplication(processIdentifier: target.processID)?.bundleIdentifier == target.bundleID,
              CuaFinderRename.validName(name),
              !name.hasPrefix("."), !target.title.isEmpty else { return .unavailable }
        let app = AXUIElementCreateApplication(target.processID)
        AXUIElementSetMessagingTimeout(app, 0.1)
        guard AXQuery.bool(app, kAXFrontmostAttribute),
              let window = AXQuery.element(app, kAXFocusedWindowAttribute),
              AXQuery.string(window, kAXTitleAttribute) == target.title,
              let column = AXQuery.element(app, kAXFocusedUIElementAttribute),
              AXQuery.string(column, kAXRoleAttribute) == "AXList",
              let owner = AXQuery.element(column, kAXWindowAttribute), CFEqual(owner, window),
              let bounds = AXQuery.frame(of: window),
              abs(bounds.minX - target.x) < 2, abs(bounds.minY - target.y) < 2,
              abs(bounds.width - target.width) < 2, abs(bounds.height - target.height) < 2 else { return .unavailable }

        // AXVisibleChildren avoids enumerating thousands of off-screen files.
        let rows = AXQuery.elements(column, kAXVisibleChildrenAttribute)
        guard !rows.isEmpty, rows.count <= 80 else { return .unavailable }
        var match: (AXUIElement, URL)?
        let deadline = ContinuousClock.now.advanced(by: .milliseconds(35))
        for row in rows {
            try Task.checkCancellation()
            guard ContinuousClock.now < deadline else { return .unavailable }
            guard let url = file(in: row), url.lastPathComponent == name else { continue }
            guard match == nil, url.deletingLastPathComponent().lastPathComponent == target.title,
                  !url.hasDirectoryPath else { return .unavailable }
            match = (row, url)
        }
        guard let (row, url) = match,
              frontWindowID(pid: target.processID) == target.windowID,
              let current = AXQuery.element(app, kAXFocusedWindowAttribute), CFEqual(current, window),
              !AXQuery.elements(window, kAXChildrenAttribute).contains(where: { AXQuery.string($0, kAXRoleAttribute) == kAXSheetRole }),
              let focused = AXQuery.element(app, kAXFocusedUIElementAttribute), CFEqual(column, focused),
              file(in: row) == url, AXQuery.bool(app, kAXFrontmostAttribute) else { return .unavailable }
        try Task.checkCancellation()
        let result = AXUIElementSetAttributeValue(column, kAXSelectedChildrenAttribute as CFString, [row] as CFArray)
        guard result == .success else { return .uncertain }
        let selected = AXQuery.elements(column, kAXSelectedChildrenAttribute)
        guard selected.count == 1, file(in: selected[0]) == url else { return .uncertain }
        return .selected
    }
}
