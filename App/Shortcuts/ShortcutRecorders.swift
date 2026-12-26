import PerryCore
import SwiftUI

struct ShortcutRecorders: View {
    let controller: AppController
    @State private var hotkeys: [SymbolicHotkey] = []
    @State private var captures = Dictionary(uniqueKeysWithValues: ShortcutRole.allCases.map {
        ($0, $0.capture(gestures: ShortcutRole.current, hotkeys: []))
    })
    @State private var error: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(ShortcutRole.allCases) { role in
                if role != ShortcutRole.allCases.first { SettingsDivider() }
                ShortcutRecorder(title: role.title, capture: binding(for: role), onSave: { save(role, $0) })
                    .settingsRowPadding()
            }
        }
        .onAppear {
            hotkeys = SymbolicHotkeys.load()
            refreshConflicts()
        }
        .settingsErrorDialog($error)
    }

    private func binding(for role: ShortcutRole) -> Binding<ShortcutCapture> {
        Binding(
            get: { captures[role] ?? role.capture(gestures: ShortcutRole.current, hotkeys: hotkeys) },
            set: { captures[role] = $0 }
        )
    }

    private func save(_ role: ShortcutRole, _ gesture: Gesture) {
        switch role {
        case .wake:
            do {
                try controller.updateWakeShortcut(gesture)
            } catch {
                captures[.wake] = ShortcutRole.wake.capture(gestures: ShortcutRole.current, hotkeys: hotkeys)
                self.error = error.localizedDescription
            }
        case .dictate:
            role.saved = gesture
            controller.subsystems.voice.updatePushToTalkGesture(gesture)
        case .talk, .type:
            role.saved = gesture
        }
        refreshConflicts()
    }

    private func refreshConflicts() {
        let gestures = ShortcutRole.current
        for role in ShortcutRole.allCases {
            captures[role]?.perryOwners = role.owners(gestures: gestures)
            captures[role]?.systemHotkeys = hotkeys
        }
    }
}
