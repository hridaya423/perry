import AppKit
import Combine
import SwiftUI
import PerryBrain
import PerryOverlay

final class FirstClickHostingView<Content: View>: NSHostingView<Content> {
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
}

extension EnvironmentValues {
    @Entry var notchMood: PerryMood = .resting
    @Entry var notchCameraInset: CGFloat = 24
}

struct CompactConversationView: View {
    @ObservedObject var controller: AppController
    @ObservedObject private var model: HomeModel
    @ObservedObject private var presentation = NotchPresentation.shared
    @ObservedObject private var expansion: NotchExpansion
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var metrics: NotchLayout.Metrics
    @State private var mood: PerryMood = .resting

    init(controller: AppController) {
        self.controller = controller
        self.model = controller.subsystems.homeController.homeModel
        self.expansion = controller.sessionPanel.expansion
        _metrics = State(initialValue: NotchLayout.Metrics(controller.sessionPanel.screen ?? NotchGeometry.screenUnderPointer()))
    }

    private var cameraInset: CGFloat { metrics.cameraInset }

    private var size: CGSize {
        NotchLayout.size(NotchLayout.mode(presentation, expansion: expansion, selection: model.sidebarSelection, showsPeek: peeking), cameraInset: cameraInset, screen: metrics.screen)
    }

    private var grown: Bool { expansion.open || reduceMotion }
    private var shape: NotchShape { grown ? .open : .closed }
    private var shapeSize: CGSize { grown ? size : metrics.closed }

    var body: some View {
        VStack(spacing: 0) {
            Color.clear.frame(height: cameraInset)
            if !peeking, let entry = presentation.current, presentation.showsInteraction {
                ZStack {
                    if entry.priority != .voice { interactionBar }
                }
                .frame(height: NotchLayout.bar(entry.priority))
            }
            NotchInteractionHost(presentation: presentation) {
                if !expansion.isResting { workspace }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            if presentation.current != nil, !presentation.showsInteraction, !peeking {
                HStack {
                    Spacer()
                    Button("Back to task", systemImage: "arrow.up.right") {
                        presentation.showsInteraction = true
                        controller.showPanel()
                    }.buttonStyle(.borderless)
                }
                .font(PerryTheme.Scale.secondary)
                .padding(.horizontal, NotchLayout.contentInset)
                .frame(height: NotchLayout.returnBar)
            }
        }
        .padding(.horizontal, NotchShape.open.topRadius)
        .padding(.bottom, fillsToBottom ? 0 : NotchLayout.bottomInset)
        .opacity(expansion.contentShown ? 1 : 0)
        .offset(y: expansion.contentShown || reduceMotion ? 0 : -8)
        .frame(width: size.width, height: size.height)
        .mask(alignment: .top) { shape.frame(width: shapeSize.width, height: shapeSize.height) }
        .background(alignment: .top) {
            shape.surface(crown: cameraInset + 8, lifted: expansion.open)
                .frame(width: shapeSize.width, height: shapeSize.height)
        }
        .opacity(reduceMotion && !expansion.open ? 0 : 1)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .animation(reduceMotion ? PerryTheme.Motion.reducedResize : PerryTheme.Motion.resize, value: size)
        .foregroundStyle(PerryTheme.Colors.text)
        .tint(PerryTheme.Colors.accent)
        .preferredColorScheme(.dark)
        .environment(\.colorScheme, .dark)
        .environment(\.notchMood, mood)
        .environment(\.notchCameraInset, cameraInset)
        .environment(\.perryCharacterPaused, !expansion.contentShown)
        .onReceive(controller.subsystems.overlayState.$voiceState.combineLatest(controller.subsystems.overlayState.$buddyState)
            .map(PerryMood.init).removeDuplicates()) { mood = $0 }
        .onAppear { updateCameraInset() }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didChangeScreenParametersNotification)) { _ in updateCameraInset() }
        .onReceive(NotificationCenter.default.publisher(for: NSWindow.didChangeScreenNotification)) { _ in updateCameraInset() }
        .onChange(of: model.sidebarSelection) { _, _ in
            expansion.peeking = false
            controller.refreshNotchLayout()
        }
        .onChange(of: expansion.peeking) { _, _ in controller.refreshNotchLayout() }
        .onChange(of: expansion.peekHeight) { _, _ in controller.refreshNotchLayout() }
        .onChange(of: expansion.homeHeight) { _, _ in controller.refreshNotchLayout() }
        .onChange(of: expansion.pageHeight) { _, _ in controller.refreshNotchLayout() }
        .onChange(of: expansion.onboardingHeight) { _, _ in controller.refreshNotchLayout() }
        .onChange(of: presentation.current?.id) { _, _ in controller.refreshNotchLayout() }
        .task(id: presentation.current?.contentHeight) { controller.refreshNotchLayout() }
    }

    @ViewBuilder
    private var workspace: some View {
        if peeking {
            NotchPeekView(model: model, presentation: presentation, expansion: expansion, onOpen: open, onExpand: expand,
                          onSettings: { openSettings(.general) })
                .fixedSize(horizontal: false, vertical: true)
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { height in
                    var transaction = Transaction()
                    transaction.disablesAnimations = expansion.peekHeight == nil
                    withTransaction(transaction) { expansion.peekHeight = height }
                }
                .padding(.top, NotchLayout.topInset)
                .frame(maxHeight: .infinity, alignment: .top)
        } else if model.sidebarSelection != .settings, let onboarding = model.onboarding {
            OnboardingNotchView(director: onboarding, model: model)
                .fixedSize(horizontal: false, vertical: true)
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { height in
                    var transaction = Transaction()
                    transaction.disablesAnimations = expansion.onboardingHeight == nil
                    withTransaction(transaction) { expansion.onboardingHeight = height }
                }
                .onDisappear { expansion.onboardingHeight = nil }
                .frame(maxHeight: .infinity, alignment: .top)
        } else {
            NotchWorkspaceView(model: model, expansion: expansion)
        }
    }

    private var fillsToBottom: Bool {
        guard presentation.current == nil else { return false }
        return !peeking && (model.sidebarSelection == .settings || model.onboarding == nil)
    }

    private var peeking: Bool {
        expansion.peeking && model.onboarding == nil
    }

    private var interactionBar: some View {
        HStack(spacing: 2) {
            WindowControlButton(systemImage: "chevron.left", label: "Back to Perry", action: controller.showWorkspace)
            Spacer()
            WindowControlButton(systemImage: "chevron.up", label: "Collapse", action: controller.collapseNotch)
        }
        .padding(.horizontal, NotchLayout.contentInset - 6)
    }

    private func open(_ row: PeekRow) {
        switch row.kind {
        case .needsYou: presentation.showsInteraction = true
        case .setup:
            expansion.peeking = false
            controller.runOnboarding(force: false)
        case .task:
            if let id = UUID(uuidString: row.id), model.threads.contains(where: { $0.id == id }) {
                expansion.peekThread = id
                controller.sessionPanel.focusWithoutActivating()
                return
            }
            model.sidebarSelection = .tasks
        }
        controller.showPanel()
    }

    private func expand() {
        if let id = expansion.peekThread {
            model.sidebarSelection = .thread(id)
            expansion.peekThread = nil
        }
        controller.showPanel()
    }

    private func openSettings(_ page: SettingsPage) {
        expansion.peekThread = nil
        PerryPreferences.settingsTab = page.rawValue
        model.sidebarSelection = .settings
        controller.showPanel()
    }

    private func updateCameraInset() {
        metrics = NotchLayout.Metrics(controller.sessionPanel.screen ?? NotchGeometry.screenUnderPointer())
    }
}

