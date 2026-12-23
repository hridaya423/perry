import CoreGraphics
import PerryRuntimes

/// Something to do in one window, whether or not it is in front.
enum ComputerAction: Sendable, Equatable {
    typealias Direction = ExecutableAction.ComputerCommand.Direction

    enum Target: Sendable, Equatable {
        /// One of the controls of the last reading.
        case element(String)
        case label(String)
        /// In points from the window's top left corner.
        case point(CGPoint)
    }

    case click(Target)
    case rightClick(Target)
    case doubleClick(Target)
    case type(String, into: Target?)
    case setValue(String, Target)
    case scroll(Direction, lines: Int, Target?)
    /// As in "cmd+shift+s".
    case press(String, Target?)
    case drag(CGPoint, CGPoint)

    init(_ command: ExecutableAction.ComputerCommand) throws {
        switch command {
        case .click(let target): self = .click(Target(target))
        case .rightClick(let target): self = .rightClick(Target(target))
        case .doubleClick(let target): self = .doubleClick(Target(target))
        case .typeText(let text, let target): self = .type(text, into: Target(target))
        case .scroll(let direction, let amount, let unit, let target):
            self = .scroll(direction, lines: unit == .page ? amount * 15 : amount, target.map(Target.init))
        case .pressKey(let key, let modifiers, let target), .hotkey(let key, let modifiers, let target):
            self = .press((modifiers.map(\.rawValue) + [key.lowercased()]).joined(separator: "+"), target.map(Target.init))
        case .drag(.windowPixels(let startX, let startY), .windowPixels(let endX, let endY), _, _):
            self = .drag(CGPoint(x: startX, y: startY), CGPoint(x: endX, y: endY))
        case .drag: throw ScreenError.targetNotFound
        }
    }
}

private extension ComputerAction.Target {
    init(_ selector: ExecutableAction.Selector) {
        self = switch selector {
        case .accessibilityID(let id): .element(id)
        case .windowPixels(let x, let y): .point(CGPoint(x: x, y: y))
        }
    }
}
