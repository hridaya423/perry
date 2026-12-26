import SwiftUI

public enum PerryMood: String, Equatable, Sendable, CaseIterable {
    case resting
    case listening
    case thinking
    case speaking
    case working
    case celebrating
    case needsYou
    case sleeping

    public init(voice: PerryVoicePhase, buddy: PerryBuddyState) {
        switch voice {
        case .listening: self = .listening; return
        case .processing: self = .thinking; return
        case .responding: self = .speaking; return
        case .idle: break
        }
        switch buddy {
        case .idle, .guiding: self = .resting
        case .listening: self = .listening
        case .thinking: self = .thinking
        case .acting: self = .working
        case .success: self = .celebrating
        case .awaitingApproval, .blocked: self = .needsYou
        }
    }
}

struct PerryWing: Equatable, Sendable {
    var spread = 1.0
    var sweep = 0.0
    var tilt = 0.0
    var opacity = 1.0

    func beating(_ wingbeat: Double) -> PerryWing {
        var wing = self
        wing.spread *= 0.4 + 0.6 * wingbeat
        return wing
    }

    func mixed(with other: PerryWing, _ t: Double) -> PerryWing {
        PerryWing(
            spread: spread + (other.spread - spread) * t,
            sweep: sweep + (other.sweep - sweep) * t,
            tilt: tilt + (other.tilt - tilt) * t,
            opacity: opacity + (other.opacity - opacity) * t
        )
    }
}

public struct PerryCharacterPose: Equatable, Sendable {
    public enum Face: Equatable, Sendable {
        case open
        case wide
        case focused
        case speaking
        case worried
        case happy
        case asleep

        var wing: PerryWing {
            switch self {
            case .open: PerryWing()
            case .wide: PerryWing(spread: 1.25, sweep: 0.36, tilt: -0.06)
            case .focused: PerryWing(spread: 0.74, sweep: -0.3, tilt: 0.12)
            case .speaking: PerryWing(spread: 1.08, sweep: 0.1, tilt: -0.16)
            case .worried: PerryWing(spread: 1.3, sweep: 0.7, tilt: -0.22)
            case .happy: PerryWing(spread: 1.1, sweep: 0.06, tilt: -0.3)
            case .asleep: PerryWing(spread: 0.55, sweep: -0.05, tilt: 0.2, opacity: 0.5)
            }
        }
    }

    enum Status: Equatable, Sendable {
        case none
        case listening(level: Double, phase: Double)
        case thinking(phase: Double)
        case working(phase: Double)
        case done(progress: Double)
        case needsYou(pulse: Double)
        case asleep(phase: Double)
        case speaking(level: Double)

        var kind: Int {
            switch self {
            case .none: 0
            case .listening: 1
            case .thinking: 2
            case .working: 3
            case .done: 4
            case .needsYou: 5
            case .asleep: 6
            case .speaking: 7
            }
        }
    }

    public var face = Face.open {
        didSet { wing = face.wing }
    }
    public var gaze: CGVector = .zero
    public var lean: Double = 0
    public var stretch: Double = 1
    public var stretchAngle: Double = .pi / 2
    public var hop: Double = 0
    /// 0 is the swift in flight, 1 is the swift folded into the pointer.
    public var fold: Double = 0
    /// How far the body has warmed from its tint to the accent.
    public var heat: Double = 0
    /// Length of the wake trailing from the wingtips and tail.
    public var wake: Double = 0
    var wing = PerryWing()
    /// 1 is wings open, 0 is the bottom of a wingbeat.
    public var wingbeat: Double = 1
    var trail: CGVector = .zero
    var status = Status.none
    var statusPresence: Double = 1
    var statusScale: Double = 1

    public init() {}
}

public struct PerryCharacterRig: Sendable {
    public static let sleepAfter: TimeInterval = 45
    public static let celebrationLength: TimeInterval = 0.9
    static let blendLength: TimeInterval = 0.28
    static let maxLean = 0.18
    static let wingbeatLength = 0.24

    public var mood: PerryMood
    public var previousMood: PerryMood?
    public var moodAge: TimeInterval
    public var time: TimeInterval
    public var velocity: CGVector = .zero
    public var acceleration: CGVector = .zero
    public var micLevel: Double = 0
    public var stillFor: TimeInterval = 0
    public var reduceMotion = false

