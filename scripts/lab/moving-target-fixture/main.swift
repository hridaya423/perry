import AppKit
import QuartzCore

// Moving-target ground truth for the Perry latency bench.
//
// usage: PerryMovingTarget <log.jsonl> <seed|random> [side=56] [decoys=0] [pause=0-0] [title=...]
//                          [decoyset=classic|hard] [idstrip=0|1] [colors=srgb|device] [left=80] [width=800]
//
// seed is a number (a replayable sequence) or "random" (the fixture seeds itself from the OS
// entropy source and writes the value to the ready row, so the engine under test cannot know it).
// decoyset=hard adds near-magenta squares that a loose colour test would take for the target.
// left=N puts the window's left edge at N points (default 80) and width=W makes the content W points
// wide (default 800, height stays 600). Both are clamped into the main screen's visibleFrame. The
// reaction bench uses left=250 width=540, so the window ends at x 790, left of the notification area.
// idstrip=1 draws a 17-cell binary strip along the bottom edge that names the target on screen. It is
// for the log only: a bench may decode it to tie a frame to a target, but no input decision may use it.
// Format:
// (black cell = 1: sync, 12 id bits low first, 3 check bits = id % 7, sync). A reader decodes
// the strip from the same pixels it matched, so a frame is tied to a fixture target id without
// any shared state. Targets and decoys never reach the strip: they keep a 24 pt margin.
// colors=device draws with device RGB so the pixel bytes are exactly the logged target_rgb in
// whatever colour space the window uses, instead of an sRGB value converted for the display.
//
// A magenta square sits on a canvas that exposes nothing to accessibility. It moves
// to a new random spot only after an accepted hit. The harness never sees the log;
// only the scorer does. Every timestamp is CLOCK_UPTIME_RAW nanoseconds, the same
// clock the harness reads, so the two processes share one timeline.
//
// Rows (one JSON object per line):
//   ready      pid, window, scale, refresh_ms, seed, entropy, side, decoy_set, colors, target_rgb,
//              id_strip, window_pt, titlebar_pt, clock_offset_ns (|uptime - CACurrentMediaTime| best of 9)
//   go         t_ns, sent when the harness raises SIGUSR1; the first target appears now
//   shown      id, x, y, s, drawn_ns, decoys, placed_ns (place() entry: drawn - placed is the draw, placed - previous hit the log and advance)
//   presented  id, presented_ns (display-link target, always after drawn_ns: a tick for an earlier vsync is dropped), refresh_ms,
//              tick_ns (when the link fired), timestamp_ns (the link's own frame start)
//   hit        id, x, y, tx, ty, ts, t_ns (handler time), event_ns (event creation time; left out when the event has none)
//   miss       id, x, y, t_ns, event_ns (as for hit), blank (no target on screen), tx, ty, ts
//   other      kind, x, y, t_ns   (right or other button presses)

func nowNanoseconds() -> UInt64 { clock_gettime_nsec_np(CLOCK_UPTIME_RAW) }

struct SplitMix64 {
    var state: UInt64

    mutating func next() -> UInt64 {
        state &+= 0x9E37_79B9_7F4A_7C15
        var value = state
        value = (value ^ (value >> 30)) &* 0xBF58_476D_1CE4_E5B9
        value = (value ^ (value >> 27)) &* 0x94D0_49BB_1331_11EB
        return value ^ (value >> 31)
    }

    mutating func unit() -> Double { Double(next() >> 11) / Double(1 << 53) }
}

