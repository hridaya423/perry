import AppKit
import SwiftUI
import PerryOverlay

enum HelloFlight {
    static let canvas = CGSize(width: 440, height: 150)
    static let swiftSize: CGFloat = 84
    static let fontSize: CGFloat = 116
    static let tracking: CGFloat = -6
    static let baseline: CGFloat = 114
    static let dotRadius: CGFloat = 10

    static let wordWidth = NSAttributedString(string: "Hello", attributes: [
        .font: NSFont.systemFont(ofSize: fontSize, weight: .semibold), .kern: tracking
    ]).size().width
    static let wordStart = (canvas.width - wordWidth - 8 - dotRadius * 2) / 2
    static let dot = CGPoint(x: wordStart + wordWidth + 8 + dotRadius, y: baseline - dotRadius)

    static let sweep = 0.0..<0.62
    static let turn = 0.62..<0.98
    static let press = 0.98..<1.16
    static let leap = 1.24..<1.66
    static let duration = 1.7
    static let peekDelay = 1.72

    struct Pen {
        var point: CGPoint
        var fold: Double
        var lean: Double
    }

    static func phase(_ time: Double, in range: Range<Double>) -> Double {
        min(max((time - range.lowerBound) / (range.upperBound - range.lowerBound), 0), 1)
    }

    static func easeOut(_ t: Double) -> Double { 1 - pow(1 - t, 3) }

    static func pen(at time: Double) -> Pen {
        let turnStart = CGPoint(x: dot.x + 52, y: 46)
        if time < sweep.upperBound {
            let t = phase(time, in: sweep)
            let start = CGPoint(x: -90, y: 104)
            let control = CGPoint(x: 210, y: 84)
            let ahead = quadratic(start, control, turnStart, t + 0.02)
            let point = quadratic(start, control, turnStart, t)
            return Pen(point: point, fold: 0, lean: atan2(ahead.y - point.y, ahead.x - point.x))
        }
        if time < leap.lowerBound {
            let t = phase(time, in: turn)
            let u = easeOut(t)
            let fold = t * t * (3 - 2 * t)
            let heading = -0.13 + (Double(PerryBodyShape.pointerHeading) + 0.13) * fold
            let point = quadratic(turnStart, CGPoint(x: turnStart.x + 14, y: -6), dot, u)
            return Pen(point: point, fold: fold, lean: heading - Double(PerryBodyShape.pointerHeading) * fold)
        }
        let t = phase(time, in: leap)
        let open = easeOut(min(t * 1.8, 1))
        let heading = Double(PerryBodyShape.pointerHeading) + (-1.75 - Double(PerryBodyShape.pointerHeading)) * open
        let fold = 1 - open
        let point = quadratic(dot, CGPoint(x: dot.x - 30, y: 10), CGPoint(x: canvas.width / 2, y: -150), t * t)
        return Pen(point: point, fold: fold, lean: heading - Double(PerryBodyShape.pointerHeading) * fold)
    }

    static func quadratic(_ a: CGPoint, _ c: CGPoint, _ b: CGPoint, _ t: Double) -> CGPoint {
        let u = 1 - t
        return CGPoint(x: u * u * a.x + 2 * u * t * c.x + t * t * b.x,
                       y: u * u * a.y + 2 * u * t * c.y + t * t * b.y)
    }
}

struct HelloScene: View {
    let time: Double

    var body: some View {
        GeometryReader { proxy in
            let scale = min(proxy.size.width / HelloFlight.canvas.width, proxy.size.height / HelloFlight.canvas.height)
            stage
                .frame(width: HelloFlight.canvas.width, height: HelloFlight.canvas.height)
                .scaleEffect(scale)
                .frame(width: proxy.size.width, height: proxy.size.height)
        }
        .aspectRatio(HelloFlight.canvas.width / HelloFlight.canvas.height, contentMode: .fit)
    }

