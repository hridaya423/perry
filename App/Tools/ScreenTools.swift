import AppKit
import Foundation
import ImageIO
import PerryBrain
import PerryGuide

struct ScreenTools {
    let workers: ScreenWorkerService
    let lease: ForegroundWorkerLease?
    let observations: AgentObservationStore
    var skills: AppSkillLibrary?

    var executors: [any ToolExecutor] {
        let worker = ToolWorkerContext(workers: workers, lease: lease, observations: observations)
        return [
            ScreenObserveExecutor(worker: worker, skills: skills),
            ScreenDesktopExecutor(worker: worker),
            ScreenZoomExecutor(worker: worker),
            ClipboardReadExecutor(),
        ]
    }
}

private struct ScreenObserveExecutor: ToolExecutor {
    let worker: ToolWorkerContext
    let skills: AppSkillLibrary?

    var spec: ToolSpec {
        ToolSpec(
            name: "screen.observe",
            description: "Capture a window's accessibility tree and screenshot. Returns compact element ids for draw/act tools.",
            inputSchema: .object([
                "type": .string("object"),
                "properties": .object([
                    "bundleID": .object(["type": .string("string"), "description": .string("Target app bundle id; defaults to the window captured for this run")]),
                    "windowTitle": .object(["type": .string("string")]),
                    "wholeScreen": .object(["type": .string("boolean"), "description": .string("true to see all of the screen instead: every window, the desktop, the Dock and the menu bar. ui.do then takes places from that picture")]),
                ]),
            ]),
            surfaces: [.talk, .guide, .agent],
            requiredCapabilities: [.tools, .vision]
        )
    }

    func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
        let bundleID = call.arguments["bundleID"]?.stringValue
        let windowTitle = call.arguments["windowTitle"]?.stringValue
        let observations = worker.observations
        if call.arguments["wholeScreen"]?.boolValue == true || bundleID == "com.apple.dock", let seen = try await lookAtScreen(call, worker: worker, context: context) { return seen }
        if let seen = await lookNatively(call, bundleID: bundleID, windowTitle: windowTitle, worker: worker, skills: skills, context: context) { return seen }
        if windowTitle == nil { await followFront(bundleID, observations: observations, context: context) }
        let hint = try observations.prepareCapture(runID: context.runID, bundleID: bundleID, windowTitle: windowTitle)
        let resources: Set<BackgroundTaskResource> = bundleID.map { [.application($0.lowercased())] } ?? []

        return try await worker.withWorker(runID: context.runID, resources: resources) { handle in
            var content: [ModelContentPart]
            do {
                content = windowTitle == nil
                    ? try await observeSettled(handle, hint: hint, observations: observations, context: context)
                    : try await observeWindow(worker: handle, hint: hint, observations: observations, runID: context.runID)
            } catch let error as ScreenError where unseen.contains(error) {
                // An app can go by another id than the model thinks, and a window by another title.
                guard let seen = await lookNatively(call, isAnyWindow: true, worker: worker, skills: skills, context: context) else { throw error }
                return seen.after("Perry can't see \(windowTitle.map { "“\($0)”" } ?? bundleID.map { QuickPick.appName($0) } ?? "that window") now. The window in front instead:")
            }
            if context.surface == .agent,
               let skill = skills?.promptContext(for: observations.snapshot(runID: context.runID)?.window?.bundleID) {
                content.append(.text(skill))
            }
            return ToolResult(callID: call.id, content: content)
        }
    }
}

private struct ScreenDesktopExecutor: ToolExecutor {
    let worker: ToolWorkerContext

    var spec: ToolSpec {
        ToolSpec(
            name: "screen.desktop",
            description: "Screenshot the whole screen: every window, the desktop, the Dock and the menu bar. ui.do then takes places from that picture.",
            inputSchema: .object(["type": .string("object"), "properties": .object(["display": .object(["type": .string("integer"), "description": .string("1 for the first display; defaults to the one in use")])])]),
            surfaces: [.talk, .guide, .agent],
            requiredCapabilities: [.tools, .vision]
        )
    }

