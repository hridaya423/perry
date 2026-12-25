import AppKit
import AVFoundation
import PerryBrain
import PerryCore
import PerryOverlay
import SwiftUI

struct VoiceSettingsPage: View {
    let controller: AppController
    @AppStorage(PerryPreferences.$speechOutputEnabled.key) private var speechOutputEnabled = true
    @AppStorage(PerryPreferences.$speechRate.key) private var speechRate = 1.0
    @AppStorage(PerryPreferences.$speechVoiceIdentifier.key) private var speechVoiceIdentifier = ""
    @AppStorage(PerryPreferences.$speechEngine.key) private var engineRaw = ""
    @AppStorage(PerryPreferences.$voiceResponseCaptionOpacity.key) private var captionOpacity = PerryBundleConfig.defaultVoiceResponseCaptionOpacity
    @StateObject private var keyCapture = VoiceKeyCapture()
    @State private var cloudVoices: [VoiceService: Result<[CloudVoiceOption], Error>] = [:]
    @State private var pastedKey = ""
    @ObservedObject private var installer = KokoroInstaller.shared
    @ObservedObject private var trial: VoicePreview
    @State private var refresh = 0
    @State private var error: String?

    init(controller: AppController) {
        self.controller = controller
        trial = controller.subsystems.voice.voicePreview
    }

    private var engine: SpeechEngineChoice { SpeechEngineChoice(rawValue: engineRaw) ?? .system }
    private var sample: String { SetupFactsProbe.sample(name: controller.memoryFiles?.profileField("Name") ?? SetupFactsProbe.firstName) }

    var body: some View {
        SettingsScroll {
            SettingsCard(title: "Spoken replies") {
                Toggle("Speak replies", isOn: $speechOutputEnabled)
                    .settingsRowPadding()
                    .onChange(of: speechOutputEnabled) { _, _ in save() }
                SettingsDivider()
                SettingsPicker(title: "Voice", detail: engineDetail, selection: Binding(get: { engine.rawValue }, set: { engineRaw = $0 })) {
                    Text("Natural voice on this Mac").tag(SpeechEngineChoice.kokoro.rawValue)
                    Text("Apple voice").tag(SpeechEngineChoice.system.rawValue)
                    Divider()
                    ForEach(VoiceService.allCases) { service in
                        Text(service.name).tag(SpeechEngineChoice.cloud(service).rawValue)
                    }
                }
                if let failure = trial.failure {
                    SettingsDivider()
                    StatusLabel(failure, .attention)
                        .font(PerryTheme.Scale.body)
                        .settingsRowPadding()
                }
                engineRows
                SettingsDivider()
                SettingsRow(title: "Speed") {
                    InkSlider(value: $speechRate, range: 0.5...1.5, step: 0.1, label: "Speech speed")
                        .frame(width: 180)
                        .onChange(of: speechRate) { _, _ in save() }
                    Text("\(speechRate, specifier: "%.1f")×")
                        .font(PerryTheme.Scale.value)
                        .frame(width: PerryTheme.Sizing.speechRateValueWidth, alignment: .trailing)
                }
            }
            SettingsAdvanced {
                PronunciationsCard(controller: controller)
                SettingsCard(title: "Captions") {
                    SettingsRow(title: "Caption opacity") {
                        InkSlider(value: $captionOpacity, range: 0.55...1.0, step: 0.05, label: "Caption opacity")
                            .frame(width: 180)
                        Text("\(captionOpacity * 100, specifier: "%.0f")%")
                            .font(PerryTheme.Scale.value)
                            .frame(width: PerryTheme.Sizing.captionOpacityValueWidth, alignment: .trailing)
                    }
                }
                RealtimeVoiceSection(onError: { error = $0 })
            }
        }
        .settingsErrorDialog($error)
        .task(id: engineRaw) {
            if engine == .kokoro, KokoroVoice.isInstalled { KokoroHelper.shared.warm() }
        }
        .onAppear {
            keyCapture.onSaved = { service, voices in
                cloudVoices[service] = .success(voices)
                engineRaw = SpeechEngineChoice.cloud(service).rawValue
                controller.subsystems.voice.preview(sample, engine: .cloud(service))
            }
        }
        .onDisappear {
            keyCapture.stop()
            trial.ended()
        }
        .onChange(of: installer.downloading) { _, downloading in
            guard !downloading else { return }
            if let failure = installer.failure { error = failure } else { controller.subsystems.voice.preview(sample, engine: .kokoro) }
            refresh += 1
        }
        .onReceive(NotificationCenter.default.publisher(for: AVSpeechSynthesizer.availableVoicesDidChangeNotification)) { _ in refresh += 1 }
    }