    public init(
        mood: PerryMood,
        previousMood: PerryMood? = nil,
        moodAge: TimeInterval,
        time: TimeInterval,
        velocity: CGVector = .zero,
        acceleration: CGVector = .zero,
        micLevel: Double = 0,
        stillFor: TimeInterval = 0,
        reduceMotion: Bool = false
    ) {
        self.mood = mood
        self.previousMood = previousMood
        self.moodAge = moodAge
        self.time = time
        self.velocity = velocity
        self.acceleration = acceleration
        self.micLevel = micLevel
        self.stillFor = stillFor
        self.reduceMotion = reduceMotion
    }

    public var effectiveMood: PerryMood {
        mood == .resting && stillFor >= Self.sleepAfter ? .sleeping : mood
    }

    public var pose: PerryCharacterPose {
        var (from, age) = (previousMood, moodAge)
        if mood == .resting, effectiveMood == .sleeping {
            (from, age) = (.resting, stillFor - Self.sleepAfter)
        }
        var pose = expression(effectiveMood, age: age)
        if let from, from != effectiveMood, age < Self.blendLength {
            let progress = age / Self.blendLength
            pose = Self.blend(expression(from, age: age + Self.blendLength), pose, progress: progress, reduceMotion: reduceMotion)
            if !reduceMotion, pose.hop == 0 {
                pose.stretch -= 0.09 * sin(.pi * progress)
            }
        }
        applyTravel(to: &pose)
        return pose
    }

    private func expression(_ mood: PerryMood, age: TimeInterval) -> PerryCharacterPose {
        var pose = PerryCharacterPose()
        let level = min(max(micLevel, 0), 1)
        let t = reduceMotion ? 0 : time
        pose.wingbeat = reduceMotion ? 1 : Self.wingbeat(at: time)

        switch mood {
        case .resting:
            pose.gaze = CGVector(dx: -0.5, dy: -0.4)
        case .sleeping:
            pose.face = .asleep
            pose.wingbeat = 1
            pose.status = .asleep(phase: (t / 2.6).truncatingRemainder(dividingBy: 1))
            pose.stretch = 0.9 + 0.04 * sin(t * 2 * .pi / 3.2)
        case .listening:
            pose.face = .wide
            pose.heat = 1
            pose.status = .listening(level: level, phase: t)
            pose.stretch = 1.07 + 0.1 * level
        case .thinking:
            pose.gaze = CGVector(dx: 0.7 + 0.3 * sin(t * 1.3), dy: -0.75)
            pose.status = .thinking(phase: (t / 1.1).truncatingRemainder(dividingBy: 1))
            pose.lean = -0.12 + 0.05 * sin(t * 2 * .pi / 1.6)
        case .speaking:
            let chatter = reduceMotion ? 0.5 : 0.2 + 0.8 * abs(sin(t * 10.5)) * max(level, 0.45)
            pose.face = .speaking
            pose.wing.spread += 0.22 * (chatter - 0.5)
            pose.status = .speaking(level: chatter)
            pose.hop = 0.18 * chatter
        case .working:
            pose.face = .focused
            pose.wake = 1
            pose.gaze = CGVector(dx: -0.6, dy: -0.8)
            pose.status = .working(phase: (t / 0.85).truncatingRemainder(dividingBy: 1))
            pose.hop = 0.1 * abs(sin(t * .pi * 2.4))
            pose.lean = 0.08
            pose.stretch = 0.94
        case .celebrating:
            pose.face = .happy
            pose.wingbeat = 1
            pose.status = .done(progress: reduceMotion ? 1 : min(age / Self.celebrationLength, 1))
        case .needsYou:
            pose.face = .worried
            pose.status = .needsYou(pulse: 0.5 + 0.5 * sin(t * 2 * .pi / 1.4))
            let beat = (t / 1.4).truncatingRemainder(dividingBy: 1)
            pose.lean = beat < 0.35 ? 0.16 * sin(beat / 0.35 * 6 * .pi) * (1 - beat / 0.35) : 0
            pose.stretch = 1.06
        }
        if mood == .celebrating && !reduceMotion {
            let p = min(age / Self.celebrationLength, 1)
            let crouch = p < 0.18 ? sin(p / 0.18 * .pi) : 0
            let air = p >= 0.18 ? sin((p - 0.18) / 0.82 * .pi) : 0
            pose.hop = air
            pose.stretch = 1 - 0.12 * crouch + 0.1 * air * (1 - p)
        }
        if reduceMotion {
            (pose.lean, pose.stretch, pose.hop) = (0, 1, 0)
        }
        return pose
    }

