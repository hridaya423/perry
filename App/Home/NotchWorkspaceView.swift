import AppKit
import SwiftUI
import PerryBrain
import PerryCore
import PerryGuide
import PerryOverlay

struct NotchWorkspaceView: View {
    @ObservedObject var model: HomeModel
    @ObservedObject var expansion: NotchExpansion
    @State private var choosesTarget = false
    @State private var cameFromChats = false
    @State private var preferredName: String?
    @FocusState private var composerFocused: Bool
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.notchMood) private var mood
    @AppStorage(PerryPreferences.$settingsTab.key) private var settingsPage = SettingsPage.general.rawValue

    var body: some View {
        Group {
            if model.sidebarSelection == nil {
                home
                    .fixedSize(horizontal: false, vertical: true)
                    .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { height in
                        var transaction = Transaction()
                        transaction.disablesAnimations = expansion.homeHeight == nil
                        withTransaction(transaction) { expansion.homeHeight = height }
                    }
                    .frame(maxHeight: .infinity, alignment: .top)
                    .transition(pageTransition)
            } else if model.sidebarSelection == .settings {
                HStack(spacing: 0) {
                    SettingsSidebar(onBack: back)
                        .frame(width: 184)
                    Rectangle()
                        .fill(PerryTheme.Colors.subtleSeparator)
                        .frame(width: 1)
                    focusedPage
                }
                .transition(pageTransition)
            } else {
                focusedPage
                    .transition(pageTransition)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .animation(reduceMotion ? nil : PerryTheme.Motion.panelStateChange, value: model.sidebarSelection)
        .foregroundStyle(PerryTheme.Colors.text)
        .tint(PerryTheme.Colors.accent)
        .background { shortcuts }
        .onChange(of: choosesTarget) { _, choosing in
            if !choosing { composerFocused = true }
        }
        .onChange(of: model.sidebarSelection) { previous, selection in
            choosesTarget = false
            switch selection {
            case .thread, .perryEditor: if previous == .chats { cameFromChats = true }
            default: cameFromChats = false
            }
        }
        .onAppear { preferredName = model.deps.controller?.memoryFiles?.profileField("Name") }
        .onChange(of: model.storageError) { _, error in
            if let error { AccessibilityNotification.Announcement(error).post() }
        }
        .onChange(of: model.composerNotice) { _, notice in
            if let notice { AccessibilityNotification.Announcement(notice).post() }
        }
    }

    private var hasChats: Bool { !model.threads.isEmpty || !model.perrys.isEmpty }

    private func newConversation() {
        model.sidebarSelection = nil
        composerFocused = true
    }

    private func back() {
        switch model.sidebarSelection {
        case .thread, .perryEditor: model.sidebarSelection = cameFromChats ? .chats : nil
        case .history: model.sidebarSelection = .settings
        default: model.sidebarSelection = nil
        }
        if model.sidebarSelection == nil { composerFocused = true }
    }

    private var shortcuts: some View {
        Group {
            Button("New chat", action: newConversation).keyboardShortcut("n", modifiers: .command)
            Button("Back", action: back).keyboardShortcut("[", modifiers: .command)
            Button("Chats") { if hasChats { model.sidebarSelection = .chats } }.keyboardShortcut("f", modifiers: .command)
            Button("Settings") { model.sidebarSelection = .settings }.keyboardShortcut(",", modifiers: .command)
        }
        .opacity(0)
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }

    private var greetingPose: PerryCharacterPose {
        var pose = PerryCharacterPose()
        pose.face = model.newConversationDraft.isEmpty ? .open : .focused
        return pose
    }

    private var home: some View {
        VStack(alignment: .leading, spacing: 14) {
            if let error = model.storageError { storageErrorStrip(error) }
            if choosesTarget {
                targetChooser
            } else {
                homeHeader
                VStack(alignment: .leading, spacing: 8) {
                    WorkspaceComposer(
                        text: Binding(
                            get: { model.newConversationDraft },
                            set: { model.updateNewDraft($0) }
                        ),
                        placeholder: model.composerMode.prompt,
                        sendLabel: model.composerMode.action,
                        canSend: !model.isCreatingConversation,
                        focusOnAppear: true,
                        focused: $composerFocused,
                        onVoice: model.deps.controller.map { controller in
                            { controller.subsystems.talkSession.startClick() }
                        }
                    ) {
                        model.onStartConversation?(model.newConversationDraft)
                    }
                    HStack(spacing: 8) {
                        modeButtons
                            .disabled(model.isCreatingConversation)
                        Spacer(minLength: 8)
                        if model.composerMode == .now, let target = model.newConversationTarget, target.windowID != nil {
                            targetButton(target)
                        } else if let starter = model.starter {
                            starterButton(starter)
                        }
                    }
                    if let notice = model.composerNotice {
                        StatusLabel(notice, .attention)
                            .font(PerryTheme.Scale.body)
                            .padding(.horizontal, 8)
                    }
                }
                if !model.unfinishedTasks.isEmpty { tasks }
                UnsavedInputRecoveryButton(model: model)
            }
        }
        .padding(.horizontal, 24)
        .padding(.top, NotchLayout.topInset)
        .padding(.bottom, NotchLayout.bottomInset + 2)
        .animation(reduceMotion ? nil : PerryTheme.Motion.panelStateChange, value: model.unfinishedTasks.map(\.id))
    }

    private var homeHeader: some View {
        HStack(alignment: .center, spacing: 16) {
            Group {
                if mood == .resting {
                    PerryCharacterView(pose: greetingPose, size: 40)
                } else {
                    PerryCharacter(mood: mood, size: 40)
                }
            }
            VStack(alignment: .leading, spacing: 3) {
                Text(greeting)
                    .headingType()
                    .lineLimit(1)
                    .minimumScaleFactor(0.85)
                GestureHint()
            }
            Spacer(minLength: 8)
            HStack(spacing: 2) {
                if hasChats {
                    WindowControlButton(systemImage: "bubble.left.and.bubble.right", label: "Chats", help: "Chats (⌘F)") { model.sidebarSelection = .chats }
                }
                WindowControlButton(systemImage: "gearshape", label: "Settings", help: "Settings (⌘,)") { model.sidebarSelection = .settings }
                closeButton
            }
            .padding(.trailing, -8)
            .frame(maxHeight: .infinity, alignment: .top)
        }
        .fixedSize(horizontal: false, vertical: true)
    }

    private var closeButton: some View {
        WindowControlButton(systemImage: "xmark", label: "Close") { model.deps.controller?.collapseNotch() }
    }

    private var modeButtons: some View {
        HStack(spacing: 2) {
            ForEach(HomeModel.ComposerMode.allCases, id: \.self) { mode in
                let selected = model.composerMode == mode
                Button {
                    model.composerMode = mode
                    model.composerNotice = nil
                    composerFocused = true
                } label: {
                    Text(mode.title)
                        .font(PerryTheme.Scale.chip)
                        .foregroundStyle(selected ? PerryTheme.Colors.text : PerryTheme.Colors.textSecondary)
                        .padding(.horizontal, 10)
                        .frame(height: 26)
                        .background(PerryTheme.Colors.veil(selected ? 0.12 : 0), in: RoundedRectangle(cornerRadius: PerryTheme.Radius.control, style: .continuous))
                        .contentShape(Rectangle())
                }
                .buttonStyle(RailRowStyle(cornerRadius: PerryTheme.Radius.control))
                .accessibilityAddTraits(selected ? .isSelected : [])
                .help(mode.hint)
            }
        }
        .fixedSize()
    }

    private func starterButton(_ starter: String) -> some View {
        Button {
            model.updateNewDraft(starter)
            composerFocused = true
        } label: {
            Text("Try “\(starter)”")
                .font(PerryTheme.Scale.secondary)
                .lineLimit(1)
                .padding(.horizontal, 8)
                .frame(minHeight: PerryTheme.Icon.hit)
        }
        .buttonStyle(RailRowStyle())
        .foregroundStyle(PerryTheme.Colors.textSecondary)
        .help("Put this example in the message box so you can edit it")
    }

    private var tasks: some View {
        let unfinished = model.unfinishedTasks
        return VStack(spacing: 2) {
            ForEach(unfinished.prefix(3)) { record in
                HomeTaskRow(record: record, message: model.deps.backgroundTasks?.message(for: record.id)) {
                    model.sidebarSelection = .tasks
                } stop: {
                    model.deps.backgroundTasks?.cancel(record.id)
                }
            }
            if unfinished.count > 3 {
                Button("\(unfinished.count - 3) more") { model.sidebarSelection = .tasks }
                    .buttonStyle(RailRowStyle())
                    .font(PerryTheme.Scale.secondary)
                    .foregroundStyle(PerryTheme.Colors.textSecondary)
            }
        }
        .padding(.horizontal, -6)
    }

    private func storageErrorStrip(_ error: String) -> some View {
        HStack(alignment: .top, spacing: 8) {
            StatusLabel(error, .attention)
                .font(PerryTheme.Scale.body)
                .frame(maxWidth: .infinity, alignment: .leading)
                .lineLimit(6)
                .help(error)
                .textSelection(.enabled)
            WindowControlButton(systemImage: "xmark", label: "Dismiss") { model.storageError = nil }
        }
        .padding(10)
        .background(PerryTheme.Colors.surface, in: RoundedRectangle(cornerRadius: PerryTheme.Radius.control, style: .continuous))
    }

    private var greeting: String {
        let hour = Calendar.current.component(.hour, from: Date())
        let daypart: String
        switch hour {
        case 5..<12: daypart = "Morning"
        case 12..<17: daypart = "Afternoon"
        default: daypart = "Evening"
        }
        let name = OnboardingDirector.suggestedName(saved: preferredName, fullName: NSFullUserName())
        return name.isEmpty ? "\(daypart)." : "\(daypart), \(name)."
    }

    private var focusedPage: some View {
        VStack(spacing: 0) {
            HStack(spacing: 6) {
                if model.sidebarSelection != .settings {
                    WindowControlButton(systemImage: "chevron.left", label: "Back", help: "Back (⌘[)", action: back)
                }
                Text(pageTitle)
                    .titleType()
                    .lineLimit(1)
                    .help(pageTitle)
                    .accessibilityAddTraits(.isHeader)
                Spacer(minLength: 8)
                if case .thread = model.sidebarSelection {
                    WindowControlButton(systemImage: "square.and.pencil", label: "New chat", help: "New chat (⌘N)", action: newConversation)
                }
                closeButton
            }
            .padding(.leading, model.sidebarSelection == .settings ? 20 : 12)
            .padding(.trailing, 14)
            .frame(height: 46)

            Rectangle()
                .fill(PerryTheme.Colors.subtleSeparator)
                .frame(height: 1)

            VStack(spacing: 0) {
                if let error = model.storageError {
                    storageErrorStrip(error)
                        .padding(.horizontal, 16)
                        .padding(.top, 8)
                        .countsTowardPageHeight()
                }
                page
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
            .id(model.sidebarSelection)
            .transition(pageTransition)
            .onPreferenceChange(PageHeight.self) { [page = model.sidebarSelection] height in
                MainActor.assumeIsolated {
                    guard page == model.sidebarSelection else { return }
                    expansion.pageHeight = height > 0 ? height + 47 : nil
                }
            }
        }
    }

    private var pageTransition: AnyTransition {
        reduceMotion ? .opacity : .opacity.combined(with: .offset(y: 6))
    }

    private var targetChooser: some View {
        VStack(alignment: .leading, spacing: 12) {
            Button("Back", systemImage: "chevron.left") { choosesTarget = false }
                .buttonStyle(.borderless)
                .keyboardShortcut(.cancelAction)
                .focusable()
                .onKeyPress(keys: [.return, .space]) { _ in
                    choosesTarget = false
                    return .handled
                }
            CompactTargetChooser(selection: model.newConversationTarget) { target in
                model.newConversationTarget = target
                choosesTarget = false
            }
        }
    }

    private func targetButton(_ target: ScreenTargetHint) -> some View {
        HStack(spacing: 0) {
            Button {
                choosesTarget = true
            } label: {
                HStack(spacing: 6) {
                    if let bundleID = CompactTargetChooser.bundleID(target) {
                        BrandMark(id: bundleID, bundleID: bundleID, size: 16)
                    } else {
                        Image(systemName: "macwindow").accessibilityHidden(true)
                    }
                    Text(CompactTargetChooser.targetName(target))
                        .lineLimit(1)
                        .truncationMode(.middle)
                }
                .padding(.leading, 8)
                .frame(height: PerryTheme.Icon.hit)
                .contentShape(Rectangle())
            }
            .help("Perry can see this window. Choose another.")
            WindowControlButton(systemImage: "xmark", label: "Remove window") { model.newConversationTarget = nil }
                .imageScale(.small)
        }
        .buttonStyle(RailRowStyle())
        .font(PerryTheme.Scale.secondary)
        .foregroundStyle(PerryTheme.Colors.textSecondary)
        .frame(maxWidth: 260, alignment: .trailing)
        .fixedSize(horizontal: false, vertical: true)
        .disabled(model.isCreatingConversation)
        .opacity(model.isCreatingConversation ? 0.6 : 1)
    }

    private var pageTitle: String {
        switch model.sidebarSelection {
        case .thread(let id):
            model.threads.first { $0.id == id }.flatMap { $0.title.isEmpty ? nil : $0.title } ?? "New chat"
        case .chats: "Chats"
        case .history: "History"
        case .tasks: "Background tasks"
        case .settings: SettingsPage(stored: settingsPage).title
        case .whatsNew: "What’s new"
        case .perryEditor(let id): model.perrys.first { $0.id == id }?.name ?? "Helper"
        case nil: "Perry"
        }
    }

    @ViewBuilder
    private var page: some View {
        switch model.sidebarSelection {
        case .thread(let id):
            if let thread = model.threads.first(where: { $0.id == id }) {
                HomeConversationView(thread: thread, model: model, focusComposer: true)
                    .id(thread.id)
            } else {
                pagePlaceholder("This chat is gone.")
            }
        case .chats:
            ChatsView(model: model)
        case .history:
            if let store = model.deps.transcriptStore, let log = model.deps.activityLog {
                HistoryView(store: store, activityLog: log, undoableEntryIDs: model.deps.undoableEntryIDs, askPerry: { model.sidebarSelection = nil })
            } else {
                pagePlaceholder("Couldn’t load History. Reopen Perry.")
            }
        case .tasks:
            if let tasks = model.deps.backgroundTasks {
                BackgroundTasksView(backgroundTasks: tasks, askPerry: { model.sidebarSelection = nil })
            } else {
                pagePlaceholder("Couldn’t load your tasks. Reopen Perry.")
            }
        case .settings:
            if let controller = model.deps.controller {
                SettingsView(controller: controller)
            } else {
                pagePlaceholder("Couldn’t load Settings. Reopen Perry.")
            }
        case .whatsNew:
            WhatsNewView(onDone: { model.sidebarSelection = nil })
        case .perryEditor(let id):
            if let store = model.deps.controller?.subsystems.perryStore, let perry = model.perrys.first(where: { $0.id == id }) {
                PerryEditorView(perry: perry, model: model, store: store)
                    .id(id)
            } else {
                pagePlaceholder("This helper is gone.")
            }
        case nil:
            EmptyView()
        }
    }

    private func pagePlaceholder(_ text: String) -> some View {
        Text(text)
            .foregroundStyle(PerryTheme.Colors.textSecondary)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

private struct HomeTaskRow: View {
    let record: TaskRecord
    let message: String?
    let open: () -> Void
    let stop: () -> Void

    private var status: String {
        if record.checkpoint.isAwaitingApproval { return "Needs your OK" }
        return switch record.state {
        case .queued, .ready: "Starting"
        case .running: "Working in the background"
        case .paused: "Paused"
        case .blocked: message ?? "Needs you"
        case .completed: "Done"
        case .failed: message ?? "Stopped"
        }
    }

    var body: some View {
        HStack(spacing: 4) {
            Button(action: open) {
                HStack(spacing: 10) {
                    if record.state == .running { LeadSpinner() } else { LeadDisc(systemImage: "tray.fill", tint: PerryTheme.Colors.icon) }
                    VStack(alignment: .leading, spacing: 1) {
                        Text(record.goal)
                            .font(PerryTheme.Scale.chip)
                            .lineLimit(1)
                        Text(status)
                            .font(PerryTheme.Scale.secondary)
                            .foregroundStyle(PerryTheme.Colors.textSecondary)
                            .lineLimit(1)
                    }
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, 6)
                .padding(.vertical, 5)
                .contentShape(Rectangle())
            }
            .buttonStyle(RailRowStyle(cornerRadius: PerryTheme.Radius.control))
            .help(record.goal)
            WindowControlButton(systemImage: "stop.fill", label: "Stop \(record.goal)", help: "Stop", action: stop)
        }
    }
}

private struct GestureHint: View {
    var body: some View {
        let gesture = PerryPreferences.talkGesture
        HStack(spacing: 6) {
            switch gesture {
            case .hold: Text("Hold")
            case .doubleTap: Text("Double-tap")
            case .chord: Text("Press")
            }
            Keycap(gesture.doubleTapModifiers?.symbols ?? gesture.keys)
            Text("to talk")
        }
        .font(PerryTheme.Scale.body)
        .foregroundStyle(PerryTheme.Colors.textSecondary)
        .lineLimit(1)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(gesture.said) to talk")
    }
}

struct WindowControlButton: View {
    let systemImage: String
    let label: String
    var help: String?
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Image(systemName: systemImage)
                .font(PerryTheme.Icon.utility)
                .frame(width: PerryTheme.Icon.hit, height: PerryTheme.Icon.hit)
                .contentShape(Rectangle())
        }
        .buttonStyle(RailRowStyle(cornerRadius: PerryTheme.Radius.control))
        .foregroundStyle(PerryTheme.Colors.icon)
        .accessibilityLabel(label)
        .help(help ?? label)
    }
}

struct RailRowStyle: ButtonStyle {
    var cornerRadius: CGFloat = 8

    func makeBody(configuration: Configuration) -> some View {
        RailRowBody(configuration: configuration, cornerRadius: cornerRadius)
    }

    private struct RailRowBody: View {
        let configuration: ButtonStyleConfiguration
        let cornerRadius: CGFloat
        @Environment(\.isFocused) private var isFocused
        @State private var hovering = false

        var body: some View {
            configuration.label
                .background(
                    RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
                        .fill(PerryTheme.Colors.veil(configuration.isPressed ? 0.1 : hovering ? 0.05 : 0))
                )
                .overlay {
                    if isFocused { RoundedRectangle(cornerRadius: cornerRadius, style: .continuous).strokeBorder(PerryTheme.Colors.accent, lineWidth: 2) }
                }
                .onHover { hovering = $0 }
                .animation(PerryTheme.Motion.snap, value: hovering)
        }
    }
}