    private var engineDetail: String {
        switch engine {
        case .kokoro: "Private and free. Runs on this Mac."
        case .system: "Private and free. Premium voices sound best."
        case .cloud(let service): "\(service.name) speaks your replies. Uses your own key."
        }
    }

    @ViewBuilder
    private var engineRows: some View {
        switch engine {
        case .kokoro:
            if KokoroVoice.isInstalled {
                VoiceChoices(voices: KokoroVoice.voices, preference: PerryPreferences.$kokoroVoice, fallback: KokoroVoice.defaultVoice, waiting: trial.waiting?.voiceID) { id in
                    controller.subsystems.voice.preview(sample, engine: .kokoro, voiceID: id)
                }
            } else {
                SettingsDivider()
                SettingsRow(title: "Download the natural voice", detail: "About 380 MB. It never leaves this Mac.") {
                    if installer.downloading {
                        ProgressView().controlSize(.small)
                    } else {
                        Button("Download") { installer.start() }
                    }
                }
            }
        case .system:
            let voices = VoiceController.recommendedSpeechVoices(limit: 6)
            if voices.isEmpty {
                SettingsDivider()
                SettingsRow(title: "No natural Apple voice yet",
                            detail: "In Spoken Content, open Manage Voices and download Ava (Premium). Perry switches when it arrives.") {
                    Button("Open…", action: openVoiceManager)
                }
            } else {
                ForEach(voices, id: \.identifier) { voice in
                    SettingsDivider()
                    VoiceOptionRow(name: voice.name, detail: voice.quality == .premium ? "Premium" : "Enhanced",
                                   isSelected: voice.identifier == (speechVoiceIdentifier.isEmpty ? VoiceController.speakingVoice?.identifier : speechVoiceIdentifier),
                                   select: {
                                       speechVoiceIdentifier = voice.identifier
                                       save()
                                   },
                                   preview: { controller.subsystems.voice.previewSpeechVoice(voice, text: sample) })
                }
                .id(refresh)
                SettingsDivider()
                SettingsRow(title: "More voices", detail: "Premium voices are free in System Settings.") {
                    Button("Open…", action: openVoiceManager)
                }
            }
        case .cloud(let service):
            if let key = service.storedKey() {
                switch cloudVoices[service] {
                case .success(let voices) where !voices.isEmpty:
                    VoiceChoices(voices: voices, preference: PerryPreferences.cloudVoice(for: service), fallback: service.defaultVoice.id, waiting: trial.waiting?.voiceID) { id in
                        controller.subsystems.voice.preview(sample, engine: .cloud(service), voiceID: id)
                    }
                    .id(service)
                case nil:
                    SettingsDivider()
                    SettingsRow(title: "Loading voices…") { ProgressView().controlSize(.small) }
                        .task(id: service) { await loadVoices(service, key: key) }
                case .failure(let error):
                    retryVoices(service, message: service.voiceErrorMessage(error))
                case .success:
                    retryVoices(service, message: "No voices available for this account.")
                }
                SettingsDivider()
                SettingsRow(title: "\(service.name) key", detail: "Saved in your Keychain.") {
                    Button("Remove") {
                        do {
                            try service.removeStoredKey()
                            cloudVoices[service] = nil
                            refresh += 1
                        } catch {
                            self.error = "I couldn’t remove the \(service.name) key from your Keychain."
                        }
                    }
                }
            } else {
                SettingsDivider()
                SettingsRow(title: "Get your \(service.name) key", detail: keyDetail(service)) {
                    Button("Get key") { keyCapture.getKey(for: service) }
                }
                SettingsDivider()
                HStack(spacing: 8) {
                    SecureField("Or paste a key", text: $pastedKey)
                        .textFieldStyle(.roundedBorder)
                        .onSubmit(submitKey)
                    Button("Save", action: submitKey)
                        .disabled(pastedKey.isEmpty)
                }
                .settingsRowPadding()
            }
        }
    }

