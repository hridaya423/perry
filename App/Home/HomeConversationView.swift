import AppKit
import SwiftUI
import PerryBrain
import PerryGuide
import PerryOverlay

struct HomeConversationView: View {
    let thread: PerryThread
    @ObservedObject var model: HomeModel
    var focusComposer = false
    var composerAccessory: AnyView?
    @FocusState private var composerFocused: Bool

    private var isWorking: Bool { model.isBusy(thread.id) }
    private var compact: Bool { composerAccessory == nil }
    private var needsReview: Bool { thread.pendingTurn != nil && !isWorking }
    private var placeholder: String {
        if needsReview { return "Review the task before sending" }
        return isWorking ? "Ask a follow-up. I’ll send it next." : "Ask a follow-up"
    }

    var body: some View {
        VStack(spacing: 0) {
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 22) {
                    let turns = model.displayedTurns(for: thread)
                    ForEach(turns.indices, id: \.self) { index in
                        let turn = turns[index]
                        let latest = index == turns.count - 1
                        VStack(alignment: .leading, spacing: 12) {
                            Text(turn.question)
                                .font(PerryTheme.Scale.body)
                                .textSelection(.enabled)
                                .padding(.horizontal, 16)
                                .padding(.vertical, 10)
                                .background(PerryTheme.Colors.veil(0.09), in: RoundedRectangle(cornerRadius: PerryTheme.Radius.card, style: .continuous))
                                .frame(maxWidth: .infinity, alignment: .trailing)
                            if !turn.answer.isEmpty {
                                ConversationAnswer(text: turn.answer)
                                    .textSelection(.enabled)
                                    .lineSpacing(4)
                            }
                            if let reason = turn.failureReason {
                                StatusLabel(reason, .attention)
                                    .font(PerryTheme.Scale.body)
                                    .foregroundStyle(PerryTheme.Colors.textSecondary)
                            }
                            if !latest || !isWorking {
                                answerActions(turn, latest: latest)
                            }
                        }
                    }
                    if let records = model.remembered[thread.id], !records.isEmpty {
                        RememberedLine(records: records) { record in
                            model.onForgetMemory?(record)
                            model.remembered[thread.id]?.removeAll { $0.id == record.id }
                        }
                    }
                    if let waiting = thread.waitingInputs, !waiting.isEmpty {
                        WaitingInputRecoveryView(
                            inputs: waiting,
                            canRestore: !isWorking && thread.pendingTurn == nil && model.draft(for: thread).isEmpty,
                            restore: { model.onRestoreWaitingInput?(thread.id, $0) },
                            remove: { model.onRemoveWaitingInput?(thread.id, $0) }
                        )
                    }
                    if needsReview {
                        VStack(alignment: .leading, spacing: 12) {
                            Label("I stopped before finishing. Check the app for changes before you continue. I won’t restart this task on my own.", systemImage: "pause.circle")
                                .font(PerryTheme.Scale.body)
                                .foregroundStyle(PerryTheme.Colors.textSecondary)
                            Button("Mark as reviewed") { model.onResolveInterrupted?(thread.id) }
                                .buttonStyle(InkButtonStyle(.secondary))
                                .controlSize(.small)
                        }
                    }
                }
                .frame(maxWidth: 680, alignment: .leading)
                .frame(maxWidth: .infinity, alignment: .center)
                .padding(compact ? 12 : 20)
                .background(ConversationScrollObservation(
                    position: model.conversationPositions[thread.id] ?? .init(),
                    onScroll: { model.recordScroll($0, in: thread.id) }
                ))
            }
            .transaction { transaction in
                if #available(macOS 15, *) {
                    transaction.scrollContentOffsetAdjustmentBehavior = .disabled
                }
            }
            .onChange(of: model.pendingQuestions[thread.id]) { _, question in
                if question != nil { model.conversationPositions[thread.id] = .init() }
            }
            .overlay(alignment: .bottomTrailing) {
                if model.conversationPositions[thread.id]?.followsLatest == false {
                    Button("Latest", systemImage: "arrow.down") {
                        model.conversationPositions[thread.id] = .init()
                    }
                    .buttonStyle(InkButtonStyle(.secondary))
                    .controlSize(.small)
                    .background(PerryTheme.Colors.canvas, in: Capsule())
                    .padding(.trailing, 20)
                    .padding(.bottom, 4)
                }
            }
            VStack(alignment: .leading, spacing: compact ? 6 : 8) {
                if let queued = model.queuedFollowUps[thread.id], !queued.isEmpty {
                    QueuedFollowUpsView(
                        items: queued,
                        paused: model.pausedQueues.contains(thread.id),
                        compact: compact,
                        sendNow: { model.sendQueuedNow(threadID: thread.id, id: $0) },
                        remove: { model.removeQueued(threadID: thread.id, id: $0) }
                    )
                }
                if isWorking {
                    HStack(spacing: 8) {
                        ProgressView().controlSize(.small)
                        Text(model.stoppingThreads.contains(thread.id) ? "Stopping…" : "Working on it")
                            .font(PerryTheme.Scale.body)
                            .foregroundStyle(.secondary)
                        Spacer()
                        Button("Stop", systemImage: "stop.fill") { model.stop(threadID: thread.id) }
                            .buttonStyle(InkButtonStyle(.secondary))
                            .controlSize(.small)
                            .disabled(model.stoppingThreads.contains(thread.id))
                    }
                } else if let error = model.threadErrors[thread.id], error != thread.turns.last?.failureReason {
                    StatusLabel(error, .attention)
                        .font(PerryTheme.Scale.body)
                        .foregroundStyle(.secondary)
                        .textSelection(.enabled)
                }
                WorkspaceComposer(
                    text: Binding(
                        get: { model.draft(for: thread) },
                        set: { model.draftChanged(threadID: thread.id, draft: $0) }
                    ),
                    placeholder: placeholder,
                    sendLabel: isWorking ? "Queue message" : "Send",
                    lineLimit: compact ? 2 : (model.queuedFollowUps[thread.id]?.isEmpty == false ? 3 : 6),
                    canSend: !needsReview,
                    focusOnAppear: focusComposer,
                    focused: $composerFocused,
                    onVoice: isWorking || thread.pendingTurn != nil ? nil : model.deps.controller.map { controller in
                        {
                            model.sidebarSelection = .thread(thread.id)
                            controller.subsystems.talkSession.startClick()
                        }
                    }
                ) {
                    model.send(threadID: thread.id, text: model.draft(for: thread))
                }
                if let composerAccessory {
                    composerAccessory
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
            .frame(maxWidth: 680)
            .padding(.horizontal, compact ? 12 : 20)
            .padding(.top, 8)
            .padding(.bottom, compact ? 6 : 12)
        }
    }

    private func answerActions(_ turn: PerryThread.Turn, latest: Bool) -> some View {
        HStack(spacing: 4) {
            if !turn.answer.isEmpty {
                CopyButton(text: turn.answer, label: "Copy answer")
            }
            if latest, model.canSuggest(in: thread) {
                if turn.failureReason != nil || turn.outcome == .failed || model.threadErrors[thread.id] != nil {
                    suggestion("Edit question", prompt: turn.question)
                } else if !turn.answer.isEmpty, turn.outcome == nil || turn.outcome == .completed {
                    let next = ConversationAnswer.followUp(for: turn.answer)
                    suggestion(next.label, prompt: next.prompt)
                    suggestion("Next steps", prompt: "What should I do next?")
                }
            }
        }
        .padding(.leading, -6)
    }

    private func suggestion(_ label: String, prompt: String) -> some View {
        Button {
            model.suggest(prompt, in: thread.id)
            composerFocused = true
        } label: {
            Text(label)
                .font(PerryTheme.Scale.secondary)
                .foregroundStyle(PerryTheme.Colors.accent)
                .padding(.horizontal, 6)
                .frame(minHeight: PerryTheme.Icon.hit)
                .contentShape(Rectangle())
        }
        .buttonStyle(RailRowStyle())
        .help(prompt)
        .accessibilityHint("Edit this message before sending")
    }
}