    func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
        let observations = worker.observations
        if let seen = try await lookAtScreen(call, worker: worker, context: context) { return seen }
        if let seen = await lookNatively(call, worker: worker, context: context) { return seen }
        let hint = try observations.prepareCapture(runID: context.runID)
        return try await worker.withWorker(runID: context.runID) { handle in
            let captured: ScreenCapturedWindow
            do { captured = try await handle.capture(target: hint, .picture) } catch let error as ScreenError where unseen.contains(error) {
                guard let seen = await lookNatively(call, isAnyWindow: true, worker: worker, context: context) else { throw error }
                return seen
            }
            observations.setTarget(captured.target.hint, runID: context.runID)
            return ToolResult(
                callID: call.id,
                content: [
                    .text("\(captured.target.bundleID) — \(captured.target.title)"),
                    .image(data: captured.screenshotData, mimeType: captured.screenshotMIMEType),
                ]
            )
        }
    }
}

private struct ScreenZoomExecutor: ToolExecutor {
    let worker: ToolWorkerContext

    var spec: ToolSpec {
        ToolSpec(
            name: "screen.zoom",
            description: "Capture a window, cropped to a rect (x, y, w, h in the numbers of the latest picture).",
            descriptionInWords: "Capture part of a window larger (x, y, w, h from 0 to 1000 across and down the latest picture), to read what is too small in it. Not for finding where something is: ui.do finds that itself from what you say you see.",
            inputSchema: .object([
                "type": .string("object"),
                "properties": .object([
                    "bundleID": .object(["type": .string("string")]),
                    "x": .object(["type": .string("number")]),
                    "y": .object(["type": .string("number")]),
                    "w": .object(["type": .string("number")]),
                    "h": .object(["type": .string("number")]),
                ]),
                "required": .array([.string("x"), .string("y"), .string("w"), .string("h")]),
            ]),
            surfaces: [.talk, .guide, .agent],
            requiredCapabilities: [.tools, .vision]
        )
    }

    func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
        let args = call.arguments
        guard let x = args["x"]?.doubleValue, let y = args["y"]?.doubleValue,
              let w = args["w"]?.doubleValue, let h = args["h"]?.doubleValue, w > 0, h > 0 else {
            return .text(call.id, "screen.zoom: needs positive x, y, w, h", isError: true)
        }
        let rect = CGRect(x: x, y: y, width: w, height: h)
        let bundleID = args["bundleID"]?.stringValue
        let observations = worker.observations
        let looks = observations.lookedClosely(at: rect, runID: context.runID)
        if looks > 2 {
            PerfMark.write("zoom.repeated", runID: context.runID)
            var result = ToolResult.text(call.id, "You have seen this part twice since your last step, and nothing has been done to it since. Do the next step with what it showed, or if nothing is left to do, tell the user how it turned out, without a tool.", isError: true)
            result.isStuck = looks > 3
            return result
        }

        if bundleID == nil, let screen = observations.errand(runID: context.runID).wholeScreen, let look = try? await WholeScreen.look(at: screen, places: .pixels),
           let data = ScreenCrop.modelJPEG(look.image, rect: rect, fittedSize: screen.size) {
            return ToolResult(callID: call.id, content: [
                .text("The whole screen @ (\(x),\(y),\(w),\(h)). Actions still take places from the whole picture, not from this one."), .image(data: data, mimeType: "image/jpeg"),
            ])
        }
        if let picture = await photograph(rect, bundleID: bundleID, context: context) { return ToolResult(callID: call.id, content: picture) }

