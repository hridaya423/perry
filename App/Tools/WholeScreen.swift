import AppKit
import PerryBrain
import PerryCore
import ScreenCaptureKit

/// Everything on one display: every window, the desktop, the Dock and the menu bar. What only the user may see is left out.
/// Perry works in one window at a time, so nothing else shows it what lies between them.
struct WholeScreen: Sendable {
    let frame: CGRect
    /// The size of the picture the model takes its places from.
    let size: CGSize
    /// A step went by it, so what came of that step is only sure to be seen on the whole screen.
    var isUsed = false
    /// The app in front when it was taken.
    var front: String?

    struct Look {
        let image: CGImage, screen: WholeScreen, told: String
    }

    /// The display with the menu bar, before there is a picture of it.
    static var main: WholeScreen? {
        let display = CGMainDisplayID(), frame = CGDisplayBounds(display)
        guard let mode = CGDisplayCopyDisplayMode(display), frame.width > 0 else { return nil }
        return WholeScreen(frame: frame, size: ModelImage.fittedSize(of: CGSize(width: mode.pixelWidth, height: mode.pixelHeight)))
    }

    static func look(display number: Int? = nil, at known: WholeScreen? = nil, places: Places) async throws -> Look {
        guard CGPreflightScreenCaptureAccess(), let content = try? await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true), !content.displays.isEmpty else { throw ScreenError.noScreenshot }
        let front = EnvironmentProbe.frontmostTarget().windowID.flatMap { id in content.windows.first { Int64($0.windowID) == id } }
        let display = known.flatMap { known in content.displays.first { $0.frame == known.frame } } ?? number.flatMap { content.displays.indices.contains($0 - 1) ? content.displays[$0 - 1] : nil }
            ?? front.flatMap { window in content.displays.first { $0.frame.contains(CGPoint(x: window.frame.midX, y: window.frame.midY)) } } ?? content.displays[0]
        let ours = ProcessInfo.processInfo.processIdentifier, trust = TrustGuard()
        let hidden = content.windows.filter { window in
            guard let app = window.owningApplication else { return false }
            return app.processID == ours || trust.isWindowBlocked(WindowContext(appBundleID: app.bundleIdentifier, title: window.title ?? ""))
        }
        let filter = SCContentFilter(display: display, excludingWindows: hidden), settings = SCStreamConfiguration(), scale = Double(filter.pointPixelScale)
        (settings.width, settings.height) = (Int(display.frame.width * scale), Int(display.frame.height * scale))
        settings.showsCursor = false
        guard let image = try? await SCScreenshotManager.captureImage(contentFilter: filter, configuration: settings) else { throw ScreenError.noScreenshot }
        let screen = WholeScreen(frame: display.frame, size: places.size(of: ModelImage.fittedSize(of: CGSize(width: image.width, height: image.height))), front: EnvironmentProbe.frontmostTarget().bundleID)
        let left = Set(hidden.map(\.windowID)), shown = content.windows.filter { $0.windowLayer == 0 && $0.frame.intersects(display.frame) && $0.frame.width > 60 && $0.frame.height > 60 && !left.contains($0.windowID)
            && $0.owningApplication.flatMap { NSRunningApplication(processIdentifier: $0.processID) }?.activationPolicy == .regular }
        let others = hidden.compactMap(\.owningApplication).filter { $0.processID != ours }, isAsking = others.contains { TrustGuard.systemPromptBundleIDs.contains($0.bundleIdentifier.lowercased()) }
        let kept = Set(others.filter { !TrustGuard.systemPromptBundleIDs.contains($0.bundleIdentifier.lowercased()) }.map(\.applicationName)).sorted()
        return Look(image: image, screen: screen, told: "The whole screen\(content.displays.count > 1 ? ", display \((content.displays.firstIndex { $0.displayID == display.displayID } ?? 0) + 1) of \(content.displays.count)" : ""). click, hover, drag, scroll and screen.zoom take \(places.told) until you are given a picture of a window."
            + (shown.isEmpty ? "" : "\nWindows: " + shown.prefix(30).map { window in
                let name = window.owningApplication?.applicationName ?? "", place = screen.place(window.frame)
                return "\(name)\(window.title.map { $0.isEmpty ? "" : ", “\($0)”" } ?? "") at \(Int(place.minX)),\(Int(place.minY)) to \(Int(place.maxX)),\(Int(place.maxY))"
            }.joined(separator: " | "))
            + (kept.isEmpty ? "" : "\nLeft out, because only the user may see it: \(kept.joined(separator: ", "))")
            + (isAsking ? "\nmacOS is asking the user something too, which is for them alone to answer. It isn't in the picture." : ""))
    }

    /// What a step that went by it has led to.
    static func outcome(of screen: WholeScreen, observations: AgentObservationStore, runID: UUID) async -> [ModelContentPart]? {
        // A menu fades in, and nothing says when it is there.
        if let acted = observations.errand(runID: runID).actedAt { try? await Task.sleep(until: acted + .milliseconds(250)) }
        guard let look = try? await look(at: screen, places: observations.errand(runID: runID).places), let data = await ModelImage.encoded(ModelImage.limitingLongEdge(look.image), quality: 0.6) else { return nil }
        observations.saw(look.screen, runID: runID)
        return [.text("this is the whole screen, taken \(observations.age(runID: runID) ?? "just now"). If it shows the work done, answer now without looking again. If not, click takes \(observations.errand(runID: runID).places.told). screen.observe shows only the window in front."), .image(data: data, mimeType: "image/jpeg")]
    }

    func point(_ place: CGPoint) -> CGPoint { place.moved(from: CGRect(origin: .zero, size: size), to: frame) }

    func place(_ rect: CGRect) -> CGRect { rect.intersection(frame).moved(from: frame, to: CGRect(origin: .zero, size: size)) }

    /// The app whose window is at this point, and what the thing there is called.
    static func owner(at point: CGPoint) -> String? { window(at: point).bundleID }

    private static func window(at point: CGPoint) -> (bundleID: String?, title: String) {
        let ours = ProcessInfo.processInfo.processIdentifier
        func owner(_ window: [String: Any]) -> String? { (window[kCGWindowOwnerPID as String] as? pid_t).flatMap { NSRunningApplication(processIdentifier: $0)?.bundleIdentifier } }
        let here = (WindowList.copy([.optionOnScreenOnly]) ?? []).filter {
            $0[kCGWindowOwnerPID as String] as? pid_t != ours && ($0[kCGWindowBounds as String] as? NSDictionary).flatMap { CGRect(dictionaryRepresentation: $0) }?.contains(point) == true
        }
        // What macOS asks floats above the windows, and is only ever answered by the user.
        let first = here.first { $0[kCGWindowLayer as String] as? Int == 0 || owner($0).map(TrustGuard().isAppBlocked) == true }
        return (first.flatMap(owner), first?[kCGWindowName as String] as? String ?? "")
    }

    private static func thing(at point: CGPoint) -> (bundleID: String?, title: String, name: String?) {
        let (bundleID, title) = window(at: point)
        let pid = bundleID.flatMap { NSRunningApplication.runningApplications(withBundleIdentifier: $0).first?.processIdentifier }
        let hit = AXQuery.anything(at: point, orIn: pid)
        let name = hit.flatMap { hit in [kAXTitleAttribute, kAXDescriptionAttribute].lazy.compactMap { AXQuery.string(hit, $0) }.first { !$0.isEmpty } }
        return (bundleID, title, name)
    }

    /// With the real pointer, which is all that the desktop, the Dock and the menu bar go by.
    func run(_ spot: Spot, worker: ToolWorkerContext, onActuation: (@Sendable (CGPoint, String?) -> Void)?, context: ToolContext) async throws -> String {
        guard let start = spot.point.map(point), let held = Keys.flags(spot.held) else { throw NamedStepsTool.Stopped(reason: "that needs a place in the picture of the whole screen.", needsPicture: true) }
        let runID = context.runID, end = spot.end.map(point)
        // An app opened since then has places of its own, and the model has no picture of it to take them from.
        if !isUsed, let front, let now = EnvironmentProbe.frontmostTarget().bundleID, now != front, case let there = Self.window(at: start).bundleID, let there, there != now {
            worker.observations.forgetScreen(runID: runID)
            PerfMark.write("steps.screen_was_before", runID: runID)
            throw NamedStepsTool.Stopped(reason: "that place is in \(QuickPick.appName(there)), and your picture of the whole screen is from before \(QuickPick.appName(now)) came to the front. Take the place from this picture of \(QuickPick.appName(now)).", needsPicture: true)
        }
        for place in [start, end].compactMap(\.self) {
            let thing = Self.thing(at: place)
            if let bundleID = thing.bundleID, TrustGuard().isWindowBlocked(WindowContext(appBundleID: bundleID, title: thing.title)) {
                guard await Leave.letIn(bundleID, name: thing.title.isEmpty ? nil : thing.title, context: context) else { throw NamedStepsTool.Stopped(reason: "\(QuickPick.appName(bundleID)) is there, and only the user may use it.") }
            }
            if spot.action != .hover, spot.action != .scroll, let name = thing.name { try await worker.leave(toPress: name, in: thing.bundleID, context: context) }
        }
        await VerifiedAXSession.userLetsGo()
        let copies = Copied.count
        try await worker.withWorker(runID: runID, resources: []) { _ in
            try await context.checkContinuation()
            onActuation?(start, nil)
            switch spot.action {
            case .hover: await RealPointer.rest(at: start)
            case .scroll: await RealPointer.scroll(at: start, .init(direction: .init(rawValue: spot.direction ?? "down") ?? .down, lines: spot.lines))
            case .drag:
                try await Drag.sendWithPointer(from: start, to: end ?? start, held: held)
                if let end { onActuation?(end, nil) }
            case .click, .doubleclick, .tripleclick, .rightclick, .chase:
                let times = switch spot.action { case .doubleclick: 2; case .tripleclick: 3; case .chase: min(max(spot.amount ?? 20, 1), Chase.maxClicks); default: 1 }
                try await RealPointer.click(at: start, times: times, held: held, button: spot.action == .rightclick ? .right : .left)
            }
        }
        let copied = await Copied.note(since: copies, within: .milliseconds(worker.observations.errand(runID: runID).done.last?.hasPrefix("Pressed ") == true ? 800 : 250))
        var used = self
        used.isUsed = true
        worker.observations.saw(used, runID: runID)
        worker.observations.acted(runID: runID)
        SharedLook.forget()
        PerfMark.write("steps.whole_screen", runID: runID)
        if spot.action == .rightclick, let choices = await MenuChoice.opened(at: start, pid: nil) {
            worker.observations.menuOpened(at: start, runID: runID)
            return "\(spot.receipt.dropLast()). Its menu opened: \(MenuChoice.told(choices)). Press one by name."
        }
        return spot.receipt + copied
    }
}

