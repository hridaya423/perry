import SwiftUI

struct PlanMemorySection: View {
    let memory: PlanMemory
    @AppStorage(PerryPreferences.$remembersPlans.key) private var remembersPlans = PerryPreferences.$remembersPlans.fallback
    @State private var count = 0
    @State private var isEmpty = true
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
                    .disabled(isEmpty)
                    .accessibilityLabel("Forget learned requests")
            }
        }
        .onAppear { (count, isEmpty) = (memory.count, memory.isEmpty) }
    }

    private var footer: String {
        failed
            ? "Perry couldn’t delete the file. Try again."
            : "The second time you ask for something, Perry does it without asking a brain. It keeps the names of the buttons it used and a scrambled form of your request, on this Mac only. It also keeps the addresses of sites it has worked in, so “my board” means yours. What you type or search for is never kept."
    }

    private func forget() {
        do {
            try memory.forgetEverything()
            failed = false
        } catch {
            failed = true
        }
        (count, isEmpty) = (memory.count, memory.isEmpty)
    }
}
