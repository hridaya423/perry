import SwiftUI

struct PlanMemorySection: View {
    let memory: PlanMemory
    @AppStorage(PerryPreferences.$remembersPlans.key) private var remembersPlans = PerryPreferences.$remembersPlans.fallback
    @State private var count = 0
    @State private var failed = false

    var body: some View {
        SettingsCard(title: "Learned requests", footer: footer) {
            SettingsRow(title: "Remember what worked") {
                Toggle("Remember what worked", isOn: $remembersPlans)
                    .labelsHidden()
                    .toggleStyle(.switch)
            }
            SettingsDivider()
            SettingsRow(title: count == 0 ? "Nothing learned yet" : "\(count) \(count == 1 ? "request" : "requests") learned") {
                Button("Forget", role: .destructive, action: forget)
                    .disabled(count == 0)
                    .accessibilityLabel("Forget learned requests")
            }
        }
        .onAppear { count = memory.count }
    }

    private var footer: String {
        failed
            ? "Perry couldn’t delete the file. Try again."
            : "The second time you ask for something, Perry does it without asking a brain. It keeps the names of the buttons it used and a scrambled form of your request, on this Mac only. What you type or search for is never kept."
    }

    private func forget() {
        do {
            try memory.forgetEverything()
            failed = false
        } catch {
            failed = true
        }
        count = memory.count
    }
}