        if let cached = observations.snapshot(runID: context.runID), !cached.isStale,
           let shot = cached.sourceScreenshotData ?? cached.screenshotData,
           let window = cached.window,
           bundleID == nil || bundleID!.caseInsensitiveCompare(window.bundleID) == .orderedSame,
           let data = ScreenCrop.modelJPEG(shot, rect: rect, fittedSize: cached.imageSize) {
            return ToolResult(
                callID: call.id,
                content: [
                    .text("\(window.bundleID) — \(window.title) @ (\(x),\(y),\(w),\(h)) [cached capture]"),
                    .image(data: data, mimeType: "image/jpeg"),
                ]
            )
        }

        let hint = try observations.prepareCapture(runID: context.runID, bundleID: bundleID)
        let resources: Set<BackgroundTaskResource> = bundleID.map { [.application($0.lowercased())] } ?? []

        return try await worker.withWorker(runID: context.runID, resources: resources) { handle in
            let captured = try await handle.capture(target: hint, .picture)
            observations.setTarget(captured.target.hint, runID: context.runID)
            guard let data = ScreenCrop.modelJPEG(captured.screenshotData, rect: rect) else {
                return .text(call.id, "screen.zoom: could not crop capture", isError: true)
            }
            return ToolResult(
                callID: call.id,
                content: [
                    .text("\(captured.target.bundleID) — \(captured.target.title) @ (\(x),\(y),\(w),\(h))"),
                    .image(data: data, mimeType: "image/jpeg"),
                ]
            )
        }
    }

    /// The part asked for as it is now. The picture the model takes its pixels from stays the one it was given.
    private func photograph(_ rect: CGRect, bundleID: String?, context: ToolContext) async -> [ModelContentPart]? {
        guard !context.unattended, let seen = worker.observations.snapshot(runID: context.runID), let size = seen.imageSize, let bounds = seen.windowBoundsAX,
              let front = await WindowLook.front(nil, context.runID),
              bundleID == nil || bundleID?.caseInsensitiveCompare(front.bundleID ?? "") == .orderedSame,
              seen.window.map({ $0.windowID == front.windowID }) ?? true,
              let (camera, image) = await NamedStepsTool.camera(front, runID: context.runID) else { return nil }
        let window = camera.target, edge = WindowCamera.sizeTolerance
        guard window.windowID == front.windowID, abs(window.width - bounds.width) <= edge, abs(window.height - bounds.height) <= edge,
              let data = ScreenCrop.modelJPEG(image, rect: rect, fittedSize: size) else { return nil }
        PerfMark.write("zoom.photographed", runID: context.runID)
        return [
            .text("\(window.bundleID) — \(window.title) @ (\(rect.minX),\(rect.minY),\(rect.width),\(rect.height)). Actions still take places from the whole picture, not from this one."),
            .image(data: data, mimeType: "image/jpeg"),
        ]
    }
}

enum ScreenCrop {
    /// `rect` is in the pixels of the fitted image the model saw. The crop is taken from `data` at its own
    /// resolution, so a small region of a downscaled capture comes back sharper than the fitted image showed it.
    /// `fittedSize` defaults to the size `ModelImage.fitting` gives `data`.
    static func modelJPEG(_ data: Data, rect: CGRect, fittedSize: CGSize? = nil) -> Data? {
        guard let input = CGImageSourceCreateWithData(data as CFData, nil),
              let image = CGImageSourceCreateImageAtIndex(input, 0, nil) else { return nil }
        return modelJPEG(image, rect: rect, fittedSize: fittedSize)
    }

    static func modelJPEG(_ image: CGImage, rect: CGRect, fittedSize: CGSize? = nil) -> Data? {
        let source = CGSize(width: image.width, height: image.height)
        var fitted = ModelImage.fittedSize(of: source)
        if let fittedSize, fittedSize.width >= 1, fittedSize.height >= 1 { fitted = fittedSize }
        let region = CGRect(
            x: rect.minX * source.width / fitted.width, y: rect.minY * source.height / fitted.height,
            width: rect.width * source.width / fitted.width, height: rect.height * source.height / fitted.height
        ).integral
        guard let crop = image.cropping(to: region) else { return nil }
        return ModelImage.jpeg(ModelImage.limitingLongEdge(crop), quality: 0.8)
    }

