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
        if let seen = await lookNatively(call, bundleID: bundleID, windowTitle: windowTitle, worker: worker, skills: skills, context: context) { return seen }
        if windowTitle == nil { await followFront(bundleID, observations: observations, context: context) }
        let hint = try observations.prepareCapture(runID: context.runID, bundleID: bundleID, windowTitle: windowTitle)
        let resources: Set<BackgroundTaskResource> = bundleID.map { [.application($0.lowercased())] } ?? []

        return try await worker.withWorker(runID: context.runID, resources: resources) { handle in
            let inspection = call == FirstEvidence.call(runID: context.runID, inspection: true)
            let purpose: WindowCapturePurpose = inspection ? .guide
                : call == FirstEvidence.call(runID: context.runID) ? .firstEvidence : .interactive
            let useLive = !inspection && worker.holdsRunWorker(runID: context.runID)
            var content = purpose == .interactive && windowTitle == nil
                ? try await observeSettled(handle, hint: hint, observations: observations, context: context, useLive: useLive)
                : try await observeWindow(worker: handle, hint: hint, observations: observations, runID: context.runID, useLive: useLive, purpose: purpose)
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
            description: "Screenshot the selected window. Returns the image plus its window identity.",
            inputSchema: .object(["type": .string("object"), "properties": .object([:])]),
            surfaces: [.talk, .guide, .agent],
            requiredCapabilities: [.tools, .vision]
        )
    }

    func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
        let observations = worker.observations
        if let seen = await lookNatively(call, worker: worker, context: context) { return seen }
        if worker.holdsRunWorker(runID: context.runID), !observations.isLiveOff(runID: context.runID) {
            return ToolResult(callID: call.id, content: try await observeFront(worker: worker, context: context))
        }
        let hint = try observations.prepareCapture(runID: context.runID)
        return try await worker.withWorker(runID: context.runID) { handle in
            let captured = try await handle.capture(target: hint, purpose: .preview)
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
            description: "Capture a window, cropped to a rect (x, y, w, h in the same screenshot pixels screen.observe reports).",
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

        if let picture = await photograph(rect, bundleID: bundleID, context: context) { return ToolResult(callID: call.id, content: picture) }

        // A picture from before the last action shows what used to be there, and the driver's live view takes a new one fastest.
        if observations.snapshot(runID: context.runID)?.live == nil, worker.holdsRunWorker(runID: context.runID), !observations.isLiveOff(runID: context.runID) {
            if bundleID == nil || bundleID?.caseInsensitiveCompare(observations.target(runID: context.runID)?.bundleID ?? "") == .orderedSame {
                _ = try? await observeFront(worker: worker, context: context)
            }
        }
        if let cached = observations.snapshot(runID: context.runID), !cached.liveDropped,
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
            let captured = try await handle.capture(target: hint, purpose: .preview)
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

    /// The driver's picture can be another size than the one the model saw. Perry's own camera leaves that view, and its pixels, as they were.
    private func photograph(_ rect: CGRect, bundleID: String?, context: ToolContext) async -> [ModelContentPart]? {
        guard !context.unattended, let seen = worker.observations.snapshot(runID: context.runID), let size = seen.imageSize, let bounds = seen.windowBoundsAX,
              let front = await NamedStepsTool.front(nil, context.runID),
              bundleID == nil || bundleID?.caseInsensitiveCompare(front.bundleID ?? "") == .orderedSame,
              seen.window.map({ $0.windowID == front.windowID }) ?? true,
              let (camera, image) = await NamedStepsTool.camera(front, runID: context.runID) else { return nil }
        let window = camera.target, edge = WindowCamera.sizeTolerance
        guard window.windowID == front.windowID, abs(window.width - bounds.width) <= edge, abs(window.height - bounds.height) <= edge,
              let data = ScreenCrop.modelJPEG(image, rect: rect, fittedSize: size) else { return nil }
        PerfMark.write("zoom.photographed", runID: context.runID)
        return [
            .text("\(window.bundleID) — \(window.title) @ (\(rect.minX),\(rect.minY),\(rect.width),\(rect.height)). Actions still take pixels from the whole picture, not from this one."),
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

private struct ClipboardReadExecutor: ToolExecutor {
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
        return .text(call.id, text ?? "(clipboard has no text)")
    }
}

/// The window in front, read and photographed by Perry itself. Starting the driver to do it takes up to a second, and each look through it
/// several times as long. Nil for any other window.
private func lookNatively(
    _ call: ToolCall, bundleID: String? = nil, windowTitle: String? = nil, worker: ToolWorkerContext, skills: AppSkillLibrary? = nil, context: ToolContext
) async -> ToolResult? {
    let errand = worker.observations.errand(runID: context.runID)
    guard context.surface != .guide, !context.unattended, errand.seesPictures,
          call != FirstEvidence.call(runID: context.runID), call != FirstEvidence.call(runID: context.runID, inspection: true) else { return nil }
    let front = await EnvironmentProbe.frontmostTarget(), aimed = worker.observations.target(runID: context.runID)?.bundleID
    guard (bundleID ?? aimed).map({ $0.isEmpty || $0.caseInsensitiveCompare(front.bundleID ?? "") == .orderedSame }) ?? true,
          windowTitle.map({ $0.isEmpty || $0.caseInsensitiveCompare(front.windowTitle ?? "") == .orderedSame }) ?? true || front.windowID == nil,
          // Pointing at things in a conversation goes by the numbers the other way of looking gives them.
          context.surface == .agent || errand.actedAt != nil || front.windowID == nil else { return nil }
    PerfMark.write("observe.native", runID: context.runID)
    var result = await NamedStepsTool(worker: worker).show("", isError: false, wantsNames: true, isLooking: true, call: call, context: context)
    if let skill = skills?.promptContext(for: front.bundleID) { result = ToolResult(callID: call.id, content: result.content + [.text(skill)], isError: result.isError) }
    return result
}

/// Follows the app being worked in to the window it has in front now: the one an earlier look found may have closed since.
private func followFront(_ bundleID: String?, observations: AgentObservationStore, context: ToolContext, within limit: Duration = .milliseconds(1500)) async {
    guard !context.unattended else { return }
    let target = observations.target(runID: context.runID)
    guard let wanted = bundleID ?? target?.bundleID, await EnvironmentProbe.frontmostTarget().bundleID?.caseInsensitiveCompare(wanted) == .orderedSame,
          let front = await NamedStepsTool.front(nil, context.runID, within: limit), front.windowID != target?.windowID else { return }
    observations.setTarget(front, runID: context.runID)
}

/// Looks again when the window changed while it was being looked at, which only means that it hadn't settled.
private func observeSettled(
    _ handle: ScreenWorkerHandle, hint: ScreenTargetHint, observations: AgentObservationStore, context: ToolContext, useLive: Bool
) async throws -> [ModelContentPart] {
    var hint = hint, triesLeft = context.unattended ? 0 : 3
    while true {
        do {
            if useLive, !observations.isLiveOff(runID: context.runID), triesLeft > 0 {
                if let live = try await LiveToolRoute.observe(worker: handle, hint: hint, observations: observations, runID: context.runID) { return live }
                guard !observations.isLiveOff(runID: context.runID), await handle.liveAvailability().isAvailable else {
                    triesLeft = 0
                    continue
                }
            } else {
                return try await observeWindow(worker: handle, hint: hint, observations: observations, runID: context.runID, useLive: useLive)
            }
        } catch let error as ScreenDriverError where triesLeft > 0 && [.noTargetWindow, .targetMismatch, .staleTarget].contains(error) {}
        triesLeft -= 1
        PerfMark.write("observe.again", runID: context.runID)
        try await Task.sleep(for: .milliseconds(120))
        await followFront(hint.bundleID, observations: observations, context: context, within: .milliseconds(200))
        hint = try observations.prepareCapture(runID: context.runID)
    }
}

/// The window in front with its picture, ready to act in.
func observeFront(worker: ToolWorkerContext, context: ToolContext) async throws -> [ModelContentPart] {
    let observations = worker.observations
    await followFront(nil, observations: observations, context: context)
    let hint = try observations.prepareCapture(runID: context.runID)
    return try await worker.withWorker(runID: context.runID) { handle in
        try await observeSettled(handle, hint: hint, observations: observations, context: context, useLive: worker.holdsRunWorker(runID: context.runID))
    }
}

func observeWindow(
    worker: ScreenWorkerHandle, hint: ScreenTargetHint, observations: AgentObservationStore, runID: UUID, useLive: Bool = false,
    purpose: WindowCapturePurpose = .interactive
) async throws -> [ModelContentPart] {
    PerfMark.mark("observe.begin")
    defer { PerfMark.mark("observe.end") }
    if useLive, let live = try await LiveToolRoute.observe(worker: worker, hint: hint, observations: observations, runID: runID) {
        return live
    }
    let captured = try await worker.capture(target: hint, purpose: purpose)
    let window = CGRect(x: captured.target.x, y: captured.target.y, width: captured.target.width, height: captured.target.height)
    let source = captured.screenshotData
    let sourceMIMEType = captured.screenshotMIMEType
    async let fitted = ModelImage.fitting(source, mimeType: sourceMIMEType)
    let elements = observedElements(captured)
    let index = ElementIndex(elements: elements, prefix: observations.nextIDPrefix(runID: runID))
    let image = await fitted
    try Task.checkCancellation()
    let snapshot = AgentObservationStore.Snapshot(
        index: index,
        window: captured.target,
        screenshotData: image.data,
        windowBoundsAX: window,
        imageSize: image.size,
        driverScale: window.width > 0 ? image.sourceWidth / window.width : 1,
        treeComplete: captured.treeComplete,
        sourceScreenshotData: image.sourceWidth > image.size.width ? captured.screenshotData : nil
    )
    // A native guide image has no driver-owned coordinate frame. Require a fresh observation before input.
    if purpose == .guide {
        observations.setTarget(captured.target.hint, runID: runID)
    } else {
        observations.store(snapshot, runID: runID)
    }
    var summary: [String: JSONValue] = [
        "app": .string(captured.target.bundleID),
        "window": .string(captured.target.title),
        "onScreen": .bool(captured.target.isOnScreen),
        "coordinates": .string("x, y, w, h are pixels in the screenshot below, from its top-left corner; ui and zoom tools take the same pixels"),
        "elements": .array(index.entries.map { entry in
            let rect = snapshot.imageRect(fromScreen: entry.element.frame)
            var fields: [String: JSONValue] = [
                "role": .string(entry.element.role),
                "label": .string(entry.element.label),
                "x": .number(rect.origin.x.rounded()),
                "y": .number(rect.origin.y.rounded()),
                "w": .number(rect.width.rounded()),
                "h": .number(rect.height.rounded()),
            ]
            if purpose != .guide { fields["id"] = .string(entry.compactID) }
            if let value = entry.element.value { fields["value"] = .string(String(value.prefix(200))) }
            return .object(fields)
        }),
    ]
    if let age = observations.age(runID: runID) { summary["taken"] = .string(age) }
    if purpose == .guide {
        summary["coordinates"] = .string("Read-only preview. Run screen.observe again before acting or zooming.")
    }
    if !captured.treeComplete {
        summary["complete"] = .string("no: the window's accessibility tree was cut short, so some controls may be missing. Use the screenshot or call screen.observe for a longer inspection.")
    }
    return [
        .text(renderObservation(.object(summary))),
        .image(data: image.data, mimeType: image.mimeType)
    ]
}

func observedElements(_ captured: ScreenCapturedWindow) -> [ObservedElement] {
    let window = CGRect(x: captured.target.x, y: captured.target.y, width: captured.target.width, height: captured.target.height)
    return (captured.accessibilitySnapshotModel?.elements ?? [])
        .filter { $0.sensitivity != .secure }
        .compactMap { element -> ObservedElement? in
            let detail = captured.elementDetails[element.stableID]
            let frame = CGRect(x: element.frame.x, y: element.frame.y, width: element.frame.width, height: element.frame.height)
            let named = !(element.label ?? "").isEmpty || detail?.value != nil
            guard frame.intersects(window), named || !unlabeledContainers.contains(element.rawRole ?? "") else { return nil }
            return ObservedElement(element, windowID: Int(captured.target.windowID), detail: detail)
        }
}

enum ModelImage {
    static let maxLongEdge = 1568.0
    /// Every kilobyte sent keeps the model waiting about a millisecond longer, and small print is still sharp at this quality.
    static let sentQuality: CGFloat = 0.5

    static func fitting(_ data: Data, mimeType: String, maxWidth: Double? = nil) -> (data: Data, mimeType: String, size: CGSize, sourceWidth: Double) {
        guard let result = decodedForModel(data, maxWidth: maxWidth, decodeOriginal: mimeType != "image/jpeg") else {
            return (data, mimeType, .zero, 0)
        }
        guard let image = result.image, let encoded = jpeg(image, quality: sentQuality),
              encoded.count < data.count || CGFloat(image.width) != result.source.width else {
            return (data, mimeType, result.source, result.source.width)
        }
        return (encoded, "image/jpeg", CGSize(width: image.width, height: image.height), result.source.width)
    }

    fileprivate static func decodedForModel(_ data: Data, maxWidth: Double? = nil, decodeOriginal: Bool = true)
        -> (image: CGImage?, source: CGSize)? {
        guard let input = CGImageSourceCreateWithData(data as CFData, nil),
              let properties = CGImageSourceCopyPropertiesAtIndex(input, 0, nil) as? [CFString: Any],
              let width = properties[kCGImagePropertyPixelWidth] as? Int,
              let height = properties[kCGImagePropertyPixelHeight] as? Int,
              width > 0, height > 0 else { return nil }
        let source = CGSize(width: width, height: height)
        let edge = max(source.width, source.height)
        let scale = min(1, maxLongEdge / edge, (maxWidth ?? source.width) / source.width)
        guard scale > 0, scale < 1 || decodeOriginal else { return (nil, source) }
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

    static func limitingLongEdge(_ image: CGImage) -> CGImage {
        let source = CGSize(width: image.width, height: image.height)
        let size = fittedSize(of: source)
        guard size.width < source.width || size.height < source.height,
              let context = CGContext(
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
