import AppKit
import PerryBrain
import PerryCore

/// Uses one window without bringing it forward, so the user can go on working in front of it. Everything is aimed at a control of the
/// last reading or at a place in the window, and nothing is sent once that reading no longer holds.
struct WindowHands: Sendable {
    let target: ScreenWindowTarget
    let controls: [String: WindowReader.Control]
    var requiredFocus: CursorText.Focus?

    private static let landing: Duration = .milliseconds(400)
    private static let editable: Set<String> = [kAXTextFieldRole, kAXTextAreaRole, kAXComboBoxRole]

    private struct Place {
        var element: AXUIElement?
        let point: CGPoint
    }

    @concurrent func perform(_ action: ComputerAction) async throws {
        try Task.checkCancellation()
        let now = try WindowReader.resolve(target.hint)
        guard now.isAt(target) else {
            PerfMark.mark("hands.window_moved")
            throw ScreenError.staleTarget
        }
        switch action {
        case .click(let target): try await press(place(target))
        case .rightClick(let target): try await press(place(target), button: .right)
        case .doubleClick(let target): try await press(place(target), clicks: 2)
        case .type(let text, let target): try await type(text, into: target.map(place))
        case .setValue(let value, let target): try await set(value, in: place(target))
        case .scroll(let direction, let lines, let target):
            let place = try target.map(place) ?? Place(point: CGPoint(x: self.target.frame.midX, y: self.target.frame.midY))
            try await post(at: place.point, wheel: .init(direction: direction, lines: min(max(lines, 1), 100)))
        case .press(let keys, let target):
            if let target { try focus(place(target)) }
            guard isInFront else { throw ScreenError.windowNotInFront }
            guard let press = Keys.parse(keys), Keys.send(press, to: self.target.processID) else { throw ScreenError.unsupportedAction }
        case .drag(let start, let end):
            guard await Drag.send(from: onScreen(start), to: onScreen(end), in: self.target, held: [], didPress: {}) else { throw ScreenError.unsupportedAction }
        }
    }

    // MARK: Aiming

    private var isInFront: Bool {
        NSWorkspace.shared.frontmostApplication?.processIdentifier == target.processID && VerifiedAXSession.isFrontWindow(pid: target.processID, windowID: target.windowID)
    }

    private func onScreen(_ point: CGPoint) -> CGPoint { CGPoint(x: target.x + point.x, y: target.y + point.y) }

    private func place(_ aim: ComputerAction.Target) throws -> Place {
        switch aim {
        case .point(let point):
            guard (0..<target.width).contains(point.x), (0..<target.height).contains(point.y) else { throw ScreenError.targetNotFound }
            return Place(point: onScreen(point))
        case .element(let id):
            guard let control = controls[id] else { throw ScreenError.targetNotFound }
            return try place(control)
        case .label(let label):
            let named = controls.values.filter { $0.label != nil }
            let exact = named.filter { $0.label?.caseInsensitiveCompare(label) == .orderedSame }
            // A button and the words on it often share a name.
            let usable = exact.filter { AXQuery.string($0.element, kAXRoleAttribute) != kAXStaticTextRole }
            let found = usable.count == 1 ? usable : !exact.isEmpty ? exact : named.filter { $0.label?.localizedCaseInsensitiveContains(label) == true }
            guard found.count == 1 else { throw ScreenError.targetNotFound }
            return try place(found[0])
        }
    }

    private func place(_ control: WindowReader.Control) throws -> Place {
        guard let frame = AXQuery.frame(of: control.element) else { throw ScreenError.staleTarget }
        return Place(element: control.element, point: CGPoint(x: frame.midX, y: frame.midY))
    }

    // MARK: Acting

    private func press(_ place: Place, clicks: Int = 1, button: CGMouseButton = .left) async throws {
        if let element = place.element {
            if clicks == 1, button == .left, Self.editable.contains(AXQuery.string(element, kAXRoleAttribute) ?? ""), setsFocus(element) { return }
            if PanelItem(element).press(clicks: clicks, button: button) { return }
        }
        try await post(at: place.point, clicks: clicks, button: button)
    }

    private func post(at point: CGPoint, clicks: Int = 1, button: CGMouseButton = .left, wheel: WindowEyes.Wheel? = nil) async throws {
        await VerifiedAXSession.userLetsGo()
        guard target.isOnScreen, target.frame.contains(point), !VerifiedAXSession.userIsPressing,
              let events = VerifiedAXSession.clickEvents(at: point, in: target, window: target.frame, hoverFirst: true, clicks: clicks, button: button, wheel: wheel) else {
            throw ScreenError.unsupportedAction
        }
        for event in events {
            event.sendInput(to: target.processID)
            // Never left held down, even if the task is cancelled here.
            try? await Task.sleep(for: .milliseconds(8))
        }
    }

    private func setsFocus(_ element: AXUIElement) -> Bool {
        InputDispatch.set(element, kAXFocusedAttribute as CFString, kCFBooleanTrue) == .success
    }

    private func focus(_ place: Place) throws {
        guard let element = place.element, setsFocus(element) else { throw ScreenError.unsupportedAction }
    }

