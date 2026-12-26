import PerryBrain
import PerryGuide
import SwiftUI

enum SettingsPage: String, CaseIterable {
    case general
    case voice
    case brain
    case privacy

    /// The last page someone had open may be one that has since moved into another.
    init(stored: String) {
        switch stored {
        case "shortcuts": self = .general
        case "dictation": self = .voice
        case "runtimes": self = .brain
        case "memory", "you", "safety": self = .privacy
        default: self = SettingsPage(rawValue: stored) ?? .general
        }
    }

    var title: String {
        switch self {
        case .general: "General"
        case .voice: "Voice"
        case .brain: "Brain"
        case .privacy: "Privacy"
        }
    }
}

struct SettingsView: View {
    let controller: AppController
    @AppStorage(PerryPreferences.$settingsTab.key) private var stored = SettingsPage.general.rawValue

    var body: some View {
        Group {
            switch SettingsPage(stored: stored) {
            case .general: GeneralSettingsPage(controller: controller)
            case .voice: VoiceSettingsPage(controller: controller)
            case .brain: BrainSettingsPage(controller: controller)
            case .privacy: PrivacySettingsPage(controller: controller)
            }
        }
        .id(stored)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(PerryTheme.Colors.canvas)
        .tint(PerryTheme.Colors.accent)
        .buttonStyle(InkButtonStyle(.secondary))
        .toggleStyle(InkSwitchStyle())
        .controlSize(.small)
        .font(PerryTheme.Scale.body)
        .foregroundStyle(PerryTheme.Colors.text)
    }
}

struct SettingsTabs: View {
    @AppStorage(PerryPreferences.$settingsTab.key) private var stored = SettingsPage.general.rawValue

    var body: some View {
        HStack(spacing: 2) {
            ForEach(SettingsPage.allCases, id: \.self) { page in
                ChoiceChip(title: page.title, selected: SettingsPage(stored: stored) == page) { stored = page.rawValue }
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Settings")
    }
}

struct SettingsScroll<Content: View>: View {
    @ViewBuilder let content: Content

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                content
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 24)
            .padding(.vertical, 20)
            .countsTowardPageHeight()
        }
    }
}

struct SettingsCard<Content: View>: View {
    var title: String?
    var footer: String?
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if let title {
                Text(title)
                    .font(PerryTheme.Scale.section)
                    .foregroundStyle(PerryTheme.Colors.textSecondary)
                    .padding(.leading, 4)
                    .accessibilityAddTraits(.isHeader)
            }
            VStack(alignment: .leading, spacing: 0) {
                content
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.vertical, 4)
            .background(PerryTheme.Colors.surface, in: RoundedRectangle(cornerRadius: PerryTheme.Radius.card, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: PerryTheme.Radius.card, style: .continuous)
                    .strokeBorder(PerryTheme.Colors.veil(0.05), lineWidth: 1)
            )
            if let footer {
                Text(footer)
                    .settingNote()
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.horizontal, 4)
            }
        }
    }
}

struct SettingsDivider: View {
    var body: some View {
        Rectangle()
            .fill(PerryTheme.Colors.subtleSeparator)
            .frame(height: 1)
            .padding(.leading, PerryTheme.Spacing.panelInset)
    }
}

struct SettingsRow<Accessory: View>: View {
    let title: String
    var detail: String?
    @ViewBuilder let accessory: Accessory

    var body: some View {
        HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                    .font(PerryTheme.Scale.body)
                if let detail {
                    Text(detail)
                        .settingNote()
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            Spacer(minLength: 8)
            accessory
        }
        .settingsRowPadding()
    }
}

struct SettingsPicker<Value: Hashable, Options: View>: View {
    let title: String
    var detail: String?
    @Binding var selection: Value
    @ViewBuilder let options: Options

    var body: some View {
        SettingsRow(title: title, detail: detail) {
            Picker(title, selection: $selection) { options }
                .labelsHidden()
                .fixedSize()
        }
    }
}

