import AppKit
import PerryBrain
import PerryCore
import PerryGuide
import SwiftUI

struct PrivacySettingsPage: View {
    let controller: AppController
    @State private var permissions: PerryPermissionSnapshot?
    @State private var showReportProblem = false
    @AppStorage(PerryPreferences.$workspaceRoot.key) private var workspaceRoot: String?
    @AppStorage(PerryPreferences.$hidePersonalDetails.key) private var hidePersonalDetails = false
    @AppStorage(PerryPreferences.$historyDays.key) private var historyDays = 30

    var body: some View {
        SettingsScroll {
            if let permissions, !missing(permissions).isEmpty {
                SettingsCard(title: "Perry needs these") {
                    ForEach(Array(missing(permissions).enumerated()), id: \.element.pane) { index, need in
                        if index > 0 { SettingsDivider() }
                        SettingsRow(title: need.pane.displayName(), detail: need.why) {
                            Button("Turn on…") { fix(need.pane) }
                                .accessibilityLabel("Turn on \(need.pane.displayName()) permission")
                        }
                    }
                }
            }
            SettingsCard(footer: "Perry never opens password managers, and asks before it looks at a banking, sign-in or payment window.") {
                Toggle(isOn: $hidePersonalDetails) {
                    Text("Hide personal details from cloud brains")
                    Text("Swaps names, emails, numbers and keys for placeholders, except in pictures.").settingNote()
                }
                .settingsRowPadding()
                SettingsDivider()
                SettingsPicker(title: "Keep one-time requests", selection: $historyDays) {
                    Text("7 days").tag(7)
                    Text("30 days").tag(30)
                    Text("90 days").tag(90)
                    Text("1 year").tag(365)
                    Text("Forever").tag(0)
                }
                SettingsDivider()
                SettingsRow(title: "What Perry did") {
                    Button("Show") { controller.subsystems.homeController.openHome(selection: .history) }
                }
            }
            MemorySettings(controller: controller)
            SettingsAdvanced {
                SettingsCard {
                    SettingsRow(title: "Work folder", detail: (WorkspaceScope.root.path as NSString).abbreviatingWithTildeInPath) {
                        Button("Choose…", action: chooseWorkspace)
                    }
                    SettingsDivider()
                    SettingsRow(title: "Activity log") {
                        Button("Export…") { controller.exportActivityLog() }
                    }
                    SettingsDivider()
                    SettingsRow(title: "Report a problem") {
                        Button("Report…") { showReportProblem = true }
                    }
                    SettingsDivider()
                    SettingsRow(title: "Erase all Perry data", detail: "Tasks, history, memory, settings, saved sign-ins, downloaded brains and voices, and the ~/PerryDemo folder.") {
                        Button("Erase all…", role: .destructive) {
                            NotificationCenter.default.post(name: .perryWipeDataRequested, object: nil)
                        }
                    }
                }
            }
        }
        .task { permissions = await PerryPermissionSnapshot.probe() }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            Task { permissions = await PerryPermissionSnapshot.probe() }
        }
        .notchDialog(
            "Report a problem",
            isPresented: $showReportProblem,
            message: "Export the diagnostics file, then attach it to a new issue on GitHub. It holds setup and permission details, never your messages or files. Perry doesn’t upload anything."
        ) {
            var actions = [NotchDialog.Action("Export diagnostics") { controller.exportDiagnostics() }]
            if let url = Self.issuesURL {
                actions.append(NotchDialog.Action("Open GitHub") { NSWorkspace.shared.open(url) })
            }
            return actions
        }
    }

    private func missing(_ permissions: PerryPermissionSnapshot) -> [(pane: PrivacyPane, why: String)] {
        let all: [(pane: PrivacyPane, why: String, granted: Bool)] = [
            (.accessibility, "To read and act in your apps.", permissions.accessibility),
            (.screenRecording, "To see your windows. macOS may ask you to reopen Perry.", permissions.screenRecording.isUsable),
            (.microphone, "To hear you.", permissions.microphone.isUsable),
            (.inputMonitoring, "To notice your shortcuts in other apps.", permissions.inputMonitoring),
        ]
        return all.filter { !$0.granted }.map { (pane: $0.pane, why: $0.why) }
    }

    private func chooseWorkspace() {
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        panel.allowsMultipleSelection = false
        panel.directoryURL = WorkspaceScope.root
        panel.prompt = "Use as work folder"
        guard panel.runModal() == .OK, let url = panel.url else { return }
        WorkspaceScope.setRoot(url)
    }

    private func fix(_ pane: PrivacyPane) {
        Task {
            if pane == .microphone {
                _ = await PerryPermissionProbe.requestMicrophone()
                pane.open()
            } else {
                await PermissionGuideCoordinator.guide(pane)
            }
        }
    }

    private static var issuesURL: URL? {
        guard let raw = Bundle.main.object(forInfoDictionaryKey: "PerryIssuesURL") as? String,
              !raw.isEmpty,
              !raw.hasPrefix("$(") else { return nil }
        return URL(string: raw)
    }
}

