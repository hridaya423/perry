import AppKit
import SwiftUI

enum Layout {
    static let size = CGSize(width: 640, height: 400)
    static let app = CGPoint(x: 170, y: 190)
    static let applications = CGPoint(x: 470, y: 190)
}

enum Palette {
    static let cream = Color(red: 1, green: 0.969, blue: 0.91)
    static let muted = Color(red: 0.702, green: 0.686, blue: 0.678)
    static let orange = Color(red: 1, green: 0.506, blue: 0.173)
}

// Finder can draw icon names in black on a picture background, so both icons sit on a light plate.
struct Plate: View {
    let center: CGPoint

    var body: some View {
        RoundedRectangle(cornerRadius: 28, style: .continuous)
            .fill(Palette.cream)
            .frame(width: 172, height: 178)
            .position(x: center.x, y: center.y + 9)
    }
}

struct Flight: View {
    var body: some View {
        var pose = PerryCharacterPose()
        pose.wake = 1.3
        return PerryCharacterView(pose: pose, size: 60)
            .position(x: (Layout.app.x + Layout.applications.x) / 2 + 12, y: Layout.app.y)
    }
}

struct Background: View {
    var body: some View {
        ZStack(alignment: .topLeading) {
            Color.black
            Plate(center: Layout.app)
            Plate(center: Layout.applications)
            Flight()
            Text("Drag Perry into Applications")
                .font(.system(size: 24, weight: .semibold))
                .tracking(-0.8)
                .foregroundStyle(Palette.cream)
                .position(x: Layout.size.width / 2, y: 56)
            Text("Open it once, and Perry moves into your notch.")
                .font(.system(size: 13))
                .foregroundStyle(Palette.muted)
                .position(x: Layout.size.width / 2, y: 338)
        }
        .frame(width: Layout.size.width, height: Layout.size.height)
        .environment(\.colorScheme, .dark)
    }
}

@main
struct RenderBackground {
    @MainActor static func main() throws {
        let output = URL(fileURLWithPath: CommandLine.arguments[1])
        try FileManager.default.createDirectory(at: output, withIntermediateDirectories: true)
        for scale in [1, 2] {
            let renderer = ImageRenderer(content: Background())
            renderer.scale = CGFloat(scale)
            guard let image = renderer.cgImage,
                  let png = NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:]) else {
                throw CocoaError(.fileWriteUnknown)
            }
            try png.write(to: output.appendingPathComponent(scale == 1 ? "background.png" : "background@2x.png"))
        }
    }
}