/// Nothing in any window shows that something was copied.
enum Copied {
    static var count: Int { NSPasteboard.general.changeCount }

    struct Lost: ToolEffectError, LocalizedError {
        let needsReconciliation = false
        let blockedReason: String?
        var errorDescription: String? { blockedReason }

        static let changedDocument = Lost(blockedReason: "The file changed since I found it. Check which document to use.")
        static let wrongSource = Lost(blockedReason: "I couldn’t verify the requested document and selection. Nothing was pasted.")
        static let changedSelection = Lost(blockedReason: "The selection changed or the destination couldn’t accept it. Nothing was pasted.")
        static let missing = Lost(blockedReason: "Copy didn’t put anything new on the clipboard. I stopped before pasting.")
        static let replaced = Lost(blockedReason: "The clipboard changed after Copy. I stopped before pasting.")
    }

    static func note(since before: Int, within limit: Duration) async -> String {
        await change(since: before, within: limit)?.note ?? ""
    }

    static func change(since before: Int, within limit: Duration) async -> (version: Int, note: String)? {
        let deadline = ContinuousClock.now + limit
        repeat {
            let version = count
            if version != before, let types = NSPasteboard.general.types, !types.isEmpty, count == version {
                let isPicture = types.contains(where: { [.png, .tiff].contains($0) }) && !types.contains(.string)
                return (version, " \(isPicture ? "A picture" : "Something new") is on the clipboard now.")
            }
            guard ContinuousClock.now < deadline, !Task.isCancelled else { return nil }
            try? await Task.sleep(for: .milliseconds(8))
        } while !Task.isCancelled
        return nil
    }
}
