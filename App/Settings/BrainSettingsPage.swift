import PerryBrain
import SwiftUI

struct BrainSettingsPage: View {
    let controller: AppController
    @ObservedObject private var brain: BrainController
    @AppStorage(PerryPreferences.$actsWhileTalking.key) private var actsWhileTalking = PerryPreferences.$actsWhileTalking.fallback
    @AppStorage(PerryPreferences.$earlyChatGPT.key) private var earlyChatGPT = PerryPreferences.$earlyChatGPT.fallback

    init(controller: AppController) {
        self.controller = controller
        brain = controller.subsystems.brain
    }

    var body: some View {
        SettingsScroll {
            BrainChoiceSection(brain: brain, local: controller.subsystems.localBrain, catalog: controller.subsystems.runtimes)
            SettingsAdvanced {
                SettingsCard {
                    Toggle(isOn: $actsWhileTalking) {
                        Text("Start while I’m talking")
                        Text("Sends your words and the names of what’s in the window before you finish.").settingNote()
                    }
                    .settingsRowPadding()
                    if actsWhileTalking, brain.modelChoice == .chatGPT {
                        SettingsDivider()
                        Toggle(isOn: $earlyChatGPT) {
                            Text("Let ChatGPT plan during a pause")
                            Text("While you hold the talk key, Perry may send unfinished words, window text, chat history and memory to ChatGPT. This can use one extra request.").settingNote()
                        }
                        .settingsRowPadding()
                    }
                    if !brain.profiles.isEmpty { fastBrain }
                    if !brain.helpers.isEmpty {
                        SettingsDivider()
                        SettingsPicker(title: "When Perry gets stuck", detail: brain.helperID == nil ? nil : "It gets what you asked, what Perry did and a picture of the window.",
                                       selection: Binding(get: { brain.helperID ?? "" }, set: { brain.helperID = $0.isEmpty ? nil : $0 })) {
                            Text("Same brain, thinking longer").tag("")
                            ForEach(brain.helpers, id: \.id) { Text($0.name).tag($0.id) }
                        }
                    }
                }
                SettingsCard(title: "Other coding agents") {
                    VStack(alignment: .leading, spacing: 10) {
                        AcpAgentSection(brain: brain)
                    }
                    .settingsRowPadding()
                }
            }
        }
    }

    @ViewBuilder
    private var fastBrain: some View {
        SettingsDivider()
        SettingsPicker(title: "Fast brain for simple requests",
                       selection: Binding(get: { brain.quickProfileID ?? "" }, set: { brain.quickProfileID = $0.isEmpty ? nil : $0 })) {
            Text("Same as Perry’s brain").tag("")
            ForEach(brain.profiles) { profile in
                Text("\(profile.displayName): \((profile.models.fast as NSString).lastPathComponent)").tag(profile.id)
            }
        }
        if brain.quickProfileID != nil {
            SettingsDivider()
            Toggle(isOn: $brain.quickPicturesAllowed) {
                Text("Send it pictures")
                Text("Only of windows Perry can’t read as text.").settingNote()
            }
            .settingsRowPadding()
        }
    }
}
