import CoreGraphics
import Foundation
import PerryBrain
import PerryCore
import PerryGuide

/// The picture that goes with an answer. It is taken while the words are still being read.
extension NamedStepsTool {
    private static let replyTime: Duration = .milliseconds(100)

    /// A window that is still opening moves under the camera.
    static func camera(_ front: ScreenTargetHint, runID: UUID) async -> (WindowCamera, CGImage)? {
        var front = front, isFound = false
        for _ in 0..<8 where !Task.isCancelled {
            let window = VerifiedAXSession.frontTarget(front)
            isFound = window != nil
            if let window, let camera = try? await WindowCamera.open(window), let shot = await camera.shot() { return (camera, shot) }
            try? await Task.sleep(for: .milliseconds(25))
            front = EnvironmentProbe.frontmostTarget()
        }
        PerfMark.write(isFound ? "do.no_photograph" : "do.no_window_to_photograph", runID: runID)
        return nil
    }

    struct Shot: Sendable {
        let snapshot: AgentObservationStore.Snapshot
        let taken: ContinuousClock.Instant
        let sent: Data
        let pixels: WindowEyes.Pixels?
    }

    /// The picture as it was at once, and as it was when the window had stopped changing. They are the same one where nothing changed.
    struct Exposure {
        let first: AsyncStream<Shot>
        let shot: Task<Shot?, Never>
    }

    func expose(_ runID: UUID) -> Exposure {
        let (first, taken) = AsyncStream<Shot>.makeStream()
        return Exposure(first: first, shot: Task {
            defer { taken.finish() }
            return await photograph(runID) { taken.yield($0) }
        })
    }

    func photograph(_ runID: UUID, isFrozen: Bool = false, first tell: (@Sendable (Shot) -> Void)? = nil) async -> Shot? {
        PerfMark.write("do.looked", runID: runID)
        let actedAt = worker.observations.errand(runID: runID).actedAt
        if !isFrozen, let pid = worker.observations.target(runID: runID)?.processID { await Keys.awaken(pid, orDrawnSince: actedAt) }
        PerfMark.write("do.awake", runID: runID)
        guard let front = await WindowLook.front(nil, runID), let (camera, first) = await Self.camera(front, runID: runID) else { return nil }
        // An app needs a moment to show what it was told, and a window that hasn't started to change looks just as still as one that is done.
        if let acted = actedAt { try? await Task.sleep(until: acted + Self.replyTime) }
        PerfMark.write("do.focused", runID: runID)
        async let begun: Shot? = {
            guard let tell, FloatingPiece.reach(of: camera.target) == nil, let image = await camera.shot(), let shot = await Self.develop(image, .now, of: camera.target) else { return nil }
            tell(shot)
            return shot
        }()
        let (image, taken) = await camera.stillShot() ?? (first, .now)
        guard !Task.isCancelled else { return nil }
        if let (image, frame) = await WindowCamera.wide(camera.target) {
            PerfMark.write("do.photographed_wide", runID: runID)
            return await Self.develop(image, .now, of: camera.target, showing: frame)
        }
        defer { PerfMark.write("do.photographed", runID: runID) }
        if let begun = await begun, let before = begun.pixels, let now = WindowEyes.Pixels(image) {
            if now.isSame(as: before, in: camera.target) { return begun }
            PerfMark.write("do.picture_changed.\(now.countOfChanges(from: before))", runID: runID)
        }
        return await Self.develop(image, taken, of: camera.target)
    }

    @concurrent private static func develop(_ image: CGImage, _ taken: ContinuousClock.Instant, of window: ScreenWindowTarget, showing wide: CGRect? = nil) async -> Shot? {
        let fitted = ModelImage.limitingLongEdge(image)
        async let kept = ModelImage.encoded(fitted, quality: 0.85)
        let pixels = wide == nil ? WindowEyes.Pixels(image) : nil
        guard let sent = await ModelImage.encoded(fitted, quality: ModelImage.sentQuality), let data = await kept else { return nil }
        return Shot(snapshot: .init(
            index: ElementIndex(elements: []), window: window, screenshotData: data,
            windowBoundsAX: wide ?? window.frame,
            imageSize: CGSize(width: fitted.width, height: fitted.height), pixels: pixels
        ), taken: taken, sent: sent, pixels: pixels)
    }

    func show(_ shot: Shot, runID: UUID) async -> [ModelContentPart] {
        _ = await WindowLook.front(worker.observations, runID)
        var snapshot = shot.snapshot
        snapshot.index = ElementIndex(elements: [], prefix: worker.observations.nextIDPrefix(runID: runID))
        worker.observations.store(snapshot, runID: runID)
        return parts(shot, runID: runID)
    }

    func parts(_ shot: Shot, runID: UUID) -> [ModelContentPart] {
        [.text("this is its picture, taken \(worker.observations.age(at: shot.taken, runID: runID) ?? "just now"). If it shows the work done, answer now without looking again. If not, click takes pixels from it."), .image(data: shot.sent, mimeType: "image/jpeg")]
    }
}