    private func applyTravel(to pose: inout PerryCharacterPose) {
        let speed = hypot(velocity.dx, velocity.dy)
        if speed > 40 {
            let look = min(speed / 600, 1)
            let dir = CGVector(dx: velocity.dx / speed, dy: velocity.dy / speed)
            pose.gaze = CGVector(dx: pose.gaze.dx + (dir.dx - pose.gaze.dx) * look, dy: pose.gaze.dy + (dir.dy - pose.gaze.dy) * look)
        }
        guard !reduceMotion else { return }
        let sway = velocity.dx / 3500 - acceleration.dx / 90000
        pose.lean = max(-Self.maxLean, min(Self.maxLean, pose.lean + sway))
        if speed > 60, pose.hop < 0.1 {
            pose.stretch = 1 + min(speed / 8000, 0.14)
            pose.stretchAngle = atan2(velocity.dy, velocity.dx)
        }
        let lag = min(speed, 1600) / 1600 * 0.09
        if speed > 1 {
            pose.trail = CGVector(dx: -velocity.dx / speed * lag, dy: -velocity.dy / speed * lag)
        }
    }

    static func blend(_ a: PerryCharacterPose, _ b: PerryCharacterPose, progress: Double, reduceMotion: Bool) -> PerryCharacterPose {
        let u = 1 - pow(1 - min(max(progress, 0), 1), 3)
        var pose = b
        pose.wing = a.wing.mixed(with: b.wing, u)
        pose.heat = a.heat + (b.heat - a.heat) * u
        pose.wake = a.wake + (b.wake - a.wake) * u
        pose.gaze = CGVector(dx: a.gaze.dx + (b.gaze.dx - a.gaze.dx) * u, dy: a.gaze.dy + (b.gaze.dy - a.gaze.dy) * u)
        pose.wingbeat = b.wingbeat
        pose.lean = a.lean + (b.lean - a.lean) * u
        pose.stretch = a.stretch + (b.stretch - a.stretch) * u
        if a.status.kind != b.status.kind {
            let outgoing = progress < 0.4
            pose.status = outgoing ? a.status : b.status
            let local = outgoing ? 1 - progress / 0.4 : (progress - 0.4) / 0.6
            pose.statusPresence = min(max(local, 0), 1)
            pose.statusScale = reduceMotion ? 1 : outgoing ? 0.6 + 0.4 * local : backOut(local)
        }
        return pose
    }

    static func backOut(_ t: Double) -> Double {
        let x = min(max(t, 0), 1) - 1
        return 0.6 + 0.4 * (1 + 2.7 * x * x * x + 1.7 * x * x)
    }

    static func wingbeat(at time: TimeInterval) -> Double {
        let cycle = 3.9
        let index = floor(time / cycle)
        let jitter = (sin(index * 12.9898) * 43758.5453).truncatingRemainder(dividingBy: 1)
        let beatStart = abs(jitter) * (cycle - 0.6)
        let local = time - index * cycle - beatStart
        guard local >= 0, local < wingbeatLength else { return 1 }
        return max(abs(local / wingbeatLength * 2 - 1), 0.3)
    }
}

extension CGPoint {
    func mixed(with other: CGPoint, _ t: Double) -> CGPoint {
        CGPoint(x: x + (other.x - x) * t, y: y + (other.y - y) * t)
    }
}

public struct PerryCharacterView: View {
    public var pose: PerryCharacterPose
    public var size: CGFloat
    public var tint: Color

    public init(pose: PerryCharacterPose, size: CGFloat = 40, tint: Color = PerryCharacterView.tint) {
        self.pose = pose
        self.size = size
        self.tint = tint
    }

    /// The mark's own colour: cream on dark, black on light.
    public static let tint = Color(nsColor: NSColor(name: nil) { appearance in
        appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
            ? NSColor(srgbRed: 1, green: 0.969, blue: 0.91, alpha: 1)
            : NSColor(srgbRed: 0.039, green: 0.035, blue: 0.031, alpha: 1)
    })
    static let carbon = Color(red: 0.02, green: 0.018, blue: 0.016)
    static let cream = Color(red: 1, green: 0.969, blue: 0.91)
    static let accent = PerryOverlayTheme.Colors.accent

