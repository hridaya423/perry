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
            SettingsRow(title: "Fast brain") {
                Picker("Fast brain", selection: Binding(get: { brain.quickProfileID ?? "" }, set: { brain.quickProfileID = $0.isEmpty ? nil : $0 })) {
                    Text("Off").tag("")
                    ForEach(brain.profiles) { profile in
                        Text("\(profile.displayName): \((profile.models.fast as NSString).lastPathComponent)").tag(profile.id)
                    }
                }
                .labelsHidden()
                .fixedSize()
                .disabled(brain.profiles.isEmpty)
            }
            if brain.quickProfileID != nil {
                SettingsRow(title: "Send a picture when Perry can't read an app") {
                    Toggle("Send a picture when Perry can't read an app", isOn: $brain.quickPicturesAllowed)
                        .labelsHidden()
                        .toggleStyle(.switch)
                }
            }
        }
    }

    private var footer: String {
        if brain.profiles.isEmpty { return "Handles simple clicks faster. Add an API key above to choose one." }
        let names = "Handles simple clicks faster. Perry sends it what you said and the names of the controls in the window"
        return brain.quickPicturesAllowed && brain.quickProfileID != nil
            ? names + ". If an app has no names to read, Perry sends it a picture of that window. The model must be able to see pictures."
            : names + ", never a picture."
    }
}
