import PerryBrain
import SwiftUI

struct BrainChoiceSection: View {
    @ObservedObject var brain: BrainController
    @ObservedObject var local: LocalBrain
    let catalog: RuntimeCatalog
    @State private var profile = MachineProfile.current()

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
            CloudBrainList(brain: brain, selection: selection) { row in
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
                    VStack(alignment: .leading, spacing: 2) {
                        Text("On this Mac")
                        Text(localCapability)
                            .settingNote()
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    Spacer(minLength: 0)
                }
                .settingsRowPadding()
                .contentShape(Rectangle())
            }
            .buttonStyle(.pressable)
            .accessibilityAddTraits(brain.modelChoice == .local ? .isSelected : [])
        }
        detail
            .task { await brain.refreshSetupStates(using: catalog) }
    }

    private var localCapability: String {
        if local.phase == .ready { return "Works offline. Nothing leaves this Mac." }
        if profile.appleIntelligenceAvailable { return "Works offline. Answers in text until a brain is set up." }
        return "Works offline once a brain is set up."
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
                if brain.claudeCodeAvailable {
                    modelPicker(BrainController.claudeCodeModels, selection: Binding(get: { brain.claudeCodeModel }, set: { brain.claudeCodeModel = $0 }))
                } else {
                    Text("Claude Code isn’t installed. Install it, sign in with `claude`, then come back.")
                        .fixedSize(horizontal: false, vertical: true)
                        .settingsRowPadding()
                }
            }
        case .acp:
            SettingsCard(title: "Coding agent") {
                VStack(alignment: .leading, spacing: 10) {
                    AcpAgentSection(brain: brain)
                }
                .settingsRowPadding()
                if brain.acpAgent?.id == AntigravityProvider.agentID {
                    SettingsDivider()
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

    private func modelPicker(
        _ options: [BrainController.ModelOption], detail: String = "Automatic answers quick questions with a fast model and bigger tasks with a stronger one.",
        selection: Binding<String?>
    ) -> some View {
        SettingsPicker(title: "Model", detail: detail, selection: selection) {
            ForEach(options, id: \.self) { option in
                Text(option.title).tag(option.id)
            }
        }
    }
}