let arguments = CommandLine.arguments
let usage = "usage: PerryMovingTarget <log.jsonl> <seed|random> [side=56] [decoys=0] [pause=0-0] [title=...] [decoyset=classic|hard] [idstrip=0|1] [colors=srgb|device] [left=80] [width=800]\n"
guard arguments.count >= 3, arguments[2] == "random" || UInt64(arguments[2]) != nil else {
    FileHandle.standardError.write(Data(usage.utf8))
    exit(64)
}
let entropySeed = arguments[2] == "random"
let seed: UInt64 = entropySeed ? UInt64.random(in: UInt64.min...UInt64.max) : UInt64(arguments[2])!
var options: [String: String] = [:]
for argument in arguments.dropFirst(3) {
    let parts = argument.split(separator: "=", maxSplits: 1).map(String.init)
    if parts.count == 2 { options[parts[0]] = parts[1] }
}
let side = CGFloat(Double(options["side"] ?? "") ?? 56)
let decoyCount = max(0, Int(options["decoys"] ?? "") ?? 0)
let pauseRange: ClosedRange<Int> = {
    let bounds = (options["pause"] ?? "0-0").split(separator: "-").compactMap { Int($0) }
    guard bounds.count == 2, bounds[0] <= bounds[1] else { return 0...0 }
    return bounds[0]...bounds[1]
}()
let windowTitle = options["title"] ?? "Perry Moving Target"
for (key, allowed) in [("decoyset", ["classic", "hard"]), ("idstrip", ["0", "1"]), ("colors", ["srgb", "device"])] {
    if let value = options[key], !allowed.contains(value) {
        FileHandle.standardError.write(Data("\(key)= takes \(allowed.joined(separator: " or ")), not \(value)\n\(usage)".utf8))
        exit(64)
    }
}
let hardDecoys = options["decoyset"] == "hard"
let idStrip = options["idstrip"] == "1"
let deviceColors = options["colors"] == "device"
func bounded(_ key: String, _ fallback: Double, _ range: ClosedRange<Double>) -> CGFloat {
    guard let text = options[key] else { return CGFloat(fallback) }
    guard let value = Double(text), range.contains(value) else {
        FileHandle.standardError.write(Data("\(key)= takes \(Int(range.lowerBound)) to \(Int(range.upperBound)) points, not \(text)\n\(usage)".utf8))
        exit(64)
    }
    return CGFloat(value)
}
let contentWidth = bounded("width", 800, 300...2000)
let requestedLeft = bounded("left", 80, 0...4000)

// Rows are serialised and written by one background queue, in call order, so a slow disk can stall
// the log but never the main thread that draws and takes the clicks. Each row is a single write(2)
// as soon as it reaches the queue; once it returns the kernel owns it, so a SIGKILL loses at most
// the rows still waiting behind a write in progress.
let logDescriptor: Int32 = {
    FileManager.default.createFile(atPath: arguments[1], contents: nil)
    let descriptor = open(arguments[1], O_WRONLY | O_APPEND)
    guard descriptor >= 0 else {
        FileHandle.standardError.write(Data("cannot open \(arguments[1])\n".utf8))
        exit(73)
    }
    return descriptor
}()
let logQueue = DispatchQueue(label: "perry.moving-target.log", qos: .userInitiated)

func log(_ fields: [String: Any]) {
    logQueue.async {
        guard var data = try? JSONSerialization.data(withJSONObject: fields, options: [.sortedKeys]) else { return }
        data.append(10)
        data.withUnsafeBytes { raw in
            var offset = 0
            while offset < raw.count {
                let written = write(logDescriptor, raw.baseAddress! + offset, raw.count - offset)
                if written < 0 { if errno == EINTR { continue }; return }
                offset += written
            }
        }
    }
}

func paint(_ red: CGFloat, _ green: CGFloat, _ blue: CGFloat) -> NSColor {
    deviceColors
        ? NSColor(deviceRed: red, green: green, blue: blue, alpha: 1)
        : NSColor(srgbRed: red, green: green, blue: blue, alpha: 1)
}

let background = paint(0.93, 0.93, 0.93)
let targetColor = paint(1, 0, 1)
let decoyColors = [
    paint(0, 0.7, 0.2),
    paint(0.1, 0.3, 1),
    paint(1, 0.55, 0),
    paint(0, 0.8, 0.9),
    paint(0.45, 0, 0.45),
]
// Near misses of the target colour, 50 to 100+ levels away in some channel. A matcher with a
// loose threshold takes them; one that checks the colour does not.
let hardDecoyColors = [
    paint(1, 0.5, 1),
    paint(0.75, 0.1, 0.75),
    paint(0.6, 0, 0.6),
    paint(1, 0.2, 0.55),
]

let stripCell: CGFloat = 6
let stripOriginX: CGFloat = 8
let stripHeight: CGFloat = 8
let stripBottomInset: CGFloat = 4

