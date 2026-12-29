import ApplicationServices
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
        // On its way to the front it is photographed small and slanted.
        await WindowFlight.landed()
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
        /// What is written in a window that the app itself doesn't describe, with its place in the picture.
        var words: [WindowEyes.SeenText] = []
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
        let drawn = drawnArea(of: camera.target, runID: runID), places = worker.observations.errand(runID: runID).places
        async let begun: Shot? = {
            guard let tell, FloatingPiece.reach(of: camera.target) == nil, let image = await camera.shot(), let shot = await Self.develop(image, .now, of: camera.target, drawn: drawn, places: places) else { return nil }
            tell(shot)
            return shot
        }()
        let (image, taken) = await camera.stillShot() ?? (first, .now)
        guard !Task.isCancelled else { return nil }
        if let (image, frame) = await WindowCamera.wide(camera.target) {
            PerfMark.write("do.photographed_wide", runID: runID)
            return await Self.develop(image, .now, of: camera.target, drawn: drawn, showing: frame, places: places)
        }
        defer { PerfMark.write("do.photographed", runID: runID) }
        var compared: WindowEyes.Pixels?
        if let begun = await begun, let before = begun.pixels, let now = WindowEyes.Pixels(image) {
            if now.isSame(as: before, in: camera.target) { return begun }
            compared = now
            PerfMark.write("do.picture_changed.\(now.countOfChanges(from: before))", runID: runID)
        }
        return await Self.develop(image, taken, of: camera.target, drawn: drawn, places: places, compared: compared)
    }

    @concurrent private static func develop(_ image: CGImage, _ taken: ContinuousClock.Instant, of window: ScreenWindowTarget, drawn: CGRect?, showing wide: CGRect? = nil, places: Places, compared: WindowEyes.Pixels? = nil) async -> Shot? {
        let fitted = ModelImage.fitted(image, showing: (wide ?? window.frame).width), size = places.size(of: CGSize(width: fitted.width, height: fitted.height))
        async let words = drawn == nil ? [] : Self.words(in: image, of: wide ?? window.frame, within: wide == nil ? drawn : nil, scaledTo: size)
        async let kept = ModelImage.encoded(fitted, quality: 0.85)
        let pixels = wide == nil ? compared ?? WindowEyes.Pixels(image) : nil
        guard let sent = await ModelImage.encoded(fitted, quality: ModelImage.sentQuality), let data = await kept else { return nil }
        return Shot(snapshot: .init(
            index: ElementIndex(elements: []), window: window, screenshotData: data,
            windowBoundsAX: wide ?? window.frame,
            imageSize: size, pixels: pixels
        ), taken: taken, sent: sent, pixels: pixels, words: await words)
    }

    /// Smaller print than this is read as other letters: a slide's thumbnail, a map's side streets.
    private static let leastHeight: CGFloat = 8

    /// The part of a window that its app draws without naming anything in it. Nil when it names everything.
    private func drawnArea(of window: ScreenWindowTarget, runID: UUID) -> CGRect? {
        guard isDrawn(runID) else { return nil }
        let whole = window.frame, app = AXUIElementCreateApplication(window.processID)
        AXUIElementSetMessagingTimeout(app, 0.1)
        var element = AXQuery.element(app, kAXFocusedUIElementAttribute)
        for _ in 0..<4 {
            guard let found = element, let frame = AXQuery.frame(of: found)?.intersection(whole), !frame.isNull else { break }
            if frame.width * frame.height > whole.width * whole.height / 4 { return frame }
            element = AXQuery.element(found, kAXParentAttribute)
        }
        return whole
    }

    @concurrent private static func words(in image: CGImage, of window: CGRect, within area: CGRect?, scaledTo size: CGSize) async -> [WindowEyes.SeenText] {
        let part = (area ?? window).offsetBy(dx: -window.minX, dy: -window.minY), sharpness = Double(image.width) / window.width
        guard let image = image.cropping(to: part.applying(.init(scaleX: sharpness, y: sharpness))) else { return [] }
        return WindowEyes.readText(image, size: part.size).filter { $0.box.height >= leastHeight && $0.text.contains { $0.isLetter || $0.isNumber } }
            .map { .init(text: $0.text, box: $0.box.offsetBy(dx: part.minX, dy: part.minY).applying(.init(scaleX: size.width / window.width, y: size.height / window.height))) }
    }

    /// Row by row, without what the window's names say already.
    static func written(_ words: [WindowEyes.SeenText], besides known: [String], typed: [String] = [], maxBytes: Int = 3000) -> String {
        let typed = Set(typed.flatMap { $0.split(whereSeparator: \.isWhitespace) }.map(String.init).filter { $0.count > 3 })
        var candidates: [Int: [(word: String, letters: [Character])]] = [:]
        for word in typed {
            let letters = Array(word.lowercased())
            candidates[letters.count, default: []].append((word, letters))
        }

        /// Small print loses a letter or two in reading ("Chalrs"), and a word told wrong is typed all over again. One that is nearly
        /// what Perry typed is that word. Letters that are missing, and other numbers, are told as they are.
        func meant(_ seen: String) -> String {
            guard !typed.contains(seen) else { return seen }
            let letters = Array(seen.lowercased())
            guard let matches = candidates[letters.count] else { return seen }
            let limit = max(1, letters.count / 3)
            return matches.first { candidate in
                var wrong = 0
                for i in letters.indices where letters[i] != candidate.letters[i] {
                    wrong += 1
                    if wrong > limit || candidate.letters[i].isNumber { return false }
                }
                return wrong > 0
            }?.word ?? seen
        }

        let words = typed.isEmpty ? words : words.map { .init(text: $0.text.split(separator: " ").map { meant(String($0)) }.joined(separator: " "), box: $0.box) }
        let known = Set(known.map(PreparedText.key))
        var rows: [[WindowEyes.SeenText]] = []
        for word in words.filter({ !known.contains(PreparedText.key($0.text)) }).sorted(by: { $0.box.midY < $1.box.midY }) {
            if let first = rows.last?.first, word.box.midY - first.box.midY < min(first.box.height, word.box.height) / 2 { rows[rows.count - 1].append(word) } else { rows.append([word]) }
        }
        let lines = rows.map { $0.sorted { $0.box.minX < $1.box.minX }.map { "“\($0.text)” \(Int($0.box.midX)),\(Int($0.box.midY))" }.joined(separator: " | ") }
        var bytes = 0
        let told = lines.prefix { bytes += $0.utf8.count + 1; return bytes <= maxBytes }
        return told.joined(separator: "\n") + (told.count < lines.count ? "\n(and more)" : "")
    }

    func show(_ shot: Shot, besides known: [String], runID: UUID) async -> [ModelContentPart] {
        _ = await WindowLook.front(worker.observations, runID)
        var snapshot = shot.snapshot
        snapshot.index = ElementIndex(elements: [], prefix: worker.observations.nextIDPrefix(runID: runID))
        worker.observations.store(snapshot, runID: runID)
        return parts(shot, besides: known, runID: runID)
    }

    func parts(_ shot: Shot, besides known: [String], runID: UUID) -> [ModelContentPart] {
        let written = Self.written(shot.words, besides: known, typed: worker.observations.errand(runID: runID).typed)
        return [.text("this is its picture, taken \(worker.observations.age(at: shot.taken, runID: runID) ?? "just now"). If it shows the work done, answer now without looking again. If not, click takes \(worker.observations.errand(runID: runID).places.told)."
                    + (written.isEmpty ? "" : " What is written in it, read off the picture\(WindowEyes.isCareful ? "" : " (where a letter differs, the picture is right)"), with the middle of each (press and doubleclick take these by name too):\n\(written)")),
                .image(data: shot.sent, mimeType: "image/jpeg")]
    }
}
