import PerryBrain
import PerryOverlay
import SwiftUI

struct ChatsView: View {
    @ObservedObject var model: HomeModel
    @State private var highlighted: UUID?
    @FocusState private var searching: Bool

    private var hasQuery: Bool { !model.search.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }

    var body: some View {
        let threads = model.filteredThreads
        VStack(spacing: 0) {
            search(threads)
                .padding(.horizontal, 20)
                .padding(.vertical, 12)
                .countsTowardPageHeight()
            if threads.isEmpty, hasQuery || model.perrys.isEmpty {
                WorkspaceEmptyState(face: hasQuery ? .focused : .asleep, title: hasQuery ? "No matches" : "No chats yet",
                                    message: hasQuery ? "Try another word." : "Your questions and answers show up here.")
            } else {
                ScrollViewReader { proxy in
                    ScrollView {
                        LazyVStack(alignment: .leading, spacing: 1) {
                            if !hasQuery, !model.perrys.isEmpty {
                                heading("Helpers")
                                ForEach(model.perrys) { helperRow($0) }
                                if !threads.isEmpty { heading("Chats").padding(.top, 10) }
                            }
                            ForEach(threads) { threadRow($0) }
                        }
                        .padding(.horizontal, 12)
                        .padding(.bottom, NotchLayout.bottomInset)
                        .countsTowardPageHeight()
                    }
                    .onChange(of: highlighted) { _, id in
                        if let id { proxy.scrollTo(id) }
                    }
                }
            }
        }
        .task {
            await Task.yield()
            searching = true
        }
        .onChange(of: model.search) { _, _ in highlighted = nil }
        .onDisappear { model.search = "" }
    }

    private func search(_ threads: [PerryThread]) -> some View {
        HStack(spacing: 8) {
            Image(systemName: "magnifyingglass")
                .font(PerryTheme.Icon.rail)
                .foregroundStyle(PerryTheme.Colors.icon)
                .accessibilityHidden(true)
            TextField("Search chats…", text: $model.search)
                .textFieldStyle(.plain)
                .font(PerryTheme.Scale.body)
                .focused($searching)
                .onSubmit {
                    if let thread = threads.first(where: { $0.id == highlighted }) ?? threads.first { open(thread) }
                }
                .onKeyPress(keys: [.upArrow, .downArrow]) { key in
                    guard !threads.isEmpty else { return .ignored }
                    let down = key.key == .downArrow
                    let index = threads.firstIndex { $0.id == highlighted } ?? (down ? -1 : threads.count)
                    highlighted = threads[min(max(index + (down ? 1 : -1), 0), threads.count - 1)].id
                    return .handled
                }
            if !model.search.isEmpty {
                Button("Clear search", systemImage: "xmark.circle.fill") { model.search = "" }
                    .labelStyle(.iconOnly)
                    .keyboardShortcut(.cancelAction)
                    .buttonStyle(.plain)
                    .foregroundStyle(PerryTheme.Colors.textSecondary)
            }
        }
        .padding(.horizontal, 11)
        .padding(.vertical, 8)
        .background(PerryTheme.Colors.surface, in: RoundedRectangle(cornerRadius: PerryTheme.Radius.control, style: .continuous))
    }

    private func heading(_ title: String) -> some View {
        Text(title)
            .font(PerryTheme.Scale.section)
            .foregroundStyle(PerryTheme.Colors.textSecondary)
            .padding(.horizontal, 8)
            .padding(.bottom, 3)
            .accessibilityAddTraits(.isHeader)
    }

    private func open(_ thread: PerryThread) { model.sidebarSelection = .thread(thread.id) }

    private func threadRow(_ thread: PerryThread) -> some View {
        let title = thread.title.isEmpty ? "Untitled" : thread.title
        let busy = model.isBusy(thread.id)
        return Button { open(thread) } label: {
            HStack(spacing: 8) {
                Text(title)
                    .font(PerryTheme.Scale.body)
                    .lineLimit(1)
                Spacer(minLength: 12)
                Text(busy ? "Working" : thread.updatedAt.formatted(.relative(presentation: .named)))
                    .font(PerryTheme.Scale.secondary)
                    .foregroundStyle(busy ? PerryTheme.Colors.accent : PerryTheme.Colors.textTertiary)
                    .lineLimit(1)
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 7)
            .background(PerryTheme.Colors.veil(highlighted == thread.id ? 0.1 : 0), in: RoundedRectangle(cornerRadius: PerryTheme.Radius.control, style: .continuous))
            .contentShape(Rectangle())
        }
        .buttonStyle(RailRowStyle(cornerRadius: PerryTheme.Radius.control))
        .help(title)
    }

    private func helperRow(_ perry: Perry) -> some View {
        HStack(spacing: 4) {
            Button { model.onPerrySelected?(perry) } label: {
                HStack(spacing: 10) {
                    PerryCharacterView(pose: PerryCharacterPose(), size: 22)
                    Text(perry.name)
                        .font(PerryTheme.Scale.chip)
                    Text(perry.job)
                        .font(PerryTheme.Scale.secondary)
                        .foregroundStyle(PerryTheme.Colors.textSecondary)
                    Spacer(minLength: 0)
                }
                .lineLimit(1)
                .padding(.horizontal, 8)
                .padding(.vertical, 6)
                .contentShape(Rectangle())
            }
            .buttonStyle(RailRowStyle(cornerRadius: PerryTheme.Radius.control))
            .help(perry.job)
            WindowControlButton(systemImage: "slider.horizontal.3", label: "Edit \(perry.name)", help: "Edit") {
                model.sidebarSelection = .perryEditor(perry.id)
            }
        }
    }
}
