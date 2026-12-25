import AppKit
import PerryCore
import SwiftUI

struct GeneralSettingsPage: View {
    let controller: AppController
    @State private var opensAtLogin = LoginItem.isEnabled
    @AppStorage(PerryPreferences.$notchStatusEnabled.key) private var notchMark = true
    @AppStorage(PerryPreferences.$soundsEnabled.key) private var sounds = true
    @State private var updateNote: String?
    @State private var error: String?

    var body: some View {
        SettingsScroll {
            SettingsCard(footer: LoginItem.needsApproval ? "Approve Perry in System Settings > General > Login Items." : nil) {
                Toggle("Open at login", isOn: $opensAtLogin)
                    .settingsRowPadding()
                    .onChange(of: opensAtLogin) { _, value in
                        guard value != LoginItem.isEnabled else { return }
                        do {
                            try LoginItem.setEnabled(value)
                        } catch {
                            opensAtLogin = LoginItem.isEnabled
                            self.error = error.localizedDescription
                        }
                    }
                SettingsDivider()
                Toggle("Show Perry in the notch", isOn: Binding(get: { notchMark }, set: { controller.setNotchMark($0) }))
                    .settingsRowPadding()
                SettingsDivider()
                Toggle("Sounds", isOn: $sounds)
                    .settingsRowPadding()
            }
            SettingsCard(title: "Shortcuts") {
                ShortcutRecorders(controller: controller)
            }
            SettingsCard(footer: updateNote) {
                SettingsRow(title: "Perry \(Self.version)") {
                    Button("Check for updates") {
                        if case .unavailable = controller.updateNoticeController.availability {
                            updateNote = "This copy of Perry can’t check for updates. Download the latest Perry from its website."
                        } else {
                            controller.updateNoticeController.checkForUpdates()
                        }
                    }
                    Button("Quit") { NSApp.terminate(nil) }
                }
            }
#if DEBUG
            SettingsCard(title: "Developer") {
                SettingsRow(title: "Failure drills and fixtures") {
                    DeveloperMenuButton(controller: controller).frame(width: 28, height: 28)
                }
            }
#endif
        }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            opensAtLogin = LoginItem.isEnabled
        }
        .settingsErrorDialog($error)
    }

    private static var version: String {
        let info = Bundle.main.infoDictionary ?? [:]
        let short = info["CFBundleShortVersionString"] as? String ?? "1.0"
        let build = info["CFBundleVersion"] as? String
        return build.map { "\(short) (\($0))" } ?? short
    }
}