    public var body: some View {
        Canvas { context, canvas in
            context.translateBy(x: canvas.width / 2, y: canvas.height / 2 - CGFloat(pose.hop) * size * 0.32)
            context.scaleBy(x: size, y: size)
            drawBody(&context)
            drawStatus(&context)
        }
        .frame(width: size * 2, height: size * 2)
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }

    private var bodyTransform: CGAffineTransform {
        let fold = min(max(pose.fold, 0), 1)
        let pivot = CGPoint.zero.mixed(with: PerryBodyShape.tip, fold)
        let a = CGFloat(pose.stretchAngle)
        let k = CGFloat(pose.stretch)
        let flight = pose.wing.tilt + Double(pose.gaze.dy) * 0.08
        return CGAffineTransform(translationX: -pivot.x, y: -pivot.y)
            .concatenating(CGAffineTransform(rotationAngle: -a))
            .concatenating(CGAffineTransform(scaleX: k, y: 1 / k))
            .concatenating(CGAffineTransform(rotationAngle: a + CGFloat(pose.lean + flight * (1 - fold))))
            .concatenating(CGAffineTransform(translationX: pivot.x, y: pivot.y))
    }

    private func drawBody(_ context: inout GraphicsContext) {
        let fold = min(max(pose.fold, 0), 1)
        let wing = pose.wing.beating(pose.wingbeat)
        let transform = bodyTransform
        let shape = PerryBodyShape.path(fold: fold, wing: wing).applying(transform)
        if pose.wake > 0.01, fold < 1 {
            drawWake(&context, wing: wing, transform: transform, strength: pose.wake * (1 - fold))
        }
        context.drawLayer { body in
            body.opacity = 1 - (1 - wing.opacity) * (1 - fold * 0.4)
            body.drawLayer { layer in
                if fold > 0 {
                    var edge = layer
                    edge.opacity = fold
                    edge.addFilter(.shadow(color: .black.opacity(0.4), radius: 0.05, x: 0, y: 0.03))
                    edge.stroke(shape, with: .color(Self.carbon), style: StrokeStyle(lineWidth: 0.07, lineJoin: .round))
                }
                layer.fill(shape, with: .color(tint), style: FillStyle(eoFill: true))
                let heat = max(pose.heat, fold)
                if heat > 0 {
                    layer.opacity = heat
                    layer.fill(shape, with: .color(Self.accent), style: FillStyle(eoFill: true))
                }
            }
        }
    }

    private func drawWake(_ context: inout GraphicsContext, wing: PerryWing, transform: CGAffineTransform, strength: Double) {
        for (origin, length, width) in PerryBodyShape.wakeOrigins(wing: wing) {
            let half = width / 2
            let end = CGPoint(x: origin.x - length * strength, y: origin.y)
            var streak = Path()
            streak.move(to: CGPoint(x: origin.x, y: origin.y - half))
            streak.addLine(to: end)
            streak.addLine(to: CGPoint(x: origin.x, y: origin.y + half))
            streak.closeSubpath()
            context.fill(streak.applying(transform), with: .linearGradient(
                Gradient(colors: [Self.accent, Self.accent.opacity(0)]),
                startPoint: origin.applying(transform), endPoint: end.applying(transform)
            ))
        }
    }