struct SettingsAdvanced<Content: View>: View {
    var title = "Advanced"
    @ViewBuilder let content: Content
    @State private var expanded = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Button {
                withAnimation(reduceMotion ? nil : PerryTheme.Motion.snap) { expanded.toggle() }
            } label: {
                HStack(spacing: 6) {
                    Image(systemName: "chevron.right")
                        .imageScale(.small)
                        .rotationEffect(.degrees(expanded ? 90 : 0))
                    Text(title)
                        .font(PerryTheme.Scale.section)
                }
                .foregroundStyle(PerryTheme.Colors.textSecondary)
                .padding(.leading, 4)
                .contentShape(Rectangle())
            }
            .buttonStyle(.pressable)
            .accessibilityAddTraits(.isHeader)
            .accessibilityValue(expanded ? "Expanded" : "Collapsed")
            if expanded {
                VStack(alignment: .leading, spacing: 20) { content }
                    .padding(.top, 4)
            }
        }
    }
}

extension View {
    func settingsRowPadding() -> some View {
        padding(.horizontal, PerryTheme.Spacing.panelInset).padding(.vertical, PerryTheme.Spacing.section)
    }

    func settingsErrorDialog(_ error: Binding<String?>) -> some View {
        notchDialog(
            "Perry couldn’t save that setting",
            item: error,
            message: error.wrappedValue ?? "Perry couldn’t do that. Try again.",
            cancelTitle: "Close"
        ) { _ in [] }
    }
}

extension View {
    func settingNote() -> some View {
        font(PerryTheme.Scale.secondary)
            .foregroundStyle(PerryTheme.Colors.textSecondary)
    }
}

extension Notification.Name {
    static let perryWipeDataRequested = Notification.Name("perry.wipeDataRequested")
}

extension AppController {
    func showSettings() { subsystems.homeController.openHome(selection: .settings) }

    func openSettings(_ page: SettingsPage) {
        PerryPreferences.settingsTab = page.rawValue
        showSettings()
    }

    func setNotchMark(_ enabled: Bool) {
        PerryPreferences.notchStatusEnabled = enabled
        if enabled {
            subsystems.notchStatus.update(
                isRecording: subsystems.routineLibrary.isRecording,
                backgroundCount: lastBackgroundCount,
                awaitingApproval: lastAwaitingApprovalCount
            )
        }
        subsystems.notchPresence.screenLayoutChanged()
    }

    var memoryFiles: MemoryFiles? {
        subsystems.storageDirectory.map { MemoryFiles(directory: $0.appendingPathComponent("memory", isDirectory: true)) }
    }

    func memories() async -> [MemoryRecord] {
        await subsystems.memoryStore.snapshot().sorted { $0.createdAt > $1.createdAt }
    }

    func forgetMemory(_ id: UUID) async -> Bool {
        guard !maintenance.isErasureInProgress else { return false }
        return await subsystems.memoryStore.forget(id)
    }

    func eraseMemory() async -> Bool {
        guard !maintenance.isErasureInProgress, await subsystems.memoryStore.wipe(),
              (try? subsystems.planMemory.forgetEverything()) != nil else { return false }
        guard let memory = subsystems.storageDirectory?.appendingPathComponent("memory", isDirectory: true) else { return true }
        for name in ["PROFILE.md", "CONTEXT.md"] {
            try? FileManager.default.removeItem(at: memory.appendingPathComponent(name))
        }
        return true
    }

    func currentMemoryConfiguration() async -> MemoryConfiguration {
        await subsystems.memoryStore.currentConfiguration()
    }

    func setMemoryEnabled(_ enabled: Bool) async {
        guard !maintenance.isErasureInProgress else { return }
        let current = await subsystems.memoryStore.currentConfiguration()
        await subsystems.memoryStore.setConfiguration(
            MemoryConfiguration(enabled: enabled, categoryToggles: current.categoryToggles)
        )
    }
}