    private func keyDetail(_ service: VoiceService) -> String {
        switch keyCapture.state {
        case .waiting(let waiting) where waiting == service: "Sign in, press Create key, then Copy. Perry picks it up."
        case .checking: "Checking the key…"
        case .failed(let message): message
        default: "Perry opens the page and picks up the key when you copy it."
        }
    }

    private func submitKey() {
        keyCapture.submit(pastedKey)
        pastedKey = ""
    }

    private func loadVoices(_ service: VoiceService, key: String) async {
        do {
            let voices = try await service.verify(key: key)
            if !Task.isCancelled { cloudVoices[service] = .success(voices) }
        } catch {
            if !Task.isCancelled { cloudVoices[service] = .failure(error) }
        }
    }

    private func retryVoices(_ service: VoiceService, message: String) -> some View {
        Group {
            SettingsDivider()
            SettingsRow(title: "Couldn’t load voices", detail: message) {
                Button("Try again") { cloudVoices[service] = nil }
            }
        }
    }

    private func openVoiceManager() {
        guard let url = URL(string: "x-apple.systempreferences:com.apple.preference.universalaccess?SpokenContent") else { return }
        NSWorkspace.shared.open(url)
    }

    private func save() {
        controller.subsystems.voice.updateSpeechPreferences(
            SpeechPreferences(
                outputEnabled: speechOutputEnabled,
                rateMultiplier: speechRate,
                voiceIdentifier: speechVoiceIdentifier.isEmpty ? nil : speechVoiceIdentifier
            )
        )
    }
}

private struct VoiceChoices: View {
    let voices: [CloudVoiceOption]
    let waiting: String?
    let preview: (String) -> Void
    @AppStorage private var selected: String
    @State private var query = ""
    @State private var expanded = false

    init(voices: [CloudVoiceOption], preference: Preference<String?>, fallback: String, waiting: String?, preview: @escaping (String) -> Void) {
        self.voices = voices
        self.waiting = waiting
        self.preview = preview
        _selected = AppStorage(wrappedValue: fallback, preference.key)
    }

    private var visible: [CloudVoiceOption] {
        let term = query.trimmingCharacters(in: .whitespacesAndNewlines)
        if !term.isEmpty {
            return voices.filter { $0.name.localizedStandardContains(term) || $0.detail?.localizedStandardContains(term) == true }
        }
        guard voices.count > 6, !expanded else { return voices }
        let rows = voices.prefix(4)
        if let chosen = voices.dropFirst(rows.count).first(where: { $0.id == selected }) {
            return Array(rows.dropLast()) + [chosen]
        }
        return Array(rows)
    }

    var body: some View {
        let matches = visible
        if voices.count > 6 {
            SettingsDivider()
            HStack(spacing: 8) {
                Image(systemName: "magnifyingglass").accessibilityHidden(true)
                TextField("Find a voice or accent", text: $query)
                    .textFieldStyle(.plain)
                    .onSubmit {
                        if matches.count == 1 { selected = matches[0].id }
                    }
                    .onExitCommand { query = "" }
                if query.isEmpty {
                    Button(expanded ? "Show fewer" : "Show all \(voices.count)") { expanded.toggle() }
                        .foregroundStyle(PerryTheme.Colors.accent)
                } else {
                    Button("Clear search", systemImage: "xmark.circle.fill") { query = "" }
                        .labelStyle(.iconOnly)
                }
            }
            .buttonStyle(.plain)
            .font(PerryTheme.Scale.body)
            .foregroundStyle(PerryTheme.Colors.textSecondary)
            .settingsRowPadding()
        }
        if matches.isEmpty {
            Text("No matching voices").settingNote().settingsRowPadding()
        }
        ForEach(matches) { option in
            SettingsDivider()
            VoiceOptionRow(name: option.name, detail: option.detail,
                           isSelected: selected == option.id, isWaiting: waiting == option.id,
                           select: { selected = option.id },
                           preview: { preview(option.id) })
        }
    }
}