    private func drawStatus(_ context: inout GraphicsContext) {
        guard pose.status != .none, pose.statusPresence > 0.01 else { return }
        var chip = context
        chip.opacity = pose.statusPresence
        chip.translateBy(x: 0.47 + pose.trail.dx, y: -0.36 - 0.14 * (1 - min(max(pose.fold, 0), 1)) + pose.trail.dy)
        chip.scaleBy(x: pose.statusScale * 1.2, y: pose.statusScale * 1.2)
        switch pose.status {
        case .none:
            break
        case .listening(let level, let phase):
            plate(&chip, width: 0.5, height: 0.36, fill: Self.accent)
            for i in 0..<3 {
                let wave = 0.5 + 0.5 * sin(phase * 9 + Double(i) * 2.1)
                let h = 0.08 + (0.06 + 0.12 * level) * (i == 1 ? 1 : 0.7) * (0.45 + 0.55 * wave)
                let x = CGFloat(i - 1) * 0.115
                chip.fill(Path(roundedRect: CGRect(x: x - 0.035, y: -h / 2, width: 0.07, height: h), cornerRadius: 0.035), with: .color(Self.carbon))
            }
        case .thinking(let phase):
            plate(&chip, width: 0.5, height: 0.3, fill: Self.carbon)
            for i in 0..<3 {
                let pulse = max(0, sin((phase - Double(i) * 0.22) * 2 * .pi))
                let d = 0.075 * (1 + 0.35 * pulse)
                let x = CGFloat(i - 1) * 0.125
                chip.fill(Path(ellipseIn: CGRect(x: x - d / 2, y: -d / 2, width: d, height: d)), with: .color(Self.cream))
            }
        case .speaking(let level):
            for i in 0..<2 {
                var arc = Path()
                arc.addArc(center: CGPoint(x: -0.16, y: 0.16), radius: 0.17 + CGFloat(i) * 0.15,
                           startAngle: .degrees(-78), endAngle: .degrees(-12), clockwise: false)
                var wave = chip
                wave.opacity *= i == 0 ? 1 : 0.35 + 0.65 * level
                wave.stroke(arc, with: .color(Self.accent), style: StrokeStyle(lineWidth: 0.07, lineCap: .round))
            }
        case .working(let phase):
            plate(&chip, width: 0.42, height: 0.42, fill: Self.carbon)
            var arc = Path()
            arc.addArc(center: .zero, radius: 0.105, startAngle: .radians(phase * 2 * .pi), endAngle: .radians(phase * 2 * .pi + 4.2), clockwise: false)
            chip.stroke(arc, with: .color(Self.accent), style: StrokeStyle(lineWidth: 0.065, lineCap: .round))
        case .done(let progress):
            plate(&chip, width: 0.42, height: 0.42, fill: PerryOverlayTheme.Colors.success)
            var tick = Path()
            tick.move(to: CGPoint(x: -0.09, y: 0.0))
            tick.addLine(to: CGPoint(x: -0.025, y: 0.065))
            tick.addLine(to: CGPoint(x: 0.095, y: -0.075))
            chip.stroke(tick.trimmedPath(from: 0, to: min(progress * 2.6, 1)), with: .color(Self.carbon), style: StrokeStyle(lineWidth: 0.075, lineCap: .round, lineJoin: .round))
        case .needsYou(let pulse):
            chip.scaleBy(x: 1 + 0.07 * pulse, y: 1 + 0.07 * pulse)
            plate(&chip, width: 0.42, height: 0.42, fill: PerryOverlayTheme.Colors.caution)
            chip.fill(Path(roundedRect: CGRect(x: -0.035, y: -0.13, width: 0.07, height: 0.15), cornerRadius: 0.035), with: .color(Self.carbon))
            chip.fill(Path(ellipseIn: CGRect(x: -0.038, y: 0.06, width: 0.076, height: 0.076)), with: .color(Self.carbon))
        case .asleep(let phase):
            for i in 0..<2 {
                let p = (phase + Double(i) * 0.5).truncatingRemainder(dividingBy: 1)
                let k = 0.12 + 0.08 * p
                var z = Path()
                z.move(to: CGPoint(x: -k / 2, y: -k / 2))
                z.addLine(to: CGPoint(x: k / 2, y: -k / 2))
                z.addLine(to: CGPoint(x: -k / 2, y: k / 2))
                z.addLine(to: CGPoint(x: k / 2, y: k / 2))
                let placed = z.applying(CGAffineTransform(translationX: -0.1 + 0.3 * p, y: 0.1 - 0.46 * p))
                var glyph = chip
                glyph.opacity = sin(p * .pi)
                if pose.fold > 0 {
                    glyph.stroke(placed, with: .color(Self.carbon), style: StrokeStyle(lineWidth: 0.13, lineCap: .round, lineJoin: .round))
                }
                glyph.stroke(placed, with: .color(pose.fold > 0 ? Self.cream : tint), style: StrokeStyle(lineWidth: 0.06, lineCap: .square, lineJoin: .miter))
            }
        }
    }

    private func plate(_ context: inout GraphicsContext, width: CGFloat, height: CGFloat, fill: Color) {
        let shape = Path(roundedRect: CGRect(x: -width / 2, y: -height / 2, width: width, height: height), cornerRadius: min(width, height) / 2)
        context.stroke(shape, with: .color(Self.carbon), lineWidth: 0.08)
        context.stroke(shape, with: .color(Self.cream.opacity(0.28)), lineWidth: fill == Self.carbon ? 0.035 : 0)
        context.fill(shape, with: .color(fill))
    }
}

