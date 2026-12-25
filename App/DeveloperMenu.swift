#if DEBUG
import AppKit
import SwiftUI

@MainActor
struct DeveloperMenu {
    private final class ActionItem: NSMenuItem {
        private let handler: () -> Void

        init(_ title: String, key: String = "", handler: @escaping () -> Void) {
            self.handler = handler
            super.init(title: title, action: #selector(fire), keyEquivalent: key)
            target = self
        }

        required init(coder: NSCoder) { fatalError() }

        @objc private func fire() { handler() }
    }

    weak var host: AppController?

    func make() -> NSMenu {
        let developerMenu = NSMenu()
        developerMenu.addItem(ActionItem("Brain smoke test") { [weak host] in
            host?.subsystems.brain.smokeTest { status in host?.sessionStatus = status }
        })
        let drills = NSMenuItem(title: "Failure drills", action: nil, keyEquivalent: "")
        let drillMenu = NSMenu()
        for drill in FailureDrill.allCases {
            drillMenu.addItem(ActionItem(drill.title) { [weak host] in host?.runFailureDrill(drill) })
        }
        drills.submenu = drillMenu
        developerMenu.addItem(drills)
        let fixtures = NSMenuItem(title: "State fixtures", action: nil, keyEquivalent: "")
        let fixtureMenu = NSMenu()
        for fixture in DebugStateFixture.allCases {
            fixtureMenu.addItem(ActionItem(fixture.title) { [weak host] in host?.applyDebugStateFixture(fixture) })
        }
        fixtures.submenu = fixtureMenu
        developerMenu.addItem(fixtures)
        return developerMenu
    }
}

private final class FirstClickPopUpButton: NSPopUpButton {
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
}

struct DeveloperMenuButton: NSViewRepresentable {
    let controller: AppController

    func makeNSView(context: Context) -> NSPopUpButton {
        let button = FirstClickPopUpButton(frame: .zero, pullsDown: true)
        button.bezelStyle = .inline
        button.isBordered = false
        button.imagePosition = .imageOnly
        (button.cell as? NSPopUpButtonCell)?.arrowPosition = .noArrow
        button.contentTintColor = PerryTheme.Colors.iconNS
        button.menu = Self.menu(for: controller)
        button.setAccessibilityLabel("Developer menu")
        return button
    }

    func updateNSView(_ nsView: NSPopUpButton, context: Context) {
        nsView.menu = Self.menu(for: controller)
    }

    private static func menu(for controller: AppController) -> NSMenu {
        let menu = DeveloperMenu(host: controller).make()
        let face = NSMenuItem(title: "", action: nil, keyEquivalent: "")
        face.image = NSImage(systemSymbolName: "ellipsis", accessibilityDescription: "More")?
            .withSymbolConfiguration(.init(pointSize: 13, weight: .medium))
        menu.insertItem(face, at: 0)
        return menu
    }
}
#endif