func stripBits(for id: Int) -> [Bool] {
    let value = id & 0xFFF
    let check = value % 7
    return [true]
        + (0..<12).map { (value >> $0) & 1 == 1 }
        + (0..<3).map { (check >> $0) & 1 == 1 }
        + [true]
}

final class Field: NSView {
    private var rng = SplitMix64(state: seed)
    private var target: NSRect?
    private var previous: NSRect?
    private var decoys: [(rect: NSRect, color: NSColor)] = []
    private var awaitingDraw = false
    private var presentedID: Int?
    private var drawnNs: UInt64 = 0
    private var placedNs: UInt64 = 0
    private var link: CADisplayLink?
    private(set) var targetID = 0

    override var isFlipped: Bool { true }
    override func isAccessibilityElement() -> Bool { false }
    override func accessibilityChildren() -> [Any]? { [] }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    func startDisplayLink() {
        let link = displayLink(target: self, selector: #selector(tick(_:)))
        link.isPaused = true
        link.add(to: .main, forMode: .common)
        self.link = link
    }

    @objc private func tick(_ link: CADisplayLink) {
        guard let id = presentedID else { link.isPaused = true; return }
        // A link resumed after a main-thread stall can fire at once with the timestamps of a vsync that
        // came before this draw. A target cannot be presented before it was drawn, so wait for a tick
        // whose vsync is after the draw; the stale one is dropped and the link keeps running.
        guard UInt64(link.targetTimestamp * 1_000_000_000) > drawnNs else { return }
        presentedID = nil
        link.isPaused = true
        log([
            "e": "presented", "id": id,
            "presented_ns": UInt64(link.targetTimestamp * 1_000_000_000),
            "refresh_ms": (link.targetTimestamp - link.timestamp) * 1000,
            "tick_ns": nowNanoseconds(),
            "timestamp_ns": UInt64(link.timestamp * 1_000_000_000),
        ])
    }

    override func draw(_ dirtyRect: NSRect) {
        background.setFill()
        bounds.fill()
        for decoy in decoys {
            decoy.color.setFill()
            decoy.rect.fill()
        }
        if let target {
            targetColor.setFill()
            target.fill()
        }
        if idStrip {
            NSColor.black.setFill()
            for (index, bit) in stripBits(for: targetID).enumerated() where bit {
                NSRect(
                    x: stripOriginX + CGFloat(index) * stripCell, y: bounds.height - stripBottomInset - stripHeight,
                    width: stripCell, height: stripHeight
                ).fill()
            }
        }
        guard awaitingDraw, target != nil else { return }
        awaitingDraw = false
        let rect = target!
        drawnNs = nowNanoseconds()
        presentedID = targetID
        link?.isPaused = false
        log([
            "e": "shown", "id": targetID, "x": rect.minX, "y": rect.minY, "s": rect.width,
            "drawn_ns": drawnNs, "placed_ns": placedNs, "decoys": decoys.count,
        ])
    }

    private func random(_ range: ClosedRange<CGFloat>) -> CGFloat {
        range.lowerBound + CGFloat(rng.unit()) * (range.upperBound - range.lowerBound)
    }

    private func candidate() -> NSRect {
        let margin: CGFloat = 24
        return NSRect(
            x: random(margin...(bounds.width - side - margin)),
            y: random(margin...(bounds.height - side - margin)),
            width: side, height: side
        )
    }

    func place() {
        placedNs = nowNanoseconds()
        var rect = candidate()
        for _ in 0..<200 {
            guard let previous, hypot(rect.midX - previous.midX, rect.midY - previous.midY) < 160 else { break }
            rect = candidate()
        }
        var placed: [NSRect] = [rect]
        decoys = []
        for index in 0..<decoyCount {
            for _ in 0..<200 {
                let option = candidate()
                if placed.allSatisfy({ !$0.insetBy(dx: -16, dy: -16).intersects(option) }) {
                    placed.append(option)
                    let palette = hardDecoys ? hardDecoyColors : decoyColors
                    decoys.append((option, palette[(index + Int(rng.next() % 5)) % palette.count]))
                    break
                }
            }
        }
        targetID += 1
        target = rect
        awaitingDraw = true
        needsDisplay = true
        displayIfNeeded()
    }

    private func advance() {
        previous = target
        let delay = pauseRange.upperBound == 0 ? 0 : Int(rng.next() % UInt64(pauseRange.upperBound - pauseRange.lowerBound + 1)) + pauseRange.lowerBound
        guard delay > 0 else { place(); return }
        target = nil
        decoys = []
        needsDisplay = true
        DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(delay)) { [weak self] in self?.place() }
    }