/// The swift from the Perry logo. One outline opens as a bird and folds into a pointer.
public struct PerryBodyShape: Shape {
    /// Where the folded pointer's tip lands, in units of the view's size from its centre.
    public static let tip = CGPoint(x: -0.3, y: -0.4)

    private var wing: PerryWing
    private var wingbeat: Double

    public init(face: PerryCharacterPose.Face = .open, wingbeat: Double = 1) {
        wing = face.wing
        self.wingbeat = wingbeat
    }

    public var animatableData: AnimatablePair<AnimatablePair<Double, Double>, AnimatablePair<Double, Double>> {
        get { AnimatablePair(AnimatablePair(wing.spread, wing.sweep), AnimatablePair(wing.tilt, wingbeat)) }
        set {
            (wing.spread, wing.sweep) = (newValue.first.first, newValue.first.second)
            (wing.tilt, wingbeat) = (newValue.second.first, newValue.second.second)
        }
    }

    public func path(in rect: CGRect) -> Path {
        let s = min(rect.width, rect.height)
        return Self.path(fold: 0, wing: wing.beating(wingbeat))
            .applying(CGAffineTransform(rotationAngle: wing.tilt)
                .concatenating(CGAffineTransform(scaleX: s, y: s))
                .concatenating(CGAffineTransform(translationX: rect.midX, y: rect.midY)))
    }

    /// Where the beak lands for a pose with no wing movement, in units of the view's size from its centre.
    public static func nose(fold: Double, lean: Double) -> CGPoint {
        let pivot = CGPoint.zero.mixed(with: tip, fold)
        let point = level.mixed(with: tip, fold)
        let turned = CGPoint(x: point.x - pivot.x, y: point.y - pivot.y).applying(CGAffineTransform(rotationAngle: lean))
        return CGPoint(x: pivot.x + turned.x, y: pivot.y + turned.y)
    }

    /// The angle a full fold turns the swift through on its way to the pointer.
    public static let pointerHeading = atan2(-0.524, -0.401)

    private static let beak = CGPoint(x: 158, y: 55)
    private static let middle = CGPoint(x: 79.5, y: 48.5)
    private static let swiftScale = 1.0 / 157
    private static let level = CGPoint(x: (beak.x - middle.x) * swiftScale, y: (beak.y - middle.y) * swiftScale)
    private static let pointerScale = 0.0021
    private static let pointerPitch = atan2(327.0, 363.0)

    // Cubic control points for the logo's outline, starting from the beak. The body's rear corner is
    // drawn three times so it can open into the pointer's two elbows and tail.
    private static let swift: [CGPoint] = [
        quadControl(158, 55, 143, 42), quadControl(123, 47, 143, 42), CGPoint(x: 123, y: 47),
        CGPoint(x: 96, y: 18), CGPoint(x: 58, y: 1), CGPoint(x: 4, y: 3),
        CGPoint(x: 40, y: 16), CGPoint(x: 65, y: 36), CGPoint(x: 73, y: 54),
        CGPoint(x: 73, y: 54), CGPoint(x: 73, y: 54), CGPoint(x: 73, y: 54),
        CGPoint(x: 73, y: 54), CGPoint(x: 73, y: 54), CGPoint(x: 73, y: 54),
        CGPoint(x: 63, y: 67), CGPoint(x: 40, y: 82), CGPoint(x: 1, y: 94),
        CGPoint(x: 46, y: 94), CGPoint(x: 86, y: 86), CGPoint(x: 118, y: 67),
        quadControl(118, 67, 139, 55), quadControl(158, 55, 139, 55), CGPoint(x: 158, y: 55),
    ]

    private static let pointer: [CGPoint] = {
        let corners = [(0.0, 0.0), (-84, 25), (-354, 106), (-247, 133), (-363, 327), (-181, 207), (-154, 291), (-41, 77), (0, 0)]
            .map { CGPoint(x: $0.0, y: $0.1).applying(CGAffineTransform(rotationAngle: pointerPitch)) }
        return zip(corners, corners.dropFirst()).flatMap { a, b in [a.mixed(with: b, 1 / 3), a.mixed(with: b, 2 / 3), b] }
    }()