struct CompactTargetChooser: View {
    var selection: ScreenTargetHint?
    var onSelect: (ScreenTargetHint?) -> Void
    @State private var choices: [Choice] = []
    @State private var query = ""
    @FocusState private var searching: Bool

    struct Choice {
        let target: ScreenTargetHint
        let title: String
        let app: String

        func matches(_ query: String) -> Bool {
            query.isEmpty || title.localizedStandardContains(query) || app.localizedStandardContains(query)
        }
    }

    private func refresh() {
        choices = EnvironmentProbe.availableTargets().map { target in
            let app = Self.applicationName(target)
            return Choice(target: target, title: target.windowTitle?.isEmpty == false ? Self.targetName(target) : app, app: app)
        }
    }

    var body: some View {
        let term = query.trimmingCharacters(in: .whitespacesAndNewlines)
        let matches = choices.filter { $0.matches(term) }
        VStack(alignment: .leading, spacing: 12) {
            Text("Choose an app or window")
                .titleType()
                .accessibilityAddTraits(.isHeader)
            HStack(spacing: 8) {
                Image(systemName: "magnifyingglass").accessibilityHidden(true)
                TextField("Find a window…", text: $query)
                    .textFieldStyle(.plain)
                    .focused($searching)
                    .onSubmit {
                        if matches.count == 1 { onSelect(matches[0].target) }
                    }
                if !query.isEmpty {
                    Button("Clear search", systemImage: "xmark.circle.fill") {
                        query = ""
                        searching = true
                    }
                    .labelStyle(.iconOnly)
                    .buttonStyle(.plain)
                }
            }
            .padding(10)
            .background(PerryTheme.Colors.surface, in: RoundedRectangle(cornerRadius: PerryTheme.Radius.control))
            .overlay {
                RoundedRectangle(cornerRadius: PerryTheme.Radius.control)
                    .strokeBorder(searching ? PerryTheme.Colors.accent : PerryTheme.Colors.subtleSeparator)
            }
            ScrollView {
                if matches.isEmpty {
                    Text(choices.isEmpty ? "Open the app you want to use, then refresh." : "No matching windows. Try an app name.")
                        .foregroundStyle(PerryTheme.Colors.textSecondary)
                        .padding(.top, 12)
                }
                LazyVStack(alignment: .leading, spacing: 4) {
                    ForEach(matches.indices, id: \.self) { index in
                        choiceRow(matches[index])
                    }
                }
            }
            .frame(maxHeight: 260)
            HStack {
                Button("Refresh", systemImage: "arrow.clockwise", action: refresh)
                Spacer()
                Button("No window") { onSelect(nil) }
            }
            .buttonStyle(InkButtonStyle(.secondary))
            .controlSize(.small)
        }
        .font(PerryTheme.Scale.body)
        .frame(maxWidth: 420, alignment: .leading)
        .onAppear {
            refresh()
            searching = true
        }
    }

