import SwiftUI

struct QuickClicksSection: View {
    @ObservedObject var brain: BrainController

    var body: some View {
        SettingsCard(title: "Quick clicks", footer: footer) {
            SettingsRow(title: "Fast brain") {
                Picker("Fast brain", selection: Binding(get: { brain.quickProfileID ?? "" }, set: { brain.quickProfileID = $0.isEmpty ? nil : $0 })) {
                    Text("Off").tag("")
                    ForEach(brain.profiles) { profile in
                        Text("\(profile.displayName): \(profile.models.fast)").tag(profile.id)
                    }
                }
                .labelsHidden()
                .fixedSize()
                .disabled(brain.profiles.isEmpty)
            }
        }
    }

    private var footer: String {
        brain.profiles.isEmpty
            ? "Handles simple clicks faster. Add an API key above to choose one."
            : "Handles simple clicks faster. Perry sends it what you said and the names of the controls in the window, never a picture."
    }
}