    private static func quadControl(_ x: Double, _ y: Double, _ cx: Double, _ cy: Double) -> CGPoint {
        CGPoint(x: x, y: y).mixed(with: CGPoint(x: cx, y: cy), 2 / 3)
    }

    private static func posed(_ point: CGPoint, _ wing: PerryWing) -> CGPoint {
        let reach = point.y - beak.y
        return CGPoint(x: point.x + abs(reach) * wing.sweep, y: beak.y + reach * wing.spread)
    }

    static func path(fold: Double, wing: PerryWing) -> Path {
        let nose = level.mixed(with: tip, fold)
        let place = CGAffineTransform(rotationAngle: pointerHeading * fold)
            .concatenating(CGAffineTransform(translationX: nose.x, y: nose.y))
        func local(_ point: CGPoint) -> CGPoint {
            let p = posed(point, wing)
            return CGPoint(x: (p.x - beak.x) * swiftScale, y: (p.y - beak.y) * swiftScale)
        }
        let points = zip(swift, pointer).map { bird, arrow in
            local(bird).mixed(with: CGPoint(x: arrow.x * pointerScale, y: arrow.y * pointerScale), fold).applying(place)
        }
        var path = Path()
        path.move(to: CGPoint.zero.applying(place))
        for i in stride(from: 0, to: points.count, by: 3) {
            path.addCurve(to: points[i + 2], control1: points[i], control2: points[i + 1])
        }
        path.closeSubpath()
        let slit = 1 - fold / 0.25
        if slit > 0 {
            let center = CGPoint(x: 92, y: 36)
            func feather(_ x: Double, _ y: Double) -> CGPoint {
                local(center.mixed(with: CGPoint(x: x, y: y), slit)).applying(place)
            }
            path.move(to: feather(65, 16))
            path.addLine(to: feather(112, 49))
            path.addQuadCurve(to: feather(65, 16), control: feather(92, 27))
            path.closeSubpath()
        }
        return path
    }

    static func wakeOrigins(wing: PerryWing) -> [(origin: CGPoint, length: CGFloat, width: CGFloat)] {
        [(CGPoint(x: 34, y: 7), 0.62, 0.03), (CGPoint(x: 74, y: 54), 0.72, 0.05), (CGPoint(x: 34, y: 88), 0.52, 0.03)].map { point, length, width in
            let p = posed(point, wing)
            return (CGPoint(x: (p.x - middle.x) * swiftScale, y: (p.y - middle.y) * swiftScale), length, width)
        }
    }
}

final class PerryCharacterMotion {
    private var lastPosition: CGPoint?
    private var lastSampleTime: TimeInterval = 0
    private(set) var lastMoveTime: TimeInterval = 0
    private var velocity: CGVector = .zero
    private var acceleration: CGVector = .zero
    private var mood: PerryMood?
    private var previousMood: PerryMood?
    private var moodSince: TimeInterval = 0

    func rig(at time: TimeInterval, position: CGPoint, mood: PerryMood, micLevel: Double, reduceMotion: Bool) -> PerryCharacterRig {
        if mood != self.mood {
            previousMood = self.mood
            self.mood = mood
            moodSince = time
        }
        if let last = lastPosition {
            let dt = max(time - lastSampleTime, 1.0 / 240)
            let raw = CGVector(dx: (position.x - last.x) / dt, dy: (position.y - last.y) / dt)
            let blend = min(dt * 14, 1)
            let next = CGVector(dx: velocity.dx + (raw.dx - velocity.dx) * blend, dy: velocity.dy + (raw.dy - velocity.dy) * blend)
            let rawAcceleration = CGVector(dx: (next.dx - velocity.dx) / dt, dy: (next.dy - velocity.dy) / dt)
            acceleration = CGVector(dx: acceleration.dx + (rawAcceleration.dx - acceleration.dx) * blend, dy: acceleration.dy + (rawAcceleration.dy - acceleration.dy) * blend)
            velocity = next
            if position != last { lastMoveTime = time }
        } else {
            lastMoveTime = time
        }
        lastPosition = position
        lastSampleTime = time
        return PerryCharacterRig(
            mood: mood,
            previousMood: previousMood,
            moodAge: time - moodSince,
            time: time,
            velocity: velocity,
            acceleration: acceleration,
            micLevel: micLevel,
            stillFor: time - lastMoveTime,
            reduceMotion: reduceMotion
        )
    }

    var isMoving: Bool { hypot(velocity.dx, velocity.dy) > 4 }
}