struct QueuedFollowUpsView: View {
    let items: [HomeModel.QueuedFollowUp]
    let paused: Bool
    var compact = false
    let sendNow: (UUID) -> Void
    let remove: (UUID) -> Void
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    static func actionLabel(_ verb: String, for text: String) -> String {
        let words = text.split(whereSeparator: \.isWhitespace)
        let head = words.prefix(6).joined(separator: " ")
        let clipped = head.prefix(60)
        let truncated = words.count > 6 || clipped.count < head.count
        return "\(verb): \(clipped)" + (truncated ? "…" : "")
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(paused ? "Up next (\(items.count)) · paused" : "Up next (\(items.count))")
                .font(PerryTheme.Scale.meta)
                .foregroundStyle(.secondary)
                .accessibilityLabel(paused ? "Up next, paused" : "Up next")
                .accessibilityAddTraits(.isHeader)
            if items.count > (compact ? 1 : 2) {
                ScrollView { rows }
                    .frame(height: compact ? 42 : 84)
            } else {
                rows
            }
        }
        .animation(reduceMotion ? nil : PerryTheme.Motion.panelStateChange, value: items)
        .accessibilityElement(children: .contain)
        .onChange(of: paused) { _, nowPaused in
            if nowPaused { AccessibilityNotification.Announcement("Up next is paused. Send or remove your messages.").post() }
        }
    }

    private var rows: some View {
        VStack(alignment: .leading, spacing: 6) {
            ForEach(items) { item in
                HStack(spacing: 4) {
                    Text(item.text)
                        .font(PerryTheme.Scale.body)
                        .lineLimit(2)
                        .truncationMode(.tail)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .help(item.text)
                    WindowControlButton(
                        systemImage: "arrow.up",
                        label: Self.actionLabel("Send now", for: item.text),
                        help: paused ? "Send this message" : "Stop the current reply and send this now",
                        action: { sendNow(item.id) }
                    )
                    WindowControlButton(
                        systemImage: "xmark",
                        label: Self.actionLabel("Remove", for: item.text),
                        help: "Remove this message",
                        action: { remove(item.id) }
                    )
                }
                .padding(.leading, 12)
                .padding(.trailing, 4)
                .padding(.vertical, 2)
                .background(PerryTheme.Colors.veil(0.06), in: RoundedRectangle(cornerRadius: PerryTheme.Radius.control, style: .continuous))
                .transition(reduceMotion ? .opacity : .opacity.combined(with: .move(edge: .bottom)))
            }
        }
    }
}

