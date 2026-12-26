import AppKit
import PerryBrain
import SwiftUI

struct BrainChoiceSection: View {
    @ObservedObject var brain: BrainController
    @ObservedObject var local: LocalBrain
    let catalog: RuntimeCatalog
    @State private var profile = MachineProfile.current()
    @State private var claudeSignIn: RuntimeAuthenticationCommand?

    private var selection: CloudBrainList.Row? {
        switch brain.modelChoice {
        case .chatGPT: .chatGPT
        case .claudeCode: .claudeCode
        case .acp: brain.acpAgent.map(CloudBrainList.Row.agent)
        case .direct: .apiKey
        case .local: nil
        }
    }

    var body: some View {
        SettingsCard {
            CloudBrainList(brain: brain, selection: selection, explains: false) { row in
                if case .agent(let agent) = row {
                    brain.setAcpAgent(agent)
                } else {
                    brain.modelChoice = row.choice
                }
            }
            SettingsDivider()
            Button { brain.modelChoice = .local } label: {
                HStack(spacing: 10) {
                    RadioMark(selected: brain.modelChoice == .local)
                    Text("On this Mac")
                    Spacer(minLength: 8)
                    Text("Works offline").settingNote()
                }
                .settingsRowPadding()
                .contentShape(Rectangle())
            }
            .buttonStyle(.pressable)
            .accessibilityAddTraits(brain.modelChoice == .local ? .isSelected : [])
        }
        .task { await refresh() }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in Task { await refresh() } }
        detail
    }

    private func refresh() async {
        let setup = await brain.refreshSetupStates(using: catalog)
        claudeSignIn = setup.records.first { $0.id == "cli.claude-code" }?.signInCommand
    }

    @ViewBuilder
    private var detail: some View {
        switch brain.modelChoice {
        case .chatGPT:
            SettingsCard(title: "ChatGPT") {
                HomeConnectionView(brain: brain)
                    .settingsRowPadding()
                SettingsDivider()
                modelPicker(BrainController.chatGPTModels, selection: Binding(get: { brain.chatGPTModel }, set: { brain.chatGPTModel = $0 }))
            }
        case .claudeCode:
            SettingsCard(title: "Claude Code") {
                if let command = claudeSignIn {
                    SettingsRow(title: "Sign in to Claude Code", detail: "Paste the command into Terminal and press Return.") {
                        Button("Copy command and open Terminal") {
                            NSPasteboard.general.clearContents()
                            NSPasteboard.general.setString(command.shellText, forType: .string)
                            NSWorkspace.shared.openApplication(at: URL(fileURLWithPath: "/System/Applications/Utilities/Terminal.app"), configuration: NSWorkspace.OpenConfiguration())
                        }
                    }
                    SettingsDivider()
                }
                if brain.claudeCodeAvailable {
                    modelPicker(BrainController.claudeCodeModels, selection: Binding(get: { brain.claudeCodeModel }, set: { brain.claudeCodeModel = $0 }))
                } else {
                    Text("Claude Code isn’t installed. Install it, sign in, then come back.")
                        .fixedSize(horizontal: false, vertical: true)
                        .settingsRowPadding()
                }
            }
        case .acp:
            if brain.acpAgent?.id == AntigravityProvider.agentID {
                SettingsCard(title: "Antigravity") {
                    modelPicker(BrainController.antigravityModels, detail: "Gemini Helium is used if your account doesn’t offer Sonnet.", selection: Binding(get: { brain.antigravityModel }, set: { brain.antigravityModel = $0 }))
                }
            }
        case .direct:
            SettingsCard(title: "API key") {
                VStack(alignment: .leading, spacing: 10) {
                    ModelProfilesSection(brain: brain)
                }
                .settingsRowPadding()
            }
        case .local:
            LocalBrainView(brain: brain, local: local, profile: profile)
        }
    }

    private func modelPicker(_ options: [BrainController.ModelOption], detail: String? = nil, selection: Binding<String?>) -> some View {
        SettingsPicker(title: "Model", detail: detail, selection: selection) {
            ForEach(options, id: \.self) { option in
                Text(option.title).tag(option.id)
            }
        }
    }
}
