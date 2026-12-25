import AppKit
import SwiftUI

struct UnsavedInputRecoveryButton: View {
    @ObservedObject var model: HomeModel
    @State private var isPresented = false

    var body: some View {
        if !model.unsavedInputs.isEmpty {
            Button {
                isPresented = true
            } label: {
                StatusLabel("Messages not saved (\(model.unsavedInputs.count))", .attention)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .buttonStyle(.borderless)
            .onChange(of: model.unsavedInputs.count) { _, count in
                if count == 0 { isPresented = false }
            }
            if isPresented {
                ScrollView { UnsavedInputRecoveryView(model: model) }
                    .frame(maxHeight: 180)
                Button("Hide unsaved messages") { isPresented = false }
                    .buttonStyle(.borderless)
            }
        }
    }
}

struct UnsavedInputRecoveryView: View {
    @ObservedObject var model: HomeModel
    @State private var discarding: UUID?

    var body: some View {
        if !model.unsavedInputs.isEmpty {
            VStack(alignment: .leading, spacing: 8) {
                StatusLabel("Messages not saved", .attention)
                    .font(PerryTheme.Scale.rowTitle)
                Text("Keep Perry open or copy your text. Saving again won’t send it.")
                    .font(PerryTheme.Scale.body).foregroundStyle(.secondary)
                ScrollView {
                    VStack(alignment: .leading, spacing: 16) {
                        ForEach(model.unsavedInputs) { input in
                            VStack(alignment: .leading, spacing: 8) {
                                Text(input.request.text).textSelection(.enabled)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                                Text(input.error).font(PerryTheme.Scale.secondary).foregroundStyle(.secondary)
                                    .textSelection(.enabled)
                                HStack {
                                    Button(model.savingInputs.contains(input.id) ? "Saving…" : "Save again") {
                                        model.onRetryInputSave?(input.id)
                                    }
                                    .disabled(model.savingInputs.contains(input.id))
                                    Button("Copy") {
                                        NSPasteboard.general.clearContents()
                                        NSPasteboard.general.setString(input.request.text, forType: .string)
                                    }
                                    Spacer()
                                    Button("Discard", role: .destructive) { discarding = input.id }
                                        .disabled(model.savingInputs.contains(input.id))
                                }
                            }
                        }
                    }
                }
                .frame(maxHeight: 180)
            }
            .padding(16)
            .background(PerryTheme.Colors.surface)
            .notchDialog(
                "Discard this unsaved message?",
                item: $discarding,
                message: "This text hasn’t been saved. You won’t be able to recover it from Perry."
            ) { id in
                [NotchDialog.Action("Discard", role: .destructive) {
                    model.onDiscardUnsavedInput?(id)
                }]
            }
        }
    }
}