    static func jpeg(_ data: Data, rectInWindowPoints rect: CGRect, windowSizePoints: CGSize) -> Data? {
        guard let input = CGImageSourceCreateWithData(data as CFData, nil),
              let image = CGImageSourceCreateImageAtIndex(input, 0, nil) else { return nil }
        let scale = windowSizePoints.width > 0 ? CGFloat(image.width) / windowSizePoints.width : 1
        let pixel = CGRect(
            x: rect.origin.x * scale, y: rect.origin.y * scale,
            width: rect.width * scale, height: rect.height * scale
        ).integral
        guard pixel.width > 0, pixel.height > 0,
              let cropped = image.cropping(to: pixel) else { return nil }
        return ModelImage.jpeg(cropped, quality: 0.8)
    }
}

struct ClipboardReadExecutor: ToolExecutor {
    var spec: ToolSpec {
        ToolSpec(
            name: "clipboard.read",
            description: "Read the current clipboard text.",
            inputSchema: .object(["type": .string("object"), "properties": .object([:])]),
            surfaces: [.talk, .guide, .agent]
        )
    }

    func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
        let text = await MainActor.run { NSPasteboard.general.string(forType: .string) }
        return .text(call.id, text.map { Self.told($0) } ?? "(clipboard has no text)")
    }

    static func told(_ text: String) -> String {
        let limit = MCPServer.maximumResultCharacters
        guard text.utf16.count > limit else { return text }
        var kept = text.utf16.prefix(limit)
        // Half of an emoji is not a character.
        if let last = kept.last, UTF16.isLeadSurrogate(last) { kept = kept.dropLast() }
        return "clipboard: truncated at \(limit) chars\n" + String(decoding: kept, as: UTF16.self)
    }
}

/// What the window in front can stand in for: there is nothing to see where the model looked.
private let unseen: [ScreenError] = [.noTargetWindow, .noScreenshot, .appBusy, .targetMismatch, .staleTarget]

private extension ToolResult {
    func after(_ note: String) -> ToolResult { ToolResult(callID: callID, content: [.text(note)] + content, isError: isError) }
}

/// The window in front, by name and in a picture. Nil for any other window.
/// Nil where Perry is only pointing things out in one window, or works behind the user's back.
private func lookAtScreen(_ call: ToolCall, worker: ToolWorkerContext, context: ToolContext) async throws -> ToolResult? {
    guard context.surface != .guide, !context.unattended, worker.observations.errand(runID: context.runID).seesPictures else { return nil }
    let look = try await WholeScreen.look(display: call.arguments["display"]?.doubleValue.map { Int($0) }, places: worker.observations.errand(runID: context.runID).places)
    guard let data = await ModelImage.encoded(ModelImage.limitingLongEdge(look.image), quality: 0.6) else { return nil }
    worker.observations.saw(look.screen, runID: context.runID)
    PerfMark.write("observe.whole_screen", runID: context.runID)
    return ToolResult(callID: call.id, content: [.text(look.told + (worker.observations.age(runID: context.runID).map { "\nTaken \($0)." } ?? "")), .image(data: data, mimeType: "image/jpeg")])
}