/// Frame times for a resting bird: every frame for a second after it moves, then only the times
/// its pose changes until it falls asleep.
struct PerryRestingSchedule: TimelineSchedule {
    static let settleLength: TimeInterval = 1
    static let frame: TimeInterval = 1.0 / 15

    let position: CGPoint
    let motion: PerryCharacterMotion
    let reduceMotion: Bool
    let paused: Bool

    func entries(from start: Date, mode: TimelineScheduleMode) -> Entries {
        Entries(schedule: self, start: start.timeIntervalSinceReferenceDate)
    }

    struct Entries: Sequence, IteratorProtocol {
        let schedule: PerryRestingSchedule
        let start: TimeInterval
        var last: TimeInterval?

        mutating func next() -> Date? {
            if last != nil, schedule.paused { return nil }
            last = last.map { schedule.time(after: $0, start: start) } ?? start
            return last.map(Date.init(timeIntervalSinceReferenceDate:))
        }
    }

    private func time(after previous: TimeInterval, start: TimeInterval) -> TimeInterval {
        if previous < start + Self.settleLength {
            return previous + (reduceMotion ? 1.0 / 8 : 1.0 / 60)
        }
        let sleep = motion.lastMoveTime + PerryCharacterRig.sleepAfter
        guard previous < sleep else { return previous + (reduceMotion ? 1.0 / 8 : Self.frame) }
        guard !reduceMotion else { return sleep }
        let shown = PerryCharacterRig.wingbeat(at: previous)
        var tick = (previous / Self.frame).rounded(.down) + 1
        while tick * Self.frame < sleep, PerryCharacterRig.wingbeat(at: tick * Self.frame) == shown { tick += 1 }
        // SwiftUI can deliver a date seconds late after a long gap, which would delay falling asleep.
        let step = previous > sleep - 8 ? previous + 0.25 : sleep
        return min(tick * Self.frame, sleep, step)
    }
}

private struct PerryCharacterPausedKey: EnvironmentKey {
    static let defaultValue = false
}

public extension EnvironmentValues {
    var perryCharacterPaused: Bool {
        get { self[PerryCharacterPausedKey.self] }
        set { self[PerryCharacterPausedKey.self] = newValue }
    }
}

public struct PerryCharacter: View {
    let mood: PerryMood
    let position: CGPoint
    let micLevel: Double
    let size: CGFloat
    let pointing: Bool
    @State private var motion = PerryCharacterMotion()
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.perryCharacterPaused) private var paused

    /// `pointing` folds the swift into the pointer whose tip is `PerryBodyShape.tip`.
    public init(mood: PerryMood, position: CGPoint = .zero, micLevel: Double = 0, size: CGFloat = 44, pointing: Bool = false) {
        self.mood = mood
        self.position = position
        self.micLevel = micLevel
        self.size = size
        self.pointing = pointing
    }

    public var body: some View {
        if mood == .resting {
            TimelineView(PerryRestingSchedule(position: position, motion: motion, reduceMotion: reduceMotion, paused: paused)) { context in
                // A move can redraw before the new schedule supplies its date.
                frame(at: max(context.date, Date()))
            }
        } else {
            TimelineView(.animation(minimumInterval: frameInterval, paused: paused)) { context in
                frame(at: context.date)
            }
        }
    }

    private func frame(at date: Date) -> PerryCharacterView {
        let rig = motion.rig(
            at: date.timeIntervalSinceReferenceDate,
            position: position,
            mood: mood,
            micLevel: micLevel,
            reduceMotion: reduceMotion
        )
        return PerryCharacterView(pose: pose(rig), size: size)
    }

    private func pose(_ rig: PerryCharacterRig) -> PerryCharacterPose {
        var pose = rig.pose
        pose.fold = pointing ? 1 : 0
        return pose
    }

    private var frameInterval: TimeInterval {
        if reduceMotion { return 1.0 / 8 }
        switch mood {
        case .resting, .sleeping: return motion.isMoving ? 1.0 / 60 : PerryRestingSchedule.frame
        // Every frame has macOS put the whole screen together again, which costs the app being worked on a fifth of the GPU at 60 a second.
        case .thinking, .working, .needsYou: return motion.isMoving ? 1.0 / 60 : 1.0 / 20
        case .listening, .speaking: return 1.0 / 30
        case .celebrating: return 1.0 / 60
        }
    }
}
