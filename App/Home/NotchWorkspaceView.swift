import AppKit
import SwiftUI
import PerryBrain
import PerryCore
import PerryGuide
import PerryOverlay
import PerryRuntimes

struct NotchWorkspaceView: View {
    @ObservedObject var model: HomeModel
    @State private var choosesTarget = false
    @State private var preferredName: String?
    @State private var highlightedThread: UUID?
    @FocusState private var composerFocused: Bool
    @FocusState private var searchFocused: Bool
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.notchMood) private var mood
    @Namespace private var railNamespace
    @AppStorage(PerryPreferences.$settingsTab.key) private var settingsPage = SettingsPage.general.rawValue

    var body: some View {
        HStack(spacing: 0) {
            Group {
                if model.sidebarSelection == .settings {
                    SettingsSidebar { model.sidebarSelection = nil }
                } else {
                    rail
                }
            }
            .frame(width: 184)
            Rectangle()
                .fill(PerryTheme.Colors.subtleSeparator)
                .frame(width: 1)
            VStack(spacing: 0) {
                if let error = model.storageError {
                    storageErrorStrip(error)
                }
                Group {
                    if model.sidebarSelection == nil {
                        resting
                            .transition(pageTransition)
                    } else {
                        focusedPage
                            .transition(pageTransition)
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .animation(reduceMotion ? nil : PerryTheme.Motion.panelStateChange, value: model.sidebarSelection)
            }
        }
        .foregroundStyle(PerryTheme.Colors.text)
        .disabled(choosesTarget)
        .accessibilityHidden(choosesTarget)
        .overlay {
            if choosesTarget {
                VStack(alignment: .leading, spacing: 12) {
                    Button("Back", systemImage: "chevron.left") { choosesTarget = false }
                        .buttonStyle(.borderless)
                        .keyboardShortcut(.cancelAction)
                        .focusable()
                        .onKeyPress(keys: [.return, .space]) { _ in
                            choosesTarget = false
                            return .handled
                        }
                    CompactTargetChooser(selection: currentTarget) { target in
                        setTarget(target)
                        choosesTarget = false
                    }
                }
                .padding(24)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .background(PerryTheme.Colors.canvas)
            }
        }
        .tint(PerryTheme.Colors.accent)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .onChange(of: choosesTarget) { _, choosing in
            searchFocused = false
            if !choosing { composerFocused = true }
        }
        .onChange(of: searchFocused) { _, focused in
            if !focused { highlightedThread = nil }
        }
        .onChange(of: model.search) { _, _ in highlightedThread = nil }
        .onAppear { preferredName = model.deps.controller?.memoryFiles?.profileField("Name") }
        .onChange(of: model.storageError) { _, error in
            if let error { AccessibilityNotification.Announcement(error).post() }
        }
        .onChange(of: model.composerNotice) { _, notice in
            if let notice { AccessibilityNotification.Announcement(notice).post() }
        }
    }

    private var rail: some View {
        VStack(alignment: .leading, spacing: 0) {
            railHeader
            railSearch
            if !searching { railLinks }
            railThreads
            Rectangle()
                .fill(PerryTheme.Colors.subtleSeparator)
                .frame(height: 1)
            railFooter
        }
    }

    private var searching: Bool {
        !model.search.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    private func newConversation() {
        model.search = ""
        searchFocused = false
        model.sidebarSelection = nil
        composerFocused = true
    }

    private var railHeader: some View {
        Button(action: newConversation) {
            HStack(spacing: 8) {
                PerryCharacterView(pose: PerryCharacterPose(), size: 20)
                Text("perry")
                    .font(PerryTheme.Scale.wordmark)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.pressable)
        .accessibilityLabel("Home")
        .help("Home (⌘[)")
        .padding(.horizontal, 14)
        .padding(.top, 16)
        .padding(.bottom, 12)
    }

    private var railSearch: some View {
        HStack(spacing: 6) {
            HStack(spacing: 6) {
                Image(systemName: "magnifyingglass")
                    .font(PerryTheme.Icon.rail)
                    .foregroundStyle(PerryTheme.Colors.icon)
                    .accessibilityHidden(true)
                TextField("Search…", text: $model.search)
                    .textFieldStyle(.plain)
                    .focused($searchFocused)
                    .accessibilityLabel("Search conversations")
                    .onSubmit {
                        let matches = model.filteredThreads
                        if let thread = matches.first(where: { $0.id == highlightedThread }) ?? matches.first {
                            openThread(thread.id)
                        }
                    }
                    .onKeyPress(keys: [.upArrow, .downArrow]) { key in
                        let matches = model.filteredThreads
                        guard !matches.isEmpty else { return .ignored }
                        let down = key.key == .downArrow
                        let index = matches.firstIndex { $0.id == highlightedThread } ?? (down ? -1 : matches.count)
                        highlightedThread = matches[min(max(index + (down ? 1 : -1), 0), matches.count - 1)].id
                        return .handled
                    }
                    .onExitCommand {
                        if model.search.isEmpty { searchFocused = false }
                        else { model.search = "" }
                    }
                if !model.search.isEmpty {
                    Button("Clear search", systemImage: "xmark.circle.fill") {
                        model.search = ""
                        searchFocused = true
                    }
                    .labelStyle(.iconOnly)
                    .keyboardShortcut(searchFocused ? .cancelAction : nil)
                    .buttonStyle(.plain)
                    .foregroundStyle(PerryTheme.Colors.textSecondary)
                }
            }
            .padding(.horizontal, 9)
            .padding(.vertical, 6)
            .background(PerryTheme.Colors.surface, in: RoundedRectangle(cornerRadius: PerryTheme.Radius.control, style: .continuous))
            Button(action: newConversation) {
                Image(systemName: "square.and.pencil")
                    .font(PerryTheme.Icon.utility)
                    .frame(width: PerryTheme.Icon.hit, height: PerryTheme.Icon.hit)
                    .contentShape(Rectangle())
            }
            .buttonStyle(RailRowStyle(cornerRadius: PerryTheme.Radius.control))
            .foregroundStyle(PerryTheme.Colors.icon)
            .keyboardShortcut("n", modifiers: .command)
            .accessibilityLabel("New conversation")
            .help("New conversation (⌘N)")
        }
        .padding(.horizontal, 12)
    }

    private var railLinks: some View {
        VStack(alignment: .leading, spacing: 1) {
            railLink("Tasks", systemImage: "bolt.fill", tint: PerryCharacterView.sage, selection: .tasks, shortcut: "1", count: model.deps.backgroundTasks?.runningCount ?? 0)
            railLink("Routines", systemImage: "repeat", tint: TileTint.blue, selection: .routines, shortcut: "2")
            railLink("Files", systemImage: "folder.fill", tint: TileTint.teal, selection: .files, shortcut: "3")
            railLink("Suggestions", systemImage: "lightbulb.fill", tint: TileTint.peach, selection: .suggestions, shortcut: "4", count: model.suggestions.count)
            railLink("History", systemImage: "clock.fill", tint: TileTint.lilac, selection: .history, shortcut: "5")
        }
        .padding(.horizontal, 8)
        .padding(.top, 12)
    }

    private var railThreads: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 14) {
                    if searching || !model.threads.isEmpty {
                        recentThreads
                    }
                    if !searching { helpersSection }
                }
                .padding(.horizontal, 4)
                .padding(.vertical, 10)
            }
            .mask {
                VStack(spacing: 0) {
                    Rectangle()
                    LinearGradient(colors: [.black, .clear], startPoint: .top, endPoint: .bottom).frame(height: 20)
                }
            }
            .onChange(of: model.sidebarSelection) { _, selection in
                if case .thread(let id) = selection { proxy.scrollTo(id) }
            }
            .onChange(of: highlightedThread) { _, id in
                if let id { proxy.scrollTo(id) }
            }
        }
        .background {
            Button("Search conversations") {
                composerFocused = false
                searchFocused = true
            }
                .keyboardShortcut("f", modifiers: .command)
                .opacity(0)
                .allowsHitTesting(false)
                .accessibilityHidden(true)
        }
    }

    private var recentThreads: some View {
        LazyVStack(alignment: .leading, spacing: 2) {
            Text(searching ? "Conversations" : "Recent")
                .font(PerryTheme.Scale.meta)
                .foregroundStyle(PerryTheme.Colors.textSecondary)
                .padding(.horizontal, 8)
                .padding(.bottom, 2)
            ForEach(model.filteredThreads) { thread in
                threadRow(thread)
            }
            if searching, model.filteredThreads.isEmpty {
                Text("No conversations found")
                    .font(PerryTheme.Scale.secondary)
                    .foregroundStyle(PerryTheme.Colors.textSecondary)
                    .padding(.horizontal, 8)
            }
        }
    }

    private func openThread(_ id: UUID) {
        searchFocused = false
        model.sidebarSelection = .thread(id)
    }

    private func threadRow(_ thread: PerryThread) -> some View {
        let busy = model.isBusy(thread.id)
        let selected = model.sidebarSelection == .thread(thread.id)
        return Button {
            openThread(thread.id)
        } label: {
            HStack(spacing: 7) {
                if busy {
                    Circle().fill(PerryTheme.Colors.accent)
                        .frame(width: PerryTheme.Sizing.statusDot, height: PerryTheme.Sizing.statusDot)
                        .accessibilityHidden(true)
                }
                Text(thread.title.isEmpty ? "Untitled" : thread.title)
                    .font(PerryTheme.Scale.body)
                    .lineLimit(1)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 8)
            .padding(.vertical, 5)
            .background { selectionPill(selected) }
            .overlay {
                if highlightedThread == thread.id {
                    RoundedRectangle(cornerRadius: PerryTheme.Radius.control).strokeBorder(PerryTheme.Colors.accent)
                }
            }
            .contentShape(RoundedRectangle(cornerRadius: PerryTheme.Radius.control, style: .continuous))
        }
        .buttonStyle(RailRowStyle(cornerRadius: PerryTheme.Radius.control))
        .accessibilityAddTraits(selected ? .isSelected : [])
        .accessibilityValue(busy ? "Working" : "")
        .help("\(thread.title.isEmpty ? "Untitled" : thread.title)\n\(thread.updatedAt.formatted(.relative(presentation: .named)))")
    }

    private var helpersSection: some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack {
                Text("Helpers")
                    .font(PerryTheme.Scale.meta)
                    .foregroundStyle(PerryTheme.Colors.textSecondary)
                Spacer()
                Button {
                    searchFocused = false
                    model.sidebarSelection = .perryEditor(nil)
                } label: {
                    Image(systemName: "plus").font(PerryTheme.Icon.utility).imageScale(.small)
                }
                .buttonStyle(.pressable)
                .foregroundStyle(PerryTheme.Colors.icon)
                .accessibilityLabel("New helper")
                .help("New helper: its own job, schedule, and memory")
            }
            .padding(.horizontal, 8)
            .padding(.bottom, 2)
            if model.perrys.isEmpty {
                Button {
                    searchFocused = false
                    model.sidebarSelection = .perryEditor(nil)
                } label: {
                    Text("New helper")
                        .font(PerryTheme.Scale.secondary)
                        .lineLimit(1)
                        .foregroundStyle(PerryTheme.Colors.textSecondary)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, 8)
                        .padding(.vertical, 4)
                        .contentShape(Rectangle())
                }
                .buttonStyle(RailRowStyle(cornerRadius: PerryTheme.Radius.control))
                .help("Make a helper for a job you repeat")
            }
            ForEach(model.perrys) { perry in
                helperRow(perry)
            }
        }
    }

    private func helperRow(_ perry: Perry) -> some View {
        Button {
            model.onPerrySelected?(perry)
        } label: {
            HStack(spacing: 10) {
                PerryCharacterView(pose: PerryCharacterPose(), size: 22)
                VStack(alignment: .leading, spacing: 1) {
                    Text(perry.name)
                        .font(PerryTheme.Scale.chip)
                        .lineLimit(1)
                    Text(perry.job)
                        .font(PerryTheme.Scale.secondary)
                        .foregroundStyle(PerryTheme.Colors.textSecondary)
                        .lineLimit(1)
                }
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 6)
            .contentShape(RoundedRectangle(cornerRadius: PerryTheme.Radius.control, style: .continuous))
        }
        .buttonStyle(RailRowStyle(cornerRadius: PerryTheme.Radius.control))
        .help("\(perry.name)\n\(perry.job)")
        .contextMenu {
            Button("Edit \(perry.name)…") { model.sidebarSelection = .perryEditor(perry.id) }
        }
    }

    private var railFooter: some View {
        HStack {
            Button {
                openSettings(.apps)
            } label: {
                Label {
                    Text("Apps")
                } icon: {
                    SymbolTile(systemImage: "square.grid.2x2.fill", tint: TileTint.pink)
                }
                .font(PerryTheme.Scale.body)
            }
            .buttonStyle(.pressable)
            .accessibilityHint("Open connected apps settings")
            Spacer()
            Button {
                model.sidebarSelection = .settings
            } label: {
                Label("Settings", systemImage: "gearshape")
                    .labelStyle(.iconOnly)
                    .font(PerryTheme.Icon.rail)
                    .foregroundStyle(PerryTheme.Colors.icon)
            }
            .buttonStyle(.pressable)
            .help("Settings")
        }
        .padding(.horizontal, 14)
        .padding(.top, 10)
        .padding(.bottom, NotchLayout.bottomInset)
    }

    private var greetingPose: PerryCharacterPose {
        var pose = PerryCharacterPose()
        pose.face = model.newConversationDraft.isEmpty ? .happy : .open
        pose.gaze = CGVector(dx: 0.35, dy: 0.8)
        return pose
    }

    private var resting: some View {
        VStack(spacing: 0) {
            windowControls
                .padding(.horizontal, 14)
                .padding(.top, 12)

            Spacer(minLength: 12)

            VStack(alignment: .leading, spacing: 20) {
                HStack(alignment: .center, spacing: 12) {
                    if mood == .resting {
                        PerryCharacterView(pose: greetingPose, size: 46)
                    } else {
                        PerryCharacter(mood: mood, size: 46)
                    }
                    VStack(alignment: .leading, spacing: 4) {
                        Text(greeting)
                            .font(PerryTheme.Scale.display)
                            .lineLimit(1)
                            .minimumScaleFactor(0.85)
                        GestureHint()
                    }
                }

                VStack(alignment: .leading, spacing: 10) {
                    ViewThatFits(in: .horizontal) {
                        modeButtons(showIcons: true)
                        modeButtons(showIcons: false)
                    }
                    .disabled(model.isCreatingConversation)
                    WorkspaceComposer(
                        text: Binding(
                            get: { model.newConversationDraft },
                            set: { model.updateNewDraft($0) }
                        ),
                        placeholder: model.composerMode.prompt,
                        sendLabel: model.composerMode.action,
                        canSend: !model.isCreatingConversation,
                        focusOnAppear: !choosesTarget,
                        focused: $composerFocused,
                        onVoice: model.composerMode == .ask ? model.deps.controller.map { controller in
                            { controller.subsystems.talkSession.startClick() }
                        } : nil
                    ) {
                        model.onStartConversation?(model.newConversationDraft)
                    }
                    if model.composerMode == .ask {
                        targetButton
                    } else {
                        Text(model.composerMode.hint)
                            .font(PerryTheme.Scale.secondary)
                            .foregroundStyle(PerryTheme.Colors.textSecondary)
                            .padding(.horizontal, 8)
                            .frame(minHeight: PerryTheme.Icon.hit)
                    }
                    if let notice = model.composerNotice {
                        StatusLabel(notice, .attention)
                            .font(PerryTheme.Scale.body)
                    } else if let starter = model.starter {
                        Button {
                            guard model.starter == starter else { return }
                            model.updateNewDraft(starter)
                            composerFocused = true
                        } label: {
                            Label("Try “\(starter)”", systemImage: "arrow.up.right")
                                .font(PerryTheme.Scale.secondary)
                                .padding(.horizontal, 8)
                                .frame(minHeight: PerryTheme.Icon.hit)
                        }
                        .buttonStyle(RailRowStyle())
                        .foregroundStyle(PerryTheme.Colors.textSecondary)
                        .help("Put this example in the message box so you can edit it")
                    } else if model.threads.isEmpty {
                        Text("Shift-Return for a new line")
                            .font(PerryTheme.Scale.secondary)
                            .foregroundStyle(PerryTheme.Colors.textSecondary)
                            .padding(.horizontal, 8)
                            .frame(minHeight: PerryTheme.Icon.hit)
                    }
                }
            }
            .frame(maxWidth: 500, alignment: .leading)
            .padding(.horizontal, 32)

            Spacer(minLength: 20)

            VStack(spacing: 8) {
                UnsavedInputRecoveryButton(model: model)
            }
            .padding(.horizontal, 16)
            .padding(.bottom, 12)
        }
    }

    private func modeButtons(showIcons: Bool) -> some View {
        HStack(spacing: 3) {
            ForEach(HomeModel.ComposerMode.allCases, id: \.self) { mode in
                let selected = model.composerMode == mode
                Button {
                    model.composerMode = mode
                    model.composerNotice = nil
                    composerFocused = true
                } label: {
                    HStack(spacing: 6) {
                        if showIcons {
                            Image(systemName: mode.systemImage).imageScale(.small).accessibilityHidden(true)
                        }
                        Text(mode.title)
                    }
                    .font(PerryTheme.Scale.chip)
                    .foregroundStyle(selected ? PerryTheme.Colors.accent : PerryTheme.Colors.textSecondary)
                    .padding(.horizontal, 9)
                    .frame(height: 30)
                    .background(PerryTheme.Colors.accent.opacity(selected ? 0.12 : 0), in: RoundedRectangle(cornerRadius: PerryTheme.Radius.control))
                    .contentShape(Rectangle())
                }
                .buttonStyle(RailRowStyle())
                .accessibilityAddTraits(selected ? .isSelected : [])
                .help(mode.hint)
            }
        }
        .fixedSize()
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
        .padding(.horizontal, 16)
        .padding(.top, 8)
    }

    private var windowControls: some View {
        HStack(spacing: 2) {
            Spacer()
            if let controller = model.deps.controller {
                NotchCommandsMenu(controller: controller)
                    .frame(width: 28, height: 28)
                    .help("More")
            }
            WindowControlButton(systemImage: "xmark", label: "Close") {
                model.deps.controller?.collapseNotch()
            }
        }
    }

    private func railLink(_ title: String, systemImage: String, tint: Color, selection: HomeModel.Selection, shortcut: KeyEquivalent, count: Int = 0) -> some View {
        Button {
            searchFocused = false
            model.sidebarSelection = selection
        } label: {
            HStack(spacing: 10) {
                SymbolTile(systemImage: systemImage, tint: tint)
                Text(title)
                    .font(PerryTheme.Scale.body)
                Spacer(minLength: 0)
                if count > 0 {
                    Text("\(count)")
                        .font(PerryTheme.Scale.section)
                        .monospacedDigit()
                        .foregroundStyle(PerryTheme.Colors.textSecondary)
                        .contentTransition(.numericText(value: Double(count)))
                }
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 6)
            .background { selectionPill(model.sidebarSelection == selection) }
            .contentShape(RoundedRectangle(cornerRadius: PerryTheme.Radius.control, style: .continuous))
        }
        .buttonStyle(RailRowStyle(cornerRadius: PerryTheme.Radius.control))
        .keyboardShortcut(shortcut, modifiers: .command)
        .help("\(title) (⌘\(String(shortcut.character)))")
        .accessibilityAddTraits(model.sidebarSelection == selection ? .isSelected : [])
    }

    @ViewBuilder
    private func selectionPill(_ selected: Bool) -> some View {
        if selected {
            RoundedRectangle(cornerRadius: PerryTheme.Radius.control, style: .continuous)
                .fill(PerryTheme.Colors.veil(0.1))
                .matchedGeometryEffect(id: "railSelection", in: railNamespace)
        }
    }

    private var greeting: String {
        let hour = Calendar.current.component(.hour, from: Date())
        let daypart: String
        switch hour {
        case 5..<12: daypart = "morning"
        case 12..<17: daypart = "afternoon"
        default: daypart = "evening"
        }
        let name = OnboardingDirector.suggestedName(saved: preferredName, fullName: NSFullUserName())
        return name.isEmpty ? "\(daypart.capitalized)." : "\(daypart.capitalized), \(name)."
    }

    private var focusedPage: some View {
        VStack(spacing: 0) {
            HStack(spacing: 12) {
                Text(pageTitle)
                    .font(PerryTheme.Scale.title)
                    .lineLimit(1)
                    .help(pageTitle)
                    .accessibilityAddTraits(.isHeader)
                Spacer(minLength: 8)
                windowControls
                    .fixedSize()
            }
            .padding(.leading, 20)
            .padding(.trailing, 14)
            .frame(height: 52)
            .background {
                Button("Home", action: newConversation)
                    .keyboardShortcut("[", modifiers: .command)
                    .opacity(0)
                    .allowsHitTesting(false)
                    .accessibilityHidden(true)
            }

            Rectangle()
                .fill(PerryTheme.Colors.subtleSeparator)
                .frame(height: 1)

            page
                .id(model.sidebarSelection)
                .transition(pageTransition)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    private var pageTransition: AnyTransition {
        reduceMotion ? .opacity : .opacity.combined(with: .offset(y: 6))
    }

    private var currentTarget: ScreenTargetHint? {
        if case .thread(let id) = model.sidebarSelection { return model.conversationTargets[id] }
        return model.newConversationTarget
    }

    private func setTarget(_ target: ScreenTargetHint?) {
        if case .thread(let id) = model.sidebarSelection {
            model.conversationTargets[id] = target
        } else {
            model.newConversationTarget = target
        }
    }

    private var targetButton: some View {
        let target = currentTarget
        let busy = if case .thread(let id) = model.sidebarSelection { model.isBusy(id) } else { model.isCreatingConversation }
        return HStack(spacing: 0) {
            Button {
                choosesTarget = true
            } label: {
                HStack(spacing: 6) {
                    if let target, let bundleID = CompactTargetChooser.bundleID(target) {
                        BrandMark(id: bundleID, bundleID: bundleID, size: 16)
                    } else {
                        Image(systemName: "macwindow").accessibilityHidden(true)
                    }
                    Text(target.map(CompactTargetChooser.targetName) ?? "Choose window")
                        .lineLimit(1)
                        .truncationMode(.middle)
                }
                .padding(.horizontal, 8)
                .frame(height: PerryTheme.Icon.hit)
                .contentShape(Rectangle())
            }
            .help(target?.windowTitle ?? "Choose which window Perry can see")
            if target != nil {
                WindowControlButton(systemImage: "xmark", label: "Remove window") { setTarget(nil) }
            }
        }
        .buttonStyle(RailRowStyle())
        .font(PerryTheme.Scale.secondary)
        .foregroundStyle(target == nil ? PerryTheme.Colors.textSecondary : PerryTheme.Colors.accent)
        .background(PerryTheme.Colors.accent.opacity(target == nil ? 0 : 0.1), in: RoundedRectangle(cornerRadius: PerryTheme.Radius.control))
        .disabled(busy)
        .opacity(busy ? 0.6 : 1)
    }

    private var pageTitle: String {
        switch model.sidebarSelection {
        case .thread(let id):
            model.threads.first { $0.id == id }.flatMap { $0.title.isEmpty ? nil : $0.title } ?? "New conversation"
        case .history: "History"
        case .tasks: "Tasks"
        case .routines: "Routines"
        case .files: "Files"
        case .suggestions: "Suggestions"
        case .settings: SettingsPage(stored: settingsPage).title
        case .whatsNew: "What’s new"
        case .perryEditor(let id):
            id.flatMap { id in model.perrys.first { $0.id == id }?.name } ?? "New helper"
        case nil: "Perry"
        }
    }

    @ViewBuilder
    private var page: some View {
        switch model.sidebarSelection {
        case .thread(let id):
            if let thread = model.threads.first(where: { $0.id == id }) {
                HomeConversationView(thread: thread, model: model, focusComposer: !choosesTarget, composerAccessory: AnyView(targetButton))
                    .id(thread.id)
            } else {
                pagePlaceholder("Pick a conversation")
            }
        case .suggestions:
            SuggestionsView(model: model)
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
                pagePlaceholder("Couldn’t load Tasks. Reopen Perry.")
            }
        case .routines:
            RoutinesView(model: model)
        case .files:
            FilesPage(roots: model.deps.fileRoots, perrys: model.perrys)
        case .settings:
            if let controller = model.deps.controller {
                SettingsView(controller: controller)
            } else {
                pagePlaceholder("Couldn’t load Settings. Reopen Perry.")
            }
        case .whatsNew:
            WhatsNewView(onDone: { model.sidebarSelection = nil })
        case .perryEditor(let id):
            if let store = model.deps.controller?.subsystems.perryStore {
                PerryEditorView(perry: id.flatMap { id in model.perrys.first { $0.id == id } }, model: model, store: store)
                    .id(id)
            } else {
                pagePlaceholder("Couldn’t load helpers. Reopen Perry.")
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

    private func openSettings(_ page: SettingsPage) {
        PerryPreferences.settingsTab = page.rawValue
        model.sidebarSelection = .settings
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