    private var stage: some View {
        let pen = HelloFlight.pen(at: time)
        let edge = time < HelloFlight.sweep.upperBound
            ? pen.point.x - 40
            : HelloFlight.canvas.width + 200 * HelloFlight.phase(time, in: HelloFlight.turn)
        let dot = HelloFlight.easeOut(HelloFlight.phase(time, in: HelloFlight.press))
        return ZStack(alignment: .topLeading) {
            word.foregroundStyle(PerryTheme.Colors.text)
                .mask(alignment: .leading) { burn(edge, solid: true) }
            word.foregroundStyle(PerryTheme.Colors.accent)
                .mask(alignment: .leading) { burn(edge, solid: false) }
            if dot > 0 {
                Circle()
                    .fill(PerryTheme.Colors.accent)
                    .frame(width: HelloFlight.dotRadius * 2, height: HelloFlight.dotRadius * 2)
                    .scaleEffect(dot)
                    .position(HelloFlight.dot)
            }
            if time < HelloFlight.leap.upperBound {
                let nose = PerryBodyShape.nose(fold: pen.fold, lean: pen.lean)
                PerryCharacterView(pose: pose(pen), size: HelloFlight.swiftSize)
                    .position(x: pen.point.x - nose.x * HelloFlight.swiftSize,
                              y: pen.point.y - nose.y * HelloFlight.swiftSize)
                    .opacity(1 - pow(HelloFlight.phase(time, in: HelloFlight.leap), 4))
            }
        }
    }

    private var word: some View {
        Text("Hello")
            .font(.system(size: HelloFlight.fontSize, weight: .semibold))
            .tracking(HelloFlight.tracking)
            .fixedSize()
            .alignmentGuide(.top) { $0[.firstTextBaseline] - HelloFlight.baseline }
            .padding(.leading, HelloFlight.wordStart)
            .frame(width: HelloFlight.canvas.width, height: HelloFlight.canvas.height, alignment: .topLeading)
    }

    private func burn(_ edge: CGFloat, solid: Bool) -> some View {
        let reach: CGFloat = 170
        return HStack(spacing: 0) {
            Rectangle().fill(.black.opacity(solid ? 1 : 0)).frame(width: max(edge - reach, 0))
            LinearGradient(colors: solid ? [.black, .clear] : [.clear, .black], startPoint: .leading, endPoint: .trailing)
                .frame(width: edge > 0 ? min(edge, reach) : 0)
        }
        .frame(width: HelloFlight.canvas.width, alignment: .leading)
    }

    private func pose(_ pen: HelloFlight.Pen) -> PerryCharacterPose {
        var pose = PerryCharacterPose()
        pose.fold = pen.fold
        pose.lean = pen.lean
        pose.wake = time < HelloFlight.sweep.upperBound ? 2.2 : 0
        pose.stretch = 1 - 0.14 * sin(.pi * HelloFlight.phase(time, in: HelloFlight.press))
        return pose
    }
}

struct NotchPeek: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.notchCameraInset) private var cameraInset
    var size: CGFloat = 44
    var delay = HelloFlight.peekDelay
    var progress: Double?
    @State private var shown = false

    var body: some View {
        let reveal = progress ?? (shown || reduceMotion ? 1 : 0)
        PerryCharacterView(pose: pose, size: size)
            .offset(y: -(cameraInset + size * 0.8) * (1 - reveal))
            .frame(width: size, height: size * 0.8, alignment: .bottom)
            .mask(alignment: .bottom) { Rectangle().frame(width: size * 2, height: cameraInset + size * 0.8) }
            .onAppear {
                guard progress == nil else { return }
                withAnimation(.spring(duration: 0.55, bounce: 0.35).delay(delay)) { shown = true }
            }
            .accessibilityHidden(true)
    }

    private var pose: PerryCharacterPose {
        var pose = PerryCharacterPose()
        pose.face = .happy
        return pose
    }
}

struct HelloGreetingView: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var startedAt = Date.now
    @State private var finished = false

    var body: some View {
        Group {
            if reduceMotion || finished {
                HelloScene(time: HelloFlight.duration)
            } else {
                TimelineView(.animation) { timeline in
                    HelloScene(time: min(timeline.date.timeIntervalSince(startedAt), HelloFlight.duration))
                }
            }
        }
        .contentShape(Rectangle())
        .onTapGesture { finished = true }
        .task {
            startedAt = .now
            try? await Task.sleep(for: .seconds(HelloFlight.duration))
            finished = true
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Hello")
        .accessibilityAddTraits(.isImage)
    }
}