private func lookNatively(
    _ call: ToolCall, bundleID: String? = nil, windowTitle: String? = nil, isAnyWindow: Bool = false, worker: ToolWorkerContext, skills: AppSkillLibrary? = nil, context: ToolContext
) async -> ToolResult? {
    let errand = worker.observations.errand(runID: context.runID)
    guard context.surface != .guide, !context.unattended, errand.seesPictures else { return nil }
    let front = EnvironmentProbe.frontmostTarget(), aimed = worker.observations.target(runID: context.runID)?.bundleID
    guard isAnyWindow || (bundleID ?? aimed).map({ $0.isEmpty || $0.caseInsensitiveCompare(front.bundleID ?? "") == .orderedSame }) ?? true,
          windowTitle.map({ $0.isEmpty || $0.caseInsensitiveCompare(front.windowTitle ?? "") == .orderedSame }) ?? true || front.windowID == nil,
          // Pointing at things in a conversation goes by the ids the other way of looking gives them.
          isAnyWindow || context.surface == .agent || errand.actedAt != nil || front.windowID == nil else { return nil }
    PerfMark.write("observe.native", runID: context.runID)
    var result = await NamedStepsTool(worker: worker).show(call: call, context: context)
    if let skill = skills?.promptContext(for: front.bundleID) { result = ToolResult(callID: call.id, content: result.content + [.text(skill)], isError: result.isError) }
    return result
}

/// Follows the app being worked in to the window it has in front now: the one an earlier look found may have closed since.
private func followFront(_ bundleID: String?, observations: AgentObservationStore, context: ToolContext, within limit: Duration = .milliseconds(1500)) async {
    guard !context.unattended else { return }
    let target = observations.target(runID: context.runID)
    guard let wanted = bundleID ?? target?.bundleID, EnvironmentProbe.frontmostTarget().bundleID?.caseInsensitiveCompare(wanted) == .orderedSame,
          let front = await WindowLook.front(nil, context.runID, within: limit), front.windowID != target?.windowID else { return }
    observations.setTarget(front, runID: context.runID)
}

/// Looks again when the window changed while it was being looked at, which only means that it hadn't settled.
private func observeSettled(_ handle: ScreenWorkerHandle, hint: ScreenTargetHint, observations: AgentObservationStore, context: ToolContext) async throws -> [ModelContentPart] {
    var hint = hint, triesLeft = context.unattended ? 0 : 3
    while true {
        do {
            return try await observeWindow(worker: handle, hint: hint, observations: observations, runID: context.runID)
        } catch let error as ScreenError where triesLeft > 0 && [.noTargetWindow, .targetMismatch, .staleTarget].contains(error) {}
        triesLeft -= 1
        PerfMark.write("observe.again", runID: context.runID)
        try await Task.sleep(for: .milliseconds(120))
        await followFront(hint.bundleID, observations: observations, context: context, within: .milliseconds(200))
        hint = try observations.prepareCapture(runID: context.runID)
    }
}

func observeWindow(worker: ScreenWorkerHandle, hint: ScreenTargetHint, observations: AgentObservationStore, runID: UUID) async throws -> [ModelContentPart] {
    PerfMark.mark("observe.begin")
    defer { PerfMark.mark("observe.end") }
    let captured = try await worker.capture(target: hint)
    let window = captured.target.frame, source = captured.screenshotData
    let sourceMIMEType = captured.screenshotMIMEType
    async let fitted = ModelImage.fitting(source, mimeType: sourceMIMEType)
    let elements = observedElements(captured)
    let index = ElementIndex(elements: elements, prefix: observations.nextIDPrefix(runID: runID))
    let image = await fitted
    try Task.checkCancellation()
    let places = observations.errand(runID: runID).places
    let snapshot = AgentObservationStore.Snapshot(
        index: index,
        window: captured.target,
        screenshotData: image.data,
        windowBoundsAX: window,
        imageSize: places.size(of: image.size),
        treeComplete: captured.treeComplete,
        sourceScreenshotData: image.sourceWidth > image.size.width ? captured.screenshotData : nil
    )
    observations.store(snapshot, runID: runID)
    let isAside = isInStrip(captured)
    var summary: [String: JSONValue] = [
        "app": .string(captured.target.bundleID),
        "window": .string(captured.target.title),
        "onScreen": .bool(captured.target.isOnScreen),
        "coordinates": .string("x, y, w, h are \(places == .pixels ? "pixels in the screenshot below" : "from 0 to 1000 across and down the screenshot below"), from its top-left corner; \(places == .words ? "screen.zoom takes the same, and ui.do takes names or \(places.told)" : "ui.do and screen.zoom take the same")"),
        "elementColumns": .array((isAside ? ["id", "role", "label", "value"] : ["id", "role", "label", "x", "y", "w", "h", "value"]).map(JSONValue.string)),
        "elements": .array(index.entries.map { entry in
            var row: [JSONValue] = [.string(entry.compactID), .string(entry.element.role), .string(entry.element.label)]
            if !isAside {
                let rect = snapshot.imageRect(fromScreen: entry.element.frame)
                row += [.number(rect.origin.x.rounded()), .number(rect.origin.y.rounded()), .number(rect.width.rounded()), .number(rect.height.rounded())]
            }
            if let value = entry.element.value, value != entry.element.label { row.append(.string(String(value.prefix(2000)))) }
            return .array(row)
        }),
    ]
    if let age = observations.age(runID: runID) { summary["taken"] = .string(age) }
    if !captured.treeComplete {
        summary["complete"] = .string("no: the window's accessibility tree was cut short, so some controls may be missing. Use the screenshot or call screen.observe for a longer inspection.")
    }
    return [.text(renderObservation(.object(summary)))] + (image.data.isEmpty ? [] : [.image(data: image.data, mimeType: image.mimeType)])
}

