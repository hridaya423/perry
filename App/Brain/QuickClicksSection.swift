import SwiftUI

struct QuickClicksSection: View {
    @ObservedObject var brain: BrainController
    @AppStorage(PerryPreferences.$actsWhileTalking.key) private var actsWhileTalking = PerryPreferences.$actsWhileTalking.fallback

    var body: some View {
        SettingsCard(title: "Quick clicks", footer: footer) {
            SettingsRow(title: "Start while you're still talking") {
                Toggle("Start while you're still talking", isOn: $actsWhileTalking)
                    .labelsHidden()
                    .toggleStyle(.switch)
            }
            SettingsDivider()
            SettingsRow(title: "Fast brain") {
                Picker("Fast brain", selection: Binding(get: { brain.quickProfileID ?? "" }, set: { brain.quickProfileID = $0.isEmpty ? nil : $0 })) {
                    Text("Same as Perry’s brain").tag("")
                    ForEach(brain.profiles) { profile in
                        Text("\(profile.displayName): \((profile.models.fast as NSString).lastPathComponent)").tag(profile.id)
                    }
                }
                .labelsHidden()
                .fixedSize()
                .disabled(brain.profiles.isEmpty)
            }
            if brain.quickProfileID != nil {
                SettingsDivider()
                SettingsRow(title: "Send a picture when Perry can't read an app") {
                    Toggle("Send a picture when Perry can't read an app", isOn: $brain.quickPicturesAllowed)
                        .labelsHidden()
                        .toggleStyle(.switch)
                }
            }
        }
    }

    private var footer: String {
        let names = "Plans simple requests in one go. Perry sends it what you said, the text and control names in the window, and the app’s menu commands"
            + (actsWhileTalking ? ", starting while you talk" : "")
        guard brain.quickProfileID != nil else {
            return [.local, .acp].contains(brain.modelChoice)
                ? "Your brain is too slow to plan ahead, so nothing is sent early. Add an API key above to do simple requests faster."
                : names + ", never a picture."
        }
        return brain.quickPicturesAllowed
            ? names + ". If an app has no names to read, Perry sends it a picture of that window. The model must be able to see pictures."
            : names + ", never a picture."
    }
}
