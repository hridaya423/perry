import CoreGraphics
import Foundation
import PerryGuide

struct ScreenTargetHint: Sendable, Equatable {
    var bundleID: String?
    var processID: Int32?
    var windowID: Int64?
    var windowTitle: String?
}

struct ScreenWindowTarget: Sendable, Equatable {
    let bundleID: String
    let processID: Int32
    let windowID: Int64
    let title: String
    let x: Double
    let y: Double
    let width: Double
    let height: Double
    var isOnScreen = true

    var hint: ScreenTargetHint { ScreenTargetHint(bundleID: bundleID, processID: processID, windowID: windowID, windowTitle: title) }
    var frame: CGRect { CGRect(x: x, y: y, width: width, height: height) }

    /// Whether this is the same window in the same place.
    func isAt(_ other: ScreenWindowTarget) -> Bool {
        let edge = WindowCamera.sizeTolerance
        return windowID == other.windowID && processID == other.processID && abs(x - other.x) <= edge && abs(y - other.y) <= edge
            && abs(width - other.width) <= edge && abs(height - other.height) <= edge
    }
}

struct ScreenCapturedWindow: Sendable {
    let target: ScreenWindowTarget
    var screenshotData = Data()
    var screenshotMIMEType = "image/jpeg"
    /// Nil when only the picture was asked for.
    let accessibilitySnapshotModel: AXSnapshot?
    var snapshotID: String?
    /// What each control holds, by its id.
    var values: [String: String] = [:]
    var treeComplete = true

    func mentions(_ text: String) -> Bool {
        accessibilitySnapshotModel?.elements.contains { $0.label?.contains(text) == true || values[$0.stableID]?.contains(text) == true } == true
    }
}

enum ScreenError: Error, LocalizedError, Equatable {
    case toolRejected(String)
    case noTargetWindow
    case noScreenshot
    case targetNotFound
    case staleTarget
    case protectedTarget
    case unsupportedAction
    case targetMismatch
    case appBusy
    case windowNotInFront

    var errorDescription: String? {
        switch self {
        case .toolRejected(let detail): detail
        case .noTargetWindow: "I couldn’t tell which window to use. Click the window, then try again."
        case .noScreenshot: "I couldn’t capture that window. Check that Screen Recording is on for Perry."
        case .targetNotFound: "I couldn’t find that control in the window anymore."
        case .staleTarget: "That control changed since I last looked. I need to look again."
        case .protectedTarget: "That window is private, and Perry may only use it once the user agrees."
        case .unsupportedAction: "I can’t do that in this window."
        case .targetMismatch: "The window changed since I made the plan, so I stopped instead of acting on the wrong window."
        case .appBusy: "The app took too long to answer, so I didn’t act. Try again."
        case .windowNotInFront: "Keys only reach the window in front, so I didn’t press them. Bring that window forward, then try again."
        }
    }
}