struct WaitingInputRecoveryView: View {
    let inputs: [PerryThread.WaitingInput]
    let canRestore: Bool
    let restore: (UUID) -> Void
    let remove: (UUID) -> Void
    @State private var discarding: PerryThread.WaitingInput?

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Label("Saved messages", systemImage: "tray")
                .font(PerryTheme.Scale.rowTitle)
            Text("I haven’t sent these. Restore one when you’re ready.")
                .font(PerryTheme.Scale.body)
                .foregroundStyle(.secondary)
            ForEach(inputs) { input in
                VStack(alignment: .leading, spacing: 8) {
                    Text(input.text).textSelection(.enabled)
                    HStack {
                        Button("Restore") { restore(input.id) }
                            .disabled(!canRestore)
                            .help(canRestore ? "Put it back in the message box without sending" : "Finish the active task and clear the message box first")
                        Button("Discard", role: .destructive) { discarding = input }
                    }
                    .controlSize(.small)
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .notchDialog("Discard this message?", item: $discarding) { input in
            [NotchDialog.Action("Discard message", role: .destructive) {
                remove(input.id)
            }]
        }
    }
}

struct HomeConnectionView: View {
    @ObservedObject var brain: BrainController

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if brain.modelChoice != .chatGPT {
                Text("Using \(brain.modelChoice.title)")
                    .font(PerryTheme.Scale.rowTitle)
            } else if case .signedIn(let email, _) = brain.account {
                HStack {
                    StatusLabel(email.isEmpty ? "Connected to ChatGPT" : "Connected to ChatGPT as \(email)", .ok)
                        .font(PerryTheme.Scale.body)
                        .foregroundStyle(PerryTheme.Colors.textSecondary)
                    Spacer()
                    Button("Sign out") { Task { await brain.signOut() } }
                        .buttonStyle(InkButtonStyle(.secondary))
                        .controlSize(.small)
                }
            } else {
                Text("Connect ChatGPT")
                    .font(PerryTheme.Scale.rowTitle)
                Text("Sign in with your ChatGPT account. You can switch brains any time.")
                    .font(PerryTheme.Scale.body)
                    .foregroundStyle(PerryTheme.Colors.textSecondary)
                HStack {
                    Button(brain.isSigningIn ? "Waiting for sign-in…" : "Connect ChatGPT") {
                        brain.signInWithChatGPT()
                    }
                    .buttonStyle(InkButtonStyle())
                    .controlSize(.small)
                    .disabled(brain.isSigningIn)
                    if brain.isSigningIn {
                        Button("Cancel") { brain.cancelSignIn() }
                            .accessibilityLabel("Cancel sign-in")
                            .buttonStyle(InkButtonStyle(.secondary))
                            .controlSize(.small)
                    }
                }
            }
            if let error = brain.signInError {
                StatusLabel(error, .attention)
                    .font(PerryTheme.Scale.body)
                    .foregroundStyle(PerryTheme.Colors.textSecondary)
            }
        }
        .task {
            await brain.refresh()
        }
    }
}