/// Stage Manager shows a window as a small picture at the side, while its app goes on saying where everything is in the whole one.
private func isInStrip(_ captured: ScreenCapturedWindow) -> Bool {
    let window = captured.target.frame, elements = captured.accessibilitySnapshotModel?.elements ?? []
    return !elements.isEmpty && elements.count { CGRect(x: $0.frame.x, y: $0.frame.y, width: $0.frame.width, height: $0.frame.height).intersects(window) } * 3 < elements.count
}

func observedElements(_ captured: ScreenCapturedWindow) -> [ObservedElement] {
    let window = captured.target.frame, isAside = isInStrip(captured)
    return (captured.accessibilitySnapshotModel?.elements ?? [])
        .filter { $0.sensitivity != .secure }
        .compactMap { element -> ObservedElement? in
            let value = captured.values[element.stableID]
            let frame = CGRect(x: element.frame.x, y: element.frame.y, width: element.frame.width, height: element.frame.height)
            let named = !(element.label ?? "").isEmpty || value != nil
            guard isAside || frame.intersects(window), named || !unlabeledContainers.contains(element.rawRole ?? "") else { return nil }
            return ObservedElement(element, windowID: Int(captured.target.windowID), value: value)
        }
}

enum ModelImage {
    static let maxLongEdge = 1568.0
    /// Pixels to a point. Models find small things in a picture this large far more often than in one of a pixel to a point, even
    /// where the screen has no more detail to give.
    static let sharpness = 1.5
    /// Every kilobyte sent keeps the model waiting about a millisecond longer, and small print is still sharp at this quality.
    static let sentQuality: CGFloat = 0.5

    static func fitting(_ data: Data, mimeType: String, width: Double? = nil) -> (data: Data, mimeType: String, size: CGSize, sourceWidth: Double) {
        guard let result = decodedForModel(data, width: width, decodeOriginal: mimeType != "image/jpeg") else {
            return (data, mimeType, .zero, 0)
        }
        guard let image = result.image, let encoded = jpeg(image, quality: sentQuality),
              encoded.count < data.count || CGFloat(image.width) != result.source.width else {
            return (data, mimeType, result.source, result.source.width)
        }
        return (encoded, "image/jpeg", CGSize(width: image.width, height: image.height), result.source.width)
    }

