import AppKit
import PerryOverlay
import SwiftUI

enum PerryTheme {
    enum Colors {
        static let canvas = color(light: 0xFAF7F2, dark: 0x000000)
        static let surface = color(light: 0xFFFFFF, dark: 0x161413)
        static let chip = color(light: 0xF0ECE6, dark: 0x242120)
        static let text = color(light: 0x0F0D0C, dark: 0xFFF9EF)
        static let textSecondary = color(light: 0x5F5A57, dark: 0xB3AFAD)
        static let textTertiary = color(light: 0x6B6663, dark: 0x94908E)
        static let icon = color(light: 0x3D3936, dark: 0xD8D3CC)
        static let iconNS = nsColor(light: 0x3D3936, dark: 0xD8D3CC)
        static let subtleSeparator = color(light: 0xDDD8D2, dark: 0x2E2B29)
        static let primaryAction = color(light: 0x0F0D0C, dark: 0xFFF9EF)
        static let onPrimaryAction = color(light: 0xFFF9EF, dark: 0x080707)
        static let crown = Color.black
        static func veil(_ opacity: Double) -> Color { Color.white.opacity(opacity) }
        static let accent = color(light: 0xB84300, dark: PerryOverlayTheme.Colors.accentRGB)
        static let onAccent = color(light: 0xFFFFFF, dark: 0x080707)
        static let success = color(light: 0x1A7535, dark: 0x30D158)
        static let caution = color(light: 0x7A5D00, dark: 0xFFD60A)
        static let danger = color(light: 0xC4121F, dark: 0xFF5D62)

        private static func color(light: Int, dark: Int) -> Color {
            Color(nsColor: nsColor(light: light, dark: dark))
        }

        private static func nsColor(light: Int, dark: Int) -> NSColor {
            NSColor(name: nil) { appearance in
                let rgb = appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua ? dark : light
                return NSColor(srgbRed: CGFloat((rgb >> 16) & 0xFF) / 255,
                               green: CGFloat((rgb >> 8) & 0xFF) / 255,
                               blue: CGFloat(rgb & 0xFF) / 255,
                               alpha: 1)
            }
        }
    }

    enum Scale {
        static let display = Font.system(size: 27, weight: .semibold)
        static let heading = Font.system(size: 20, weight: .semibold)
        static let input = Font.system(size: 15)
        static let title = Font.system(size: 15, weight: .semibold)
        static let rowTitle = Font.system(size: 14, weight: .semibold)
        static let body = Font.system(size: 13)
        static let chip = Font.system(size: 13, weight: .medium)
        static let button = Font.system(size: 13, weight: .semibold)
        static let secondary = Font.system(size: 12)
        static let keycap = Font.system(size: 12, weight: .medium)
        static let code = Font.system(size: 12, design: .monospaced)
        static let meta = Font.system(size: 11, weight: .medium).monospacedDigit()
        static let section = Font.system(size: 11, weight: .semibold)
        static let close = Font.system(size: 12, weight: .semibold)
        static let monoSmall = Font.system(size: 11, design: .monospaced)
        static let value = Font.callout.monospacedDigit()
    }

    enum Tracking {
        static let display = CGFloat(-0.9)
        static let heading = CGFloat(-0.5)
        static let title = CGFloat(-0.2)
    }

    enum Icon {
        static let utility = Font.system(size: 13, weight: .medium)
        static let rail = Font.system(size: 13)
        static let status = Font.system(size: 13, weight: .semibold)
        static let slot = CGFloat(28)
        static let hit = CGFloat(28)
    }

    enum Spacing {
        static let tight = CGFloat(2)
        static let control = CGFloat(6)
        static let inline = CGFloat(8)
        static let header = CGFloat(10)
        static let section = CGFloat(12)
        static let panelInset = CGFloat(16)
    }

    enum Radius {
        static let control = CGFloat(8)
        static let card = CGFloat(14)
        static let panel = CGFloat(22)
    }

    enum Sizing {
        static let wordmarkHeight = CGFloat(22)
        static let panelWidth = CGFloat(480)
        static let panelHeight = CGFloat(380)
        static let onboardingContentWidth = CGFloat(560)
        static let statusDot = CGFloat(7)
        static let speechRateValueWidth = CGFloat(40)
        static let realtimeRateValueWidth = CGFloat(48)
        static let captionOpacityValueWidth = CGFloat(44)
        static let filePreviewMinimumHeight = CGFloat(140)
    }

    enum Motion {
        static let panelStateChange = Animation.easeOut(duration: 0.16)
        static let snap = Animation.snappy(duration: 0.16)
        static let glide = Animation.spring(response: 0.32, dampingFraction: 0.86)
        static let enter = Animation.timingCurve(0.23, 1, 0.32, 1, duration: 0.5)
        static let exit = Animation.timingCurve(0.23, 1, 0.32, 1, duration: 0.18)
        static let progress = Animation.timingCurve(0.23, 1, 0.32, 1, duration: 0.32)
        static let draw = Animation.timingCurve(0.65, 0, 0.35, 1, duration: 0.9)
        static let open = Animation.spring(response: 0.36, dampingFraction: 0.78)
        static let close = Animation.spring(response: closeTime, dampingFraction: 0.95)
        static let closeTime = 0.30
        static let resize = Animation.spring(response: 0.32, dampingFraction: 0.90)
        static let contentIn = Animation.easeOut(duration: 0.16).delay(0.04)
        static let contentOut = Animation.easeOut(duration: contentOutTime)
        static let contentOutTime = 0.10
        static let reduced = Animation.easeInOut(duration: reducedTime)
        static let reducedTime = 0.15
        static let reducedResize = Animation.easeInOut(duration: 0.18)
    }
}

extension View {
    func displayType() -> some View {
        font(PerryTheme.Scale.display).tracking(PerryTheme.Tracking.display)
    }

    func headingType() -> some View {
        font(PerryTheme.Scale.heading).tracking(PerryTheme.Tracking.heading)
    }

    func titleType() -> some View {
        font(PerryTheme.Scale.title).tracking(PerryTheme.Tracking.title)
    }
}