private struct VoiceOptionRow: View {
    let name: String
    let detail: String?
    let isSelected: Bool
    var isWaiting = false
    let select: () -> Void
    let preview: () -> Void

    var body: some View {
        HStack(spacing: 10) {
            Button(action: preview) {
                Group {
                    if isWaiting {
                        ProgressView().controlSize(.mini)
                    } else {
                        Image(systemName: "play.fill")
                            .font(PerryTheme.Icon.utility).imageScale(.small)
                    }
                }
                .frame(width: 24, height: 24)
                .background(PerryTheme.Colors.chip, in: Circle())
            }
            .buttonStyle(.pressable)
            .disabled(isWaiting)
            .accessibilityLabel(isWaiting ? "Getting \(name) ready" : "Preview \(name)")
            Button(action: select) {
                HStack(spacing: 8) {
                    Text(name)
                        .font(PerryTheme.Scale.body)
                        .foregroundStyle(PerryTheme.Colors.text)
                    if let detail {
                        Text(detail)
                            .font(PerryTheme.Scale.body)
                            .foregroundStyle(PerryTheme.Colors.textSecondary)
                            .lineLimit(1)
                    }
                    Spacer()
                    if isSelected { StatusMark(.ok) }
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.pressable)
            .accessibilityLabel(detail.map { "\(name), \($0)" } ?? name)
            .accessibilityAddTraits(isSelected ? .isSelected : [])
        }
        .settingsRowPadding()
    }
}

private struct PronunciationsCard: View {
    let controller: AppController
    @State private var entries: [Pronunciation] = []
    @State private var written = ""
    @State private var spoken = ""

    private var store: PronunciationStore { PronunciationStore(directory: controller.subsystems.storageDirectory) }

    var body: some View {
        SettingsCard(title: "Pronunciations", footer: "Perry says these names your way and hears them better too.") {
            ForEach(entries) { entry in
                HStack(spacing: 10) {
                    Button { controller.subsystems.voice.speak(entry.written) } label: {
                        Image(systemName: "play.fill")
                            .font(PerryTheme.Icon.utility).imageScale(.small)
                            .frame(width: 24, height: 24)
                            .background(PerryTheme.Colors.chip, in: Circle())
                    }
                    .buttonStyle(.pressable)
                    .accessibilityLabel("Say \(entry.written)")
                    Text(entry.written).font(PerryTheme.Scale.body)
                    Text("says “\(entry.spoken)”").font(PerryTheme.Scale.body).foregroundStyle(PerryTheme.Colors.textSecondary)
                    Spacer()
                    Button {
                        try? store.remove(written: entry.written)
                        entries = store.entries()
                    } label: { Image(systemName: "minus.circle") }
                    .buttonStyle(.pressable)
                    .foregroundStyle(PerryTheme.Colors.icon)
                    .accessibilityLabel("Remove \(entry.written)")
                }
                .settingsRowPadding()
                SettingsDivider()
            }
            HStack(spacing: 8) {
                TextField("Name", text: $written).textFieldStyle(.roundedBorder)
                TextField("Say it like", text: $spoken).textFieldStyle(.roundedBorder)
                    .onSubmit(add)
                Button("Add", action: add)
                    .disabled(written.isEmpty || spoken.isEmpty)
            }
            .settingsRowPadding()
        }
        .onAppear { entries = store.entries() }
    }

    private func add() {
        try? store.set(Pronunciation(written: written, spoken: spoken))
        entries = store.entries()
        controller.subsystems.voice.speak(written)
        written = ""
        spoken = ""
    }
}
