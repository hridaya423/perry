import PerryCore
import SwiftUI

struct HearingSettings: View {
    let controller: AppController
    let onError: (String) -> Void
    @AppStorage(PerryPreferences.$dictationLanguage.key) private var languageRaw = "automatic"
    @AppStorage(PerryPreferences.$dictationInputDeviceID.key) private var inputDeviceRaw = 0
    @AppStorage(PerryPreferences.$wakeWordEnabled.key) private var wakeWordEnabled = false
    @State private var inputDevices: [DictationInputDevice] = []
    @ObservedObject private var speech = StreamingSpeechInstaller.shared
    @ObservedObject private var voice: VoiceMode.Status

    init(controller: AppController, onError: @escaping (String) -> Void) {
        self.controller = controller
        self.onError = onError
        voice = controller.subsystems.voiceStatus
    }

    var body: some View {
        SettingsCard(title: "Listening") {
            Toggle(isOn: Binding(get: { voice.isOn }, set: { $0 ? controller.subsystems.voiceMode.start() : controller.subsystems.voiceMode.stop() })) {
                Text("Hands-free")
                if voice.isOn {
                    VoiceModeLine(voice: voice)
                } else {
                    Text(TalkGesture.voiceMode).settingNote()
                }
            }
            .settingsRowPadding()
            SettingsDivider()
            Toggle(isOn: $wakeWordEnabled) {
                Text("Answer to “hey Perry”")
                Text("Listens on this Mac and keeps no transcript.").settingNote()
            }
            .settingsRowPadding()
            .onChange(of: wakeWordEnabled) { _, value in
                controller.subsystems.voice.updateWakeWordEnabled(value)
            }
            SettingsDivider()
            SettingsPicker(title: "Microphone", selection: $inputDeviceRaw) {
                Text("Automatic").tag(0)
                ForEach(inputDevices) { device in
                    Text(device.isBuiltIn ? "\(device.name) · Built-in" : device.name)
                        .tag(Int(device.id))
                }
            }
            .onChange(of: inputDeviceRaw) { _, _ in update() }
            SettingsDivider()
            SettingsPicker(title: "Language", selection: $languageRaw) {
                Text("Automatic").tag("automatic")
                ForEach(DictationController.supportedLanguageIdentifiers(), id: \.self) { identifier in
                    Text(DictationController.languageName(for: identifier)).tag(identifier)
                }
            }
            .onChange(of: languageRaw) { _, _ in update() }
            if languageRaw == "automatic" ? StreamingSpeechInstaller.isOffered() : StreamingSpeechInstaller.isOffered(language: languageRaw) {
                SettingsDivider()
                SettingsRow(title: "Quicker English", detail: speech.failure ?? "225 MB, runs on this Mac.") {
                    if let progress = speech.progress {
                        Text(progress, format: .percent.precision(.fractionLength(0)))
                            .monospacedDigit()
                            .foregroundStyle(PerryTheme.Colors.textSecondary)
                    } else {
                        Button("Download") { speech.start() }
                    }
                }
            }
        }
        .onAppear { inputDevices = DictationController.availableInputDevices() }
    }

    private func update() {
        do { try controller.updateHearing() } catch { onError(error.localizedDescription) }
    }
}

struct ReplacementsCard: View {
    let controller: AppController
    let onError: (String) -> Void
    @State private var entries: [String: String] = [:]
    @State private var newSpoken = ""
    @State private var newReplacement = ""

    var body: some View {
        SettingsCard(title: "Dictation replacements") {
            ForEach(entries.keys.sorted(), id: \.self) { spoken in
                HStack(spacing: PerryTheme.Spacing.inline) {
                    Text("“\(spoken)” types “\(entries[spoken] ?? "")”")
                    Spacer()
                    Button("Remove") {
                        change { try $0.removeVoiceDictionaryEntry(spoken: spoken) }
                    }
                    .accessibilityLabel("Remove replacement for \(spoken)")
                }
                .settingsRowPadding()
                SettingsDivider()
            }
            HStack(spacing: PerryTheme.Spacing.inline) {
                TextField("Spoken phrase", text: $newSpoken, prompt: Text("When you say"))
                    .labelsHidden()
                    .textFieldStyle(.roundedBorder)
                TextField("Replacement phrase", text: $newReplacement, prompt: Text("Type"))
                    .labelsHidden()
                    .textFieldStyle(.roundedBorder)
                Button("Add") {
                    change { try $0.saveVoiceDictionaryEntry(spoken: trimmed(newSpoken), replacement: trimmed(newReplacement)) }
                    newSpoken = ""
                    newReplacement = ""
                }
                .disabled(trimmed(newSpoken).isEmpty || trimmed(newReplacement).isEmpty)
            }
            .settingsRowPadding()
        }
        .onAppear { change { _ in } }
    }

    private func trimmed(_ text: String) -> String {
        text.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private func change(_ edit: (VoiceController) throws -> Void) {
        do {
            try edit(controller.subsystems.voice)
            entries = try controller.subsystems.voice.voiceDictionaryEntries()
            try controller.updateHearing()
        } catch {
            onError(error.localizedDescription)
        }
    }
}

extension AppController {
    func updateHearing() throws {
        let language = PerryPreferences.dictationLanguage
        let words = try subsystems.voice.voiceDictionaryEntries()
        subsystems.voice.updateDictationPreferences(
            DictationPreferences(
                language: language == "automatic" ? .automatic : .fixed(identifier: language),
                customWords: Array(words.keys) + Array(words.values),
                inputDeviceID: PerryPreferences.dictationInputDeviceID.flatMap { $0 == 0 ? nil : UInt32($0) }
            )
        )
    }
}
