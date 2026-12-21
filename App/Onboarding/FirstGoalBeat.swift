import PerryBrain
import PerryCore
import SwiftUI

enum FirstGoal: Equatable {
    case guide(app: String)
    case ask
    case make

    static let makeVerbs = ["write ", "make ", "build ", "create ", "draft ", "design ", "plan "]

    static func route(_ goal: String, installedApps: [String]) -> FirstGoal {
        let named = installedApps
            .filter { goal.range(of: "\\b\(NSRegularExpression.escapedPattern(for: $0))\\b", options: [.regularExpression, .caseInsensitive]) != nil }
            .max { $0.count < $1.count }
        if let named { return .guide(app: named) }
        let lowered = goal.lowercased()
        return makeVerbs.contains { lowered.hasPrefix($0) } ? .make : .ask
    }

    static func installedApps() -> [String] {
        ["/Applications", "/System/Applications"].flatMap { folder in
            ((try? FileManager.default.contentsOfDirectory(atPath: folder)) ?? [])
                .filter { $0.hasSuffix(".app") }
                .map { String($0.dropLast(4)) }
        }
    }

    static func savedGoal(in files: MemoryFiles?) -> String? {
        files?.profileField("Learning goal")
    }

    static func request(saved goal: String, route: FirstGoal) -> String {
        route == .make ? goal : "I want to learn \(goal)."
    }

    var needsScreen: Bool { self != .ask }

    var mode: HomeModel.ComposerMode {
        switch self {
        case .guide: .guide
        case .ask: .ask
        case .make: .task
        }
    }
}

struct FirstGoalBeat: View {
    @ObservedObject var director: OnboardingDirector
    @ObservedObject var model: HomeModel
    @State var goal: String
    let installedApps: [String]
    @StateObject private var listener = InterviewListener()
    @AppStorage(PerryPreferences.$talkGesture.key) private var talkRaw = Gesture.defaultTalk.rawValue
    @State private var heard = ""
    @State private var draft: String?
    @State private var closing = false
    @State private var starting = false
    @FocusState private var focused: Bool
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var talk: Gesture { Gesture(rawValue: talkRaw) ?? .defaultTalk }
    private var saved: String { goal.trimmingCharacters(in: .whitespacesAndNewlines) }
    private var typed: String { (draft ?? saved).trimmingCharacters(in: .whitespacesAndNewlines) }
    private var listening: Bool { listener.listening && draft == nil }
    private var prompt: String { saved.isEmpty ? "What would you like to learn?" : "Shall we start with \(saved)?" }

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
                listener.stop()
                await say("I’m up here whenever you need me. \(talk.said) any time to talk to me.")
                director.skip()
            }
        } else {
            OnboardingBeatLayout(title: "What would you like to learn?", message: listening ? "I’m listening. You can also switch to typing." : "\(talk.spoken) to talk, or type a question.") {
                EmptyView()
            } detail: {
                if listening {
                    HStack(spacing: 10) {
                        Image(systemName: "waveform")
                            .symbolEffect(.variableColor.iterative, isActive: !reduceMotion)
                            .foregroundStyle(PerryTheme.Colors.accent)
                            .accessibilityHidden(true)
                        Text(heard.isEmpty ? (saved.isEmpty ? "Listening…" : prompt) : heard)
                            .font(PerryTheme.Scale.input)
                            .lineLimit(3)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .frame(maxWidth: 380, minHeight: 44)
                } else {
                    TextField("How do I use auto layout in Figma?", text: Binding(
                        get: { draft ?? saved },
                        set: { edit($0) }
                    ))
                        .textFieldStyle(.plain)
                        .font(PerryTheme.Scale.input)
                        .multilineTextAlignment(.leading)
                        .focused($focused)
                        .focusEffectDisabled()
                        .accessibilityLabel("Your first question")
                        .onSubmit { submit() }
                        .padding(.horizontal, 16)
                        .frame(maxWidth: 380, minHeight: 44)
                        .background(PerryTheme.Colors.surface, in: RoundedRectangle(cornerRadius: PerryTheme.Radius.panel, style: .continuous))
                        .overlay {
                            RoundedRectangle(cornerRadius: PerryTheme.Radius.panel, style: .continuous)
                                .strokeBorder(focused ? PerryTheme.Colors.accent : PerryTheme.Colors.subtleSeparator)
                        }
                        .onTapGesture { edit(draft ?? saved) }
                        .task { if draft != nil { focused = true } }
                }
            } actions: {
                OnboardingFooter {
                    if listening {
                        Button("Type") { edit(heard.isEmpty ? saved : heard) }
                    }
                } primary: {
                    if !listening || !saved.isEmpty {
                        Button(action: submit) { OnboardingPrimaryLabel(title: "Start") }
                            .buttonStyle(InkButtonStyle())
                            .controlSize(.large)
                            .keyboardShortcut(.defaultAction)
                            .disabled(typed.isEmpty)
                    }
                } trailing: {
                    Button("Not now") { listener.stop(); closing = true }
                }
            }
            .disabled(starting)
            .task(id: saved) {
                guard draft == nil else { return }
                heard = ""
                await say(prompt)
                guard !Task.isCancelled, draft == nil, !starting, !closing else { return }
                listener.start(onPartial: { heard = $0 }, onDone: hear)
            }
            .onDisappear { listener.stop() }
        }
    }

    private func edit(_ text: String) {
        if draft == nil { listener.stop() }
        draft = text
    }

    private func submit() {
        guard !typed.isEmpty else { return }
        start(words: typed == saved ? nil : typed)
    }

    private func say(_ line: String) async {
        await model.deps.controller?.subsystems.voice.speakAndWait(line)
    }

    private func hear(_ text: String) {
        heard = text
        let words = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !words.isEmpty else { return }
        if saved.isEmpty { return start(words: words) }
        switch InterviewModel.heardYes(words) {
        case true?: start(words: nil)
        case false? where words.split(separator: " ").count <= 2: goal = ""
        default: start(words: words)
        }
    }

    private func start(words: String?) {
        guard !starting, !closing else { return }
        let text: String
        let route: FirstGoal
        if let words, !words.isEmpty {
            route = FirstGoal.route(words, installedApps: installedApps)
            text = words
        } else {
            guard !saved.isEmpty else { return }
            route = FirstGoal.route(saved, installedApps: installedApps)
            text = FirstGoal.request(saved: saved, route: route)
        }
        starting = true
        listener.stop()
        Task {
            if route.needsScreen, !PerryPermissionProbe.checkScreenRecording().isUsable {
                if await PermissionGuideCoordinator.guide(.screenRecording) == .needsRelaunch {
                    try? model.deps.controller?.memoryFiles?.setProfileField("Learning goal", words ?? saved)
                    GrantMonitor.relaunchSelf()
                    return
                }
            }
            model.composerMode = route.mode
            model.onStartConversation?(text)
            director.beginFirstTask()
        }
    }
}
