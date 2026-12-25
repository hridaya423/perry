import AppKit
import PerryOverlay
import SwiftUI

struct LeadDisc: View {
    let systemImage: String
    let tint: Color
    var nudge = CGFloat(0)

    var body: some View {
        Image(systemName: systemImage)
            .font(PerryTheme.Icon.status)
            .foregroundStyle(tint)
            .offset(y: nudge)
            .frame(width: PerryTheme.Icon.slot, height: PerryTheme.Icon.slot)
            .background(tint.opacity(0.18), in: Circle())
    }
}

struct SymbolTile: View {
    let systemImage: String
    var selected = false
    var size: CGFloat = 22

    var body: some View {
        Image(systemName: systemImage)
            .font(.system(size: size * 0.48, weight: .semibold))
            .foregroundStyle(selected ? PerryTheme.Colors.onAccent : PerryTheme.Colors.icon)
            .frame(width: size, height: size)
            .background(selected ? PerryTheme.Colors.accent : PerryTheme.Colors.chip, in: RoundedRectangle(cornerRadius: size * 0.29, style: .continuous))
            .accessibilityHidden(true)
    }
}

struct PerryFaceTile: View {
    let tint: Color
    var face: PerryCharacterPose.Face = .open
    var size: CGFloat = 38

    var body: some View {
        var pose = PerryCharacterPose()
        pose.face = face
        return PerryCharacterView(pose: pose, size: size * 0.72, tint: tint)
            .frame(width: size, height: size)
            .background(tint.opacity(0.13), in: RoundedRectangle(cornerRadius: size * 0.29, style: .continuous))
            .accessibilityHidden(true)
    }
}

struct StatusMark: View {
    enum Kind {
        case ok
        case attention
        case failed

        var systemImage: String {
            switch self {
            case .ok: "checkmark"
            case .attention: "exclamationmark.triangle"
            case .failed: "xmark"
            }
        }

        var tint: Color {
            switch self {
            case .ok: PerryTheme.Colors.success
            case .attention: PerryTheme.Colors.caution
            case .failed: PerryTheme.Colors.danger
            }
        }
    }

    let kind: Kind
    var tint: Color?

    init(_ kind: Kind, tint: Color? = nil) {
        self.kind = kind
        self.tint = tint
    }

    var body: some View {
        Image(systemName: kind.systemImage)
            .fontWeight(.semibold)
            .foregroundStyle(tint ?? kind.tint)
    }
}

struct StatusLabel: View {
    let title: String
    let kind: StatusMark.Kind
    var tint: Color?

    init(_ title: String, _ kind: StatusMark.Kind, tint: Color? = nil) {
        self.title = title
        self.kind = kind
        self.tint = tint
    }

    var body: some View {
        Label {
            Text(title)
        } icon: {
            StatusMark(kind, tint: tint)
        }
    }
}

struct LeadSpinner: View {
    @State private var spinning = false

    var body: some View {
        Circle()
            .trim(from: 0, to: 0.72)
            .stroke(PerryTheme.Colors.accent, style: StrokeStyle(lineWidth: 1.8, lineCap: .round))
            .frame(width: 14, height: 14)
            .rotationEffect(.degrees(spinning ? 360 : 0))
            .animation(.linear(duration: 0.9).repeatForever(autoreverses: false), value: spinning)
            .frame(width: PerryTheme.Icon.slot, height: PerryTheme.Icon.slot)
            .background(PerryTheme.Colors.accent.opacity(0.18), in: Circle())
            .onAppear { spinning = true }
    }
}

struct RadioMark: View {
    let selected: Bool

    var body: some View {
        Circle()
            .strokeBorder(selected ? PerryTheme.Colors.accent : PerryTheme.Colors.icon, lineWidth: 1.5)
            .frame(width: 15, height: 15)
            .overlay {
                if selected {
                    Circle().fill(PerryTheme.Colors.accent).frame(width: 7, height: 7)
                }
            }
            .accessibilityHidden(true)
    }
}

struct ReturnHint: View {
    var body: some View {
        Image(systemName: "return")
            .font(PerryTheme.Scale.body.weight(.semibold))
            .imageScale(.small)
            .opacity(0.55)
            .accessibilityHidden(true)
    }
}

@MainActor
enum AppIcons {
    private static var cache: [String: NSImage?] = [:]

    static func installed(bundleID: String) -> NSImage? {
        if let cached = cache[bundleID] { return cached }
        let image = NSWorkspace.shared.urlForApplication(withBundleIdentifier: bundleID)
            .map { NSWorkspace.shared.icon(forFile: $0.path) }
        cache[bundleID] = image
        return image
    }
}

enum BrandCatalog {
    static let bundleIDs = [
        "chatgpt": ["com.openai.chat", "com.openai.codex"],
        "claude": ["com.anthropic.claudefordesktop"],
    ]
}

struct BrandMark: View {
    let id: String
    var name: String?
    var bundleID: String?
    var size = PerryTheme.Icon.slot

    var body: some View {
        mark
            .frame(width: size, height: size)
            .accessibilityHidden(true)
    }

    @ViewBuilder
    private var mark: some View {
        if let image = installedIcon {
            Image(nsImage: image).resizable().scaledToFit()
        } else {
            monogram
        }
    }

    private var installedIcon: NSImage? {
        ((BrandCatalog.bundleIDs[id] ?? []) + [bundleID].compactMap { $0 }).lazy
            .compactMap { AppIcons.installed(bundleID: $0) }
            .first
    }

    private var shape: RoundedRectangle {
        RoundedRectangle(cornerRadius: size * 0.225, style: .continuous)
    }

    private var monogram: some View {
        Text(String((name ?? id).prefix(1)).uppercased())
            .font(.system(size: size * 0.5, weight: .semibold))
            .foregroundStyle(PerryTheme.Colors.text)
            .frame(width: size, height: size)
            .background(PerryTheme.Colors.chip, in: shape)
    }
}
