import AppKit
import Foundation

enum CuaFinderRename {
    typealias Execute = @MainActor (String) throws -> String?

    static func isEditableNameField(_ info: CuaElementInfo) -> Bool {
        info.role == "AXTextField" && !info.isSecure && info.subrole != "AXSearchField"
    }

    static func validName(_ name: String) -> Bool {
        let utf8 = name.utf8.count
        return !name.isEmpty
            && name == name.trimmingCharacters(in: .whitespacesAndNewlines)
            && utf8 <= 255
            && name != "." && name != ".."
            && !name.contains("/") && !name.contains(":")
            && !name.unicodeScalars.contains { CharacterSet.controlCharacters.contains($0) }
    }

    static func script(name: String, newName: String, windowID: Int64, windowTitle: String) -> String {
        func literal(_ text: String) -> String {
            "\"" + text.replacingOccurrences(of: "\\", with: "\\\\").replacingOccurrences(of: "\"", with: "\\\"") + "\""
        }
        return """
        tell application "Finder"
            set matches to (every Finder window whose id is \(windowID))
            if (count of matches) is not 1 then return "missing"
            set observed to item 1 of matches
            if name of observed is not \(literal(windowTitle)) then return "missing"
            set folderItem to target of observed
            if not (exists item \(literal(name)) of folderItem) then return "missing"
            if locked of item \(literal(name)) of folderItem then return "locked"
            if exists item \(literal(newName)) of folderItem then return "collision"
            try
                set name of item \(literal(name)) of folderItem to \(literal(newName))
            on error
                return "uncertain"
            end try
            if exists item \(literal(newName)) of folderItem and not (exists item \(literal(name)) of folderItem) then return "renamed"
            return "uncertain"
        end tell
        """
    }

    @MainActor
    static func rename(
        _ name: String,
        to newName: String,
        windowID: Int64,
        windowTitle: String,
        execute: Execute = CuaFinderRename.executeAppleScript
    ) throws -> Bool {
        guard validName(name), validName(newName), name != newName else {
            throw ScreenDriverError.toolRejected("That isn’t a name Finder can use, so I changed nothing.")
        }
        let result: String?
        do {
            result = try execute(script(name: name, newName: newName, windowID: windowID, windowTitle: windowTitle))
        } catch let error as ScreenDriverError {
            throw error
        } catch {
            throw ScreenDriverError.toolRejected("Finder didn’t answer, so I can’t tell whether the name changed. I won’t try again; look in Finder.")
        }
        switch result {
        case "renamed": return true
        case "missing": return false
        case "locked": throw ScreenDriverError.toolRejected("That item is locked, so I didn’t rename it.")
        case "collision": throw ScreenDriverError.toolRejected("Something with that name is already there, so I didn’t rename anything.")
        default: throw ScreenDriverError.toolRejected("I can’t tell whether Finder renamed it. I won’t try again; look in Finder.")
        }
    }

    @MainActor
    static func executeAppleScript(_ source: String) throws -> String? {
        var error: NSDictionary?
        let result = NSAppleScript(source: source)?.executeAndReturnError(&error).stringValue
        if let error {
            if error[NSAppleScript.errorNumber] as? Int == -1743 {
                throw ScreenDriverError.toolRejected("Perry needs permission to control Finder. Turn it on in System Settings > Privacy & Security > Automation, then try again.")
            }
            throw ScreenDriverError.toolRejected("Finder didn’t rename it: \(error[NSAppleScript.errorMessage] as? String ?? "unknown error"). I changed nothing I can confirm; look in Finder before trying again.")
        }
        return result
    }
}
