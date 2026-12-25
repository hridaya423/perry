import SwiftUI

struct FirstRequestBeat: View {
    private static let examples = ["Turn on dark mode", "What’s on my screen?"]

    @ObservedObject var director: OnboardingDirector
    @ObservedObject var model: HomeModel
    @StateObject private var listener = OnboardingListener()
    @AppStorage(PerryPreferences.$talkGesture.key) private var talkRaw = Gesture.defaultTalk.rawValue
    @State private var heard = ""
    @State private var draft: String?
    @State private var closing = false
    @FocusState private var focused: Bool
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var talk: Gesture { Gesture(rawValue: talkRaw) ?? .defaultTalk }
    private var typed: String { (draft ?? "").trimmingCharacters(in: .whitespacesAndNewlines) }
    private var listening: Bool { listener.listening && draft == nil }

    var body: some View {
        if closing {
            OnboardingBeatLayout(title: "I’m up here whenever you need me.", message: "\(talk.spoken) any time to talk to me.") {
                EmptyView()
            } detail: {
                EmptyView()
            } actions: {
                EmptyView()
            }
            .task {
                await say("I’m up here whenever you need me. \(talk.said) any time to talk to me.")
                director.skip()
            }
        } else {
            OnboardingBeatLayout(title: "What shall we do first?", message: listening ? "I’m listening. You can also switch to typing." : "\(talk.spoken) to talk, or type here.") {
                EmptyView()
            } detail: {
                VStack(spacing: 12) {
                    if listening { transcript } else { field }
                    HStack(spacing: 8) {
                        ForEach(Self.examples, id: \.self) { example in
                            Button(example) { start(example) }
                                .buttonStyle(RowButtonStyle())
                        }
                    }
                }
            } actions: {
                OnboardingFooter {
                    if listening {
                        Button("Type") { edit(heard) }
                    }
                } primary: {
                    if !listening {
                        Button { start(typed) } label: { OnboardingPrimaryLabel(title: "Start") }
                            .buttonStyle(InkButtonStyle())
                            .controlSize(.large)
                            .keyboardShortcut(.defaultAction)
                            .disabled(typed.isEmpty)
                    }
                } trailing: {
                    Button("Not now") {
                        listener.stop()
                        closing = true
                    }
                }
            }
            .task {
                await say("What shall we do first?")
                guard !Task.isCancelled, draft == nil, !closing else { return }
                listener.start(onPartial: { heard = $0 }, onDone: { text in
                    heard = text
                    start(text)
                })
            }
            .onDisappear { listener.stop() }
        }
    }

    private var transcript: some View {
        HStack(spacing: 10) {
            Image(systemName: "waveform")
                .symbolEffect(.variableColor.iterative, isActive: !reduceMotion)
                .foregroundStyle(PerryTheme.Colors.accent)
                .accessibilityHidden(true)
            Text(heard.isEmpty ? "Listening…" : heard)
                .font(PerryTheme.Scale.input)
                .lineLimit(3)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .frame(maxWidth: 380, minHeight: 44)
    }

    private var field: some View {
        TextField("Open my Downloads folder", text: Binding(get: { draft ?? "" }, set: { edit($0) }))
            .textFieldStyle(.plain)
            .font(PerryTheme.Scale.input)
            .multilineTextAlignment(.leading)
            .focused($focused)
            .focusEffectDisabled()
            .accessibilityLabel("Your first request")
            .onSubmit { start(typed) }
            .padding(.horizontal, 16)
            .frame(maxWidth: 380, minHeight: 44)
            .background(PerryTheme.Colors.surface, in: RoundedRectangle(cornerRadius: PerryTheme.Radius.panel, style: .continuous))
            .overlay {
                RoundedRectangle(cornerRadius: PerryTheme.Radius.panel, style: .continuous)
                    .strokeBorder(focused ? PerryTheme.Colors.accent : PerryTheme.Colors.subtleSeparator)
            }
            .onTapGesture { edit(draft ?? "") }
            .task { if draft != nil { focused = true } }
    }

    private func edit(_ text: String) {
        if draft == nil { listener.stop() }
        draft = text
    }

    private func say(_ line: String) async {
        await model.deps.controller?.subsystems.voice.speakAndWait(line)
    }

    private func start(_ words: String) {
        let request = words.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !request.isEmpty, director.beat == .firstRequest else { return }
        listener.stop()
        director.beginFirstRequest()
        model.deps.controller?.commandRouter.route(commandText: request)
    }
}