    override func mouseDown(with event: NSEvent) {
        let accepted = nowNanoseconds()
        let point = convert(event.locationInWindow, from: nil)
        var stamp: [String: Any] = [:]
        if event.timestamp > 0 { stamp["event_ns"] = UInt64(event.timestamp * 1_000_000_000) }
        guard let target else {
            log(["e": "miss", "id": targetID, "x": point.x, "y": point.y, "t_ns": accepted, "blank": true].merging(stamp) { $1 })
            return
        }
        var row: [String: Any] = [
            "id": targetID, "x": point.x, "y": point.y, "t_ns": accepted,
            "tx": target.minX, "ty": target.minY, "ts": target.width,
        ].merging(stamp) { $1 }
        if target.contains(point) {
            row["e"] = "hit"
            log(row)
            advance()
        } else {
            row["e"] = "miss"
            row["blank"] = false
            log(row)
        }
    }

    override func rightMouseDown(with event: NSEvent) {
        let point = convert(event.locationInWindow, from: nil)
        log(["e": "other", "kind": "right", "x": point.x, "y": point.y, "t_ns": nowNanoseconds()])
    }

    override func otherMouseDown(with event: NSEvent) {
        let point = convert(event.locationInWindow, from: nil)
        log(["e": "other", "kind": "other", "x": point.x, "y": point.y, "t_ns": nowNanoseconds()])
    }
}

let app = NSApplication.shared
app.setActivationPolicy(.regular)
let field = Field(frame: NSRect(x: 0, y: 0, width: contentWidth, height: 600))
let window = NSWindow(contentRect: NSRect(x: requestedLeft, y: 80, width: contentWidth, height: 600), styleMask: [.titled, .closable], backing: .buffered, defer: false)
window.title = windowTitle
window.contentView = field
window.isReleasedWhenClosed = false
if options["left"] != nil || options["width"] != nil, let visible = NSScreen.main?.visibleFrame {
    var frame = window.frame
    frame.origin.x = min(max(frame.minX, visible.minX), max(visible.minX, visible.maxX - frame.width))
    window.setFrame(frame, display: false)
}
window.makeKeyAndOrderFront(nil)
app.activate(ignoringOtherApps: true)
field.startDisplayLink()

signal(SIGUSR1, SIG_IGN)
let goSignal = DispatchSource.makeSignalSource(signal: SIGUSR1, queue: .main)
goSignal.setEventHandler {
    guard field.targetID == 0 else { return }
    log(["e": "go", "t_ns": nowNanoseconds()])
    field.place()
}
goSignal.resume()

let targetBytes: [Int] = {
    let converted = targetColor.usingColorSpace(deviceColors ? .deviceRGB : .sRGB) ?? targetColor
    return [converted.redComponent, converted.greenComponent, converted.blueComponent].map { Int(($0 * 255).rounded()) }
}()
let clockOffset: Int64 = (0..<9).map { _ -> Int64 in
    let uptime = nowNanoseconds()
    let media = UInt64(CACurrentMediaTime() * 1_000_000_000)
    return Int64(bitPattern: uptime &- media)
}.min { abs($0) < abs($1) } ?? 0

log([
    "e": "ready", "pid": ProcessInfo.processInfo.processIdentifier, "window": window.windowNumber,
    "scale": window.backingScaleFactor, "refresh_ms": 1000.0 / Double(max(1, NSScreen.main?.maximumFramesPerSecond ?? 60)),
    "seed": seed, "entropy": entropySeed, "side": Double(side), "decoy_set": hardDecoys ? "hard" : "classic",
    "colors": deviceColors ? "device" : "srgb", "target_rgb": targetBytes, "id_strip": idStrip,
    "window_pt": [window.frame.width, window.frame.height],
    "window_x_pt": [window.frame.minX, window.frame.maxX], "titlebar_pt": window.frame.height - window.contentLayoutRect.height,
    "clock_offset_ns": clockOffset,
])
app.run()