private struct ConversationScrollObservation: NSViewRepresentable {
    let position: HomeModel.ConversationScrollPosition
    let onScroll: (HomeModel.ConversationScrollPosition) -> Void

    func makeNSView(context: Context) -> Observer { Observer() }

    func updateNSView(_ view: Observer, context: Context) {
        view.position = position
        view.onScroll = onScroll
        view.applyPosition()
    }

    final class Observer: NSView {
        var position = HomeModel.ConversationScrollPosition()
        var onScroll: ((HomeModel.ConversationScrollPosition) -> Void)?
        private weak var observedScrollView: NSScrollView?

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            NotificationCenter.default.removeObserver(self)
            observedScrollView = window == nil ? nil : enclosingScrollView
            guard window != nil, let scroll = observedScrollView, let document = scroll.documentView else { return }
            document.postsFrameChangedNotifications = true
            scroll.contentView.postsFrameChangedNotifications = true
            NotificationCenter.default.addObserver(self, selector: #selector(scrolled(_:)), name: NSScrollView.didLiveScrollNotification, object: scroll)
            for view in [document, scroll.contentView] {
                NotificationCenter.default.addObserver(self, selector: #selector(resized(_:)), name: NSView.frameDidChangeNotification, object: view)
            }
            applyPosition()
        }

        func applyPosition() {
            guard let scroll = observedScrollView, let document = scroll.documentView else { return }
            let maximum = max(document.bounds.height - scroll.contentView.bounds.height, 0)
            let bottom = document.isFlipped ? maximum : 0
            let y = position.followsLatest ? bottom : min(max(position.offset, 0), maximum)
            guard abs(scroll.contentView.bounds.minY - y) > 0.5 else { return }
            scroll.contentView.scroll(to: NSPoint(x: scroll.contentView.bounds.minX, y: y))
            scroll.reflectScrolledClipView(scroll.contentView)
        }

        @objc private func resized(_ notification: Notification) {
            applyPosition()
        }

        @objc private func scrolled(_ notification: Notification) {
            guard let scroll = notification.object as? NSScrollView,
                  let document = scroll.documentView else { return }
            let visible = scroll.documentVisibleRect
            position = .init(
                offset: scroll.contentView.bounds.minY,
                followsLatest: document.isFlipped
                    ? visible.maxY >= document.bounds.maxY - 32
                    : visible.minY <= document.bounds.minY + 32
            )
            onScroll?(position)
        }

        deinit { NotificationCenter.default.removeObserver(self) }
    }
}

struct ConversationAnswer: View {
    static func followUp(for text: String) -> (label: String, prompt: String) {
        if text.contains("```") {
            return ("Explain code", "Explain this code step by step.")
        }
        if text.range(of: #"(?m)^\s*(?:[-*+]|\d+[.)])\s+"#, options: .regularExpression) != nil {
            return ("Make checklist", "Turn that into a checklist.")
        }
        if text.utf8.count >= 400 {
            return ("Shorten", "Summarize that in three sentences.")
        }
        return ("Show example", "Give me a concrete example.")
    }

    enum Part: Equatable {
        case text(AttributedString)
        case code(String)
    }