    fileprivate static func decodedForModel(_ data: Data, width wanted: Double? = nil, decodeOriginal: Bool = true)
        -> (image: CGImage?, source: CGSize)? {
        guard let input = CGImageSourceCreateWithData(data as CFData, nil),
              let properties = CGImageSourceCopyPropertiesAtIndex(input, 0, nil) as? [CFString: Any],
              let width = properties[kCGImagePropertyPixelWidth] as? Int,
              let height = properties[kCGImagePropertyPixelHeight] as? Int,
              width > 0, height > 0 else { return nil }
        let source = CGSize(width: width, height: height)
        let edge = max(source.width, source.height)
        let scale = min(maxLongEdge / edge, (wanted ?? source.width) / source.width)
        guard scale > 0, scale != 1 || decodeOriginal else { return (nil, source) }
        let size = CGSize(width: max(1, (source.width * scale).rounded()), height: max(1, (source.height * scale).rounded()))
        let factor = [8, 4, 2].first { scale <= 1 / Double($0) } ?? 1
        let options: [CFString: Any] = [kCGImageSourceSubsampleFactor: factor]
        guard var image = CGImageSourceCreateImageAtIndex(input, 0, options as CFDictionary) else {
            return (nil, source)
        }
        if image.width != Int(size.width) || image.height != Int(size.height) {
            guard let context = CGContext(
                data: nil, width: Int(size.width), height: Int(size.height), bitsPerComponent: 8, bytesPerRow: 0,
                space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue
            ) else { return (nil, source) }
            context.interpolationQuality = .high
            context.draw(image, in: CGRect(origin: .zero, size: size))
            guard let scaled = context.makeImage() else { return (nil, source) }
            image = scaled
        }
        return (image, source)
    }

    static func fittedSize(of source: CGSize) -> CGSize {
        let scale = min(1, maxLongEdge / max(source.width, source.height))
        return CGSize(width: max(1, (source.width * scale).rounded()), height: max(1, (source.height * scale).rounded()))
    }

    /// The picture of a window this many points wide.
    static func fitted(_ image: CGImage, showing width: Double) -> CGImage {
        let long = Double(max(image.width, image.height)), wanted = min(maxLongEdge, long * width * sharpness / Double(max(image.width, 1)))
        guard wanted > long else { return limitingLongEdge(image) }
        return drawn(image, CGSize(width: (Double(image.width) * wanted / long).rounded(), height: (Double(image.height) * wanted / long).rounded()))
    }

    static func limitingLongEdge(_ image: CGImage) -> CGImage {
        let size = fittedSize(of: CGSize(width: image.width, height: image.height))
        return Int(size.width) < image.width || Int(size.height) < image.height ? drawn(image, size) : image
    }

    private static func drawn(_ image: CGImage, _ size: CGSize) -> CGImage {
        guard let context = CGContext(
            data: nil, width: Int(size.width), height: Int(size.height), bitsPerComponent: 8, bytesPerRow: 0,
            space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue
        ) else { return image }
        context.interpolationQuality = .high
        context.draw(image, in: CGRect(origin: .zero, size: size))
        return context.makeImage() ?? image
    }

    @concurrent static func encoded(_ image: CGImage, quality: CGFloat) async -> Data? { jpeg(image, quality: quality) }

    static func jpeg(_ image: CGImage, quality: CGFloat) -> Data? {
        let jpeg = NSMutableData()
        guard let destination = CGImageDestinationCreateWithData(jpeg, "public.jpeg" as CFString, 1, nil) else { return nil }
        CGImageDestinationAddImage(destination, image, [kCGImageDestinationLossyCompressionQuality: quality] as CFDictionary)
        guard CGImageDestinationFinalize(destination) else { return nil }
        return jpeg as Data
    }
}

private let unlabeledContainers: Set<String> = [
    "AXRow", "AXCell", "AXList", "AXGroup", "AXScrollArea", "AXSplitGroup", "AXLayoutArea", "AXLayoutItem", "AXColumn",
]

private func renderObservation(_ value: JSONValue) -> String {
    let encoder = JSONEncoder()
    encoder.outputFormatting = [.sortedKeys]
    guard let data = try? encoder.encode(value),
          let string = String(data: data, encoding: .utf8) else { return "{}" }
    return string
}