    private func type(_ text: String, into place: Place?) async throws {
        guard !text.isEmpty else { throw ScreenError.unsupportedAction }
        if let place { try focus(place) }
        if let requiredFocus {
            guard target.windowID == requiredFocus.windowID, target.processID == requiredFocus.pid,
                  isInFront, requiredFocus.stillMatches() else { throw ScreenError.targetMismatch }
        }
        if isInFront, try await NativeDocumentInput.insert(text, into: target, focus: requiredFocus) { return }
        let app = AXUIElementCreateApplication(target.processID)
        guard let field = place?.element ?? AXQuery.element(app, kAXFocusedUIElementAttribute), AXQuery.windowID(field) == target.windowID else { throw ScreenError.targetNotFound }
        try allowsWriting(in: field)
        guard let before = AXQuery.words(field),
              let selection = AXQuery.raw(field, kAXSelectedTextRangeAttribute).flatMap(NativeInputPlan.range),
              let range = Range(selection, in: before), NSRange(range, in: before) == selection else { throw ScreenError.unsupportedAction }
        let expected = before.replacingCharacters(in: range, with: text)
        let usesRange = isSettable(field, kAXSelectedTextAttribute)
        try await ToolContext.current?.checkContinuation()
        guard requiredFocus?.stillMatches() != false, AXQuery.windowID(field) == target.windowID,
              AXQuery.words(field)?.utf8.elementsEqual(before.utf8) == true,
              AXQuery.raw(field, kAXSelectedTextRangeAttribute).flatMap(NativeInputPlan.range) == selection else {
            throw ScreenError.targetMismatch
        }
        guard !before.utf8.elementsEqual(expected.utf8) else { return }
        try ToolContext.requireDispatch()
        if usesRange {
            let result = InputDispatch.set(field, kAXSelectedTextAttribute as CFString, text as CFString)
            guard result == .success || result == .cannotComplete else { throw NativeDocumentInput.Unconfirmed() }
        } else if isInFront {
            guard let focused = AXQuery.element(app, kAXFocusedUIElementAttribute), CFEqual(focused, field),
                  try await Keys.type(text, to: target.processID, bundleID: target.bundleID, isAimed: true, isInField: true) else {
                throw ScreenError.unsupportedAction
            }
        } else {
            guard requiredFocus == nil else { throw ScreenError.targetMismatch }
            try await write(expected, in: field)
            return
        }
        guard await holds(field, { NativeInputPlan.matches($0, expected) }), AXQuery.windowID(field) == target.windowID else {
            throw NativeDocumentInput.Unconfirmed()
        }
    }

    private func set(_ value: String, in place: Place) async throws {
        guard let element = place.element else { throw ScreenError.unsupportedAction }
        switch AXQuery.string(element, kAXRoleAttribute) {
        case kAXCheckBoxRole, kAXRadioButtonRole:
            let isOn = (AXQuery.raw(element, kAXValueAttribute) as? NSNumber)?.boolValue ?? false
            if ["1", "on", "true", "yes", "checked"].contains(value.lowercased()) != isOn { try await press(place) }
        case kAXPopUpButtonRole:
            try await choose(value, from: element)
        case kAXSliderRole, kAXIncrementorRole:
            guard let number = Double(value), InputDispatch.set(element, kAXValueAttribute as CFString, number as CFNumber) == .success else { throw ScreenError.unsupportedAction }
        default:
            try allowsWriting(in: element)
            try await write(value, in: element)
        }
    }

    /// A name that Finder shows takes a new value and keeps its old name on disk.
    private func allowsWriting(in field: AXUIElement) throws {
        guard !AXQuery.isSecure(role: AXQuery.string(field, kAXRoleAttribute), subrole: AXQuery.string(field, kAXSubroleAttribute)) else { throw NativeDocumentInput.secureFieldNeedsTheUser }
        guard target.bundleID != "com.apple.finder" || isInFront else { throw ScreenError.windowNotInFront }
    }

    private func write(_ text: String, in field: AXUIElement) async throws {
        // A field on a web page takes words only once it has the focus, and otherwise says that it did.
        _ = setsFocus(field)
        guard isSettable(field, kAXValueAttribute), InputDispatch.set(field, kAXValueAttribute as CFString, text as CFString) == .success else {
            throw isInFront ? ScreenError.unsupportedAction : .windowNotInFront
        }
        guard await holds(field, { $0 == text }) else { throw NativeDocumentInput.Unconfirmed() }
    }

    private func choose(_ title: String, from button: AXUIElement) async throws {
        InputDispatch.perform(button, kAXPressAction as CFString)
        let deadline = ContinuousClock.now + Self.landing
        repeat {
            for menu in AXQuery.elements(button, kAXChildrenAttribute) where AXQuery.string(menu, kAXRoleAttribute) == kAXMenuRole {
                let items = AXQuery.elements(menu, kAXChildrenAttribute)
                guard !items.isEmpty else { continue }
                guard let item = items.first(where: { AXQuery.string($0, kAXTitleAttribute)?.caseInsensitiveCompare(title) == .orderedSame }) else {
                    InputDispatch.perform(menu, kAXCancelAction as CFString)
                    throw ScreenError.targetNotFound
                }
                InputDispatch.perform(item, kAXPressAction as CFString)
                return
            }
            try? await Task.sleep(for: .milliseconds(15))
        } while ContinuousClock.now < deadline
        throw ScreenError.unsupportedAction
    }

    private func isSettable(_ element: AXUIElement, _ attribute: String) -> Bool {
        var answer = DarwinBoolean(false)
        return AXUIElementIsAttributeSettable(element, attribute as CFString, &answer) == .success && answer.boolValue
    }

    private func holds(_ field: AXUIElement, _ isRight: (String) -> Bool) async -> Bool {
        let deadline = ContinuousClock.now + Self.landing
        repeat {
            if let value = AXQuery.string(field, kAXValueAttribute), isRight(value) { return true }
            try? await Task.sleep(for: .milliseconds(10))
        } while ContinuousClock.now < deadline && !Task.isCancelled
        return false
    }
}