    let text: String
    @State private var parts: [Part] = []

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            ForEach(parts.indices, id: \.self) { index in
                switch parts[index] {
                case .text(let formatted): Text(formatted)
                case .code(let code): CodeBlock(code: code)
                }
            }
        }
        .task(id: text) { parts = Self.parts(text) }
    }

    static func parts(_ source: String) -> [Part] {
        var parts: [Part] = []
        var prose: [Substring] = []
        var code: [Substring]?
        func flushProse() {
            let joined = prose.joined(separator: "\n").trimmingCharacters(in: .whitespacesAndNewlines)
            if !joined.isEmpty { parts.append(.text(format(joined))) }
            prose = []
        }
        for line in source.split(separator: "\n", omittingEmptySubsequences: false) {
            if line.trimmingCharacters(in: .whitespaces).hasPrefix("```") {
                if let open = code {
                    parts.append(.code(open.joined(separator: "\n")))
                    code = nil
                } else {
                    flushProse()
                    code = []
                }
            } else if code != nil {
                code?.append(line)
            } else {
                prose.append(line)
            }
        }
        if let open = code { parts.append(.code(open.joined(separator: "\n"))) }
        flushProse()
        return parts
    }

    static func format(_ source: String) -> AttributedString {
        guard let parsed = try? AttributedString(markdown: source, options: .init(interpretedSyntax: .full)) else {
            return AttributedString(source)
        }
        if parsed.runs.contains(where: { run in
            run.presentationIntent?.components.contains(where: {
                if case .table = $0.kind { return true }
                return false
            }) == true
        }) { return AttributedString(source) }
        var output = AttributedString()
        var previousBlock: Int?
        var previousWasListItem = false
        var previousWasHeader = false
        for run in parsed.runs {
            let components = run.presentationIntent?.components ?? []
            let block = components.first?.identity
            var fragment = AttributedString(parsed[run.range])
            fragment.presentationIntent = nil
            if let scheme = fragment.link?.scheme?.lowercased(), scheme != "https", scheme != "http" {
                fragment.link = nil
            }
            if block != previousBlock {
                let item = components.first(where: {
                    if case .listItem = $0.kind { return true }
                    return false
                })
                if !output.characters.isEmpty {
                    output += AttributedString((item != nil && previousWasListItem) || previousWasHeader ? "\n" : "\n\n")
                }
                if let item, case .listItem(let ordinal) = item.kind {
                    let ordered = components.contains { $0.kind == .orderedList }
                    output += AttributedString(ordered ? "\(ordinal). " : "• ")
                }
                previousWasListItem = item != nil
                previousWasHeader = components.contains {
                    if case .header = $0.kind { return true }
                    return false
                }
                previousBlock = block
            }
            if run.inlinePresentationIntent?.contains(.code) == true {
                fragment.font = .system(.body, design: .monospaced)
                fragment.backgroundColor = PerryTheme.Colors.veil(0.08)
            }
            if let kind = components.first?.kind {
                switch kind {
                case .header(let level):
                    fragment.font = level == 1 ? PerryTheme.Scale.title : PerryTheme.Scale.rowTitle
                case .codeBlock:
                    fragment.font = .system(.body, design: .monospaced)
                default:
                    break
                }
            }
            output += fragment
        }
        return output
    }
}

private struct CodeBlock: View {
    let code: String

    var body: some View {
        VStack(alignment: .trailing, spacing: 4) {
            CopyButton(text: code, label: "Copy code")
                .padding(.trailing, 4)
            ScrollView(.horizontal) {
                Text(code)
                    .font(PerryTheme.Scale.code)
                    .lineSpacing(2)
                    .fixedSize()
                    .padding(.horizontal, 14)
                    .padding(.bottom, 14)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .background(PerryTheme.Colors.veil(0.06), in: RoundedRectangle(cornerRadius: PerryTheme.Radius.control, style: .continuous))
    }
}

private struct CopyButton: View {
    let text: String
    let label: String
    @State private var feedback: String?

    var body: some View {
        Button {
            let board = NSPasteboard.general
            board.clearContents()
            let message = board.setString(text, forType: .string) ? "Copied" : "Couldn’t copy"
            feedback = message
            AccessibilityNotification.Announcement(message).post()
        } label: {
            Label(feedback ?? "Copy", systemImage: feedback == "Copied" ? "checkmark" : "doc.on.doc")
                .font(PerryTheme.Scale.secondary)
                .foregroundStyle(PerryTheme.Colors.textSecondary)
                .padding(.horizontal, 6)
                .frame(minHeight: PerryTheme.Icon.hit)
                .contentShape(Rectangle())
        }
        .buttonStyle(RailRowStyle())
        .accessibilityLabel(feedback ?? label)
        .help(label)
        .task(id: feedback) {
            guard feedback != nil else { return }
            try? await Task.sleep(for: .seconds(1.5))
            if !Task.isCancelled { feedback = nil }
        }
    }
}

private struct RememberedLine: View {
    let records: [MemoryRecord]
    let undo: (MemoryRecord) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            ForEach(records) { record in
                HStack(spacing: 6) {
                    Image(systemName: "brain.head.profile")
                        .imageScale(.small)
                        .accessibilityHidden(true)
                    Text("Remembered: \(record.summary)")
                        .lineLimit(1)
                    Button("Undo") { undo(record) }
                        .buttonStyle(.pressable)
                        .foregroundStyle(PerryTheme.Colors.accent)
                }
                .font(PerryTheme.Scale.secondary)
                .foregroundStyle(PerryTheme.Colors.textSecondary)
            }
        }
        .transition(.opacity)
    }
}