private struct MemorySettings: View {
    let controller: AppController
    @AppStorage(PerryPreferences.$remembersPlans.key) private var remembersPlans = PerryPreferences.$remembersPlans.fallback
    @State private var enabled = false
    @State private var records: [MemoryRecord] = []
    @State private var showsNotes = false
    @State private var confirmsErase = false
    @State private var error: String?

    var body: some View {
        SettingsCard(title: "Memory", footer: "Stored on this Mac, never synced. Tell Perry anything it should know about you.") {
            Toggle("Remember things about me", isOn: $enabled)
                .settingsRowPadding()
                .onChange(of: enabled) { _, value in
                    Task { await controller.setMemoryEnabled(value) }
                }
            SettingsDivider()
            Toggle("Do repeated requests faster", isOn: $remembersPlans)
                .settingsRowPadding()
            if !records.isEmpty {
                SettingsDivider()
                SettingsRow(title: "\(records.count) \(records.count == 1 ? "note" : "notes")") {
                    Button(showsNotes ? "Hide" : "Show") { showsNotes.toggle() }
                }
                if showsNotes { ForEach(records, content: note) }
            }
            SettingsDivider()
            SettingsRow(title: "Forget everything", detail: "Notes, your profile and what Perry learned from requests.") {
                Button("Forget…", role: .destructive) { confirmsErase = true }
            }
        }
        .task(reload)
        .notchDialog(
            "Forget everything?",
            isPresented: $confirmsErase,
            message: "I’ll forget every note, your profile and the requests I learned. This can’t be undone."
        ) {
            [NotchDialog.Action("Forget everything", role: .destructive) {
                Task {
                    if await controller.eraseMemory() {
                        await reload()
                    } else {
                        error = "I couldn’t erase my memory. Try again, or use Erase all Perry data under Advanced."
                    }
                }
            }]
        }
        .settingsErrorDialog($error)
    }

    private func note(_ record: MemoryRecord) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                Text(record.summary)
                    .fixedSize(horizontal: false, vertical: true)
                Text(record.expiresAt.map { "Until \($0.formatted(.dateTime.month(.abbreviated).day()))" }
                    ?? record.createdAt.formatted(.relative(presentation: .named)))
                    .settingNote()
            }
            Spacer(minLength: 8)
            Button {
                forget(record)
            } label: {
                Image(systemName: "xmark")
                    .font(PerryTheme.Icon.utility)
                    .imageScale(.small)
                    .foregroundStyle(PerryTheme.Colors.icon)
                    .frame(width: 22, height: 22)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.pressable)
            .help("Forget this")
            .accessibilityLabel("Forget: \(record.summary)")
        }
        .settingsRowPadding()
    }

    @Sendable
    private func reload() async {
        enabled = await controller.currentMemoryConfiguration().enabled
        records = await controller.memories()
    }

    private func forget(_ record: MemoryRecord) {
        Task {
            if await controller.forgetMemory(record.id) {
                records.removeAll { $0.id == record.id }
            } else {
                error = "I couldn’t forget that note. Try again."
            }
        }
    }
}