    private func choiceRow(_ choice: Choice) -> some View {
        let selected = selection == choice.target
        return Button {
            onSelect(choice.target)
        } label: {
            HStack(spacing: 10) {
                if let bundleID = Self.bundleID(choice.target) {
                    BrandMark(id: bundleID, name: choice.app, bundleID: bundleID)
                }
                VStack(alignment: .leading, spacing: 3) {
                    Text(choice.title).lineLimit(1).truncationMode(.middle)
                    Text(choice.target.windowID == nil ? "Application" : choice.app)
                        .font(PerryTheme.Scale.secondary)
                        .foregroundStyle(PerryTheme.Colors.textSecondary)
                }
                Spacer(minLength: 4)
                if selected {
                    Image(systemName: "checkmark").foregroundStyle(PerryTheme.Colors.accent).accessibilityHidden(true)
                }
            }
            .padding(8)
            .contentShape(Rectangle())
        }
        .buttonStyle(RailRowStyle())
        .accessibilityAddTraits(selected ? .isSelected : [])
        .help(choice.title)
        .focusable()
        .onKeyPress(keys: [.return, .space]) { _ in
            onSelect(choice.target)
            return .handled
        }
    }

    static func bundleID(_ target: ScreenTargetHint) -> String? {
        target.bundleID ?? target.processID.flatMap { NSRunningApplication(processIdentifier: $0)?.bundleIdentifier }
    }

    static func applicationName(_ target: ScreenTargetHint) -> String {
        if let pid = target.processID,
           let name = NSRunningApplication(processIdentifier: pid)?.localizedName { return name }
        if let bundleID = target.bundleID,
           let url = NSWorkspace.shared.urlForApplication(withBundleIdentifier: bundleID) {
            return url.deletingPathExtension().lastPathComponent
        }
        return "Application"
    }

    static func targetName(_ target: ScreenTargetHint) -> String {
        if let title = target.windowTitle, !title.isEmpty { return title }
        return applicationName(target)
    }
}

struct NotchInteractionHost<Workspace: View>: View {
    @ObservedObject var presentation: NotchPresentation
    @ViewBuilder var workspace: () -> Workspace
    @State private var viewport: CGFloat = 0

    private var showsInteraction: Bool {
        presentation.current != nil && presentation.showsInteraction
    }

    var body: some View {
        ZStack {
            if !showsInteraction || presentation.current?.preservesWorkspace == true {
                workspace()
                    .frame(width: showsInteraction ? 0 : nil,
                           height: showsInteraction ? 0 : nil)
                    .clipped()
                    .opacity(showsInteraction ? 0 : 1)
                    .allowsHitTesting(!showsInteraction)
                    .accessibilityHidden(showsInteraction)
                    .disabled(showsInteraction)
            }
            if let entry = presentation.current, presentation.showsInteraction {
                ScrollView {
                    entry.content
                        .frame(maxWidth: .infinity, alignment: .topLeading)
                        .fixedSize(horizontal: false, vertical: true)
                        .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { height in
                            var transaction = Transaction()
                            transaction.disablesAnimations = entry.contentHeight == nil
                            withTransaction(transaction) { presentation.measure(entry.id, height: height) }
                        }
                }
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { viewport = $0 }
                .mask {
                    VStack(spacing: 0) {
                        Rectangle()
                        LinearGradient(colors: [.white, (entry.contentHeight ?? 0) > viewport + 1 ? .clear : .white],
                                       startPoint: .top, endPoint: .bottom)
                            .frame(height: 16)
                    }
                }
                .padding(.horizontal, NotchLayout.contentInset)
            }
        }
    }
}
