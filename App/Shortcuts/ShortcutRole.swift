import PerryCore

enum ShortcutRole: String, CaseIterable, Identifiable {
    case talk
    case type
    case dictate
    case wake

    var id: String { rawValue }

    var title: String {
        switch self {
        case .talk: "Talk to Perry"
        case .type: "Type to Perry"
        case .dictate: "Dictate anywhere"
        case .wake: "Open Perry"
        }
    }

    var ownerName: String {
        switch self {
        case .talk: "Talk to Perry"
        case .type: "Type to Perry"
        case .dictate: "Dictate anywhere"
        case .wake: "Open Perry"
        }
    }

    var defaultGesture: Gesture {
        switch self {
        case .talk: .defaultTalk
        case .type: .defaultType
        case .dictate: .defaultDictate
        case .wake: .defaultWake
        }
    }

    var saved: Gesture {
        get {
            switch self {
            case .talk: PerryPreferences.talkGesture
            case .type: PerryPreferences.typeGesture
            case .dictate: PerryPreferences.dictateGesture
            case .wake: PerryPreferences.wakeGesture
            }
        }
        nonmutating set {
            switch self {
            case .talk: PerryPreferences.talkGesture = newValue
            case .type: PerryPreferences.typeGesture = newValue
            case .dictate: PerryPreferences.dictateGesture = newValue
            case .wake: PerryPreferences.wakeGesture = newValue
            }
        }
    }

    static var current: [ShortcutRole: Gesture] {
        Dictionary(uniqueKeysWithValues: allCases.map { ($0, $0.saved) })
    }

    func owners(gestures: [ShortcutRole: Gesture]) -> [ShortcutCapture.Owner] {
        Self.allCases.filter { $0 != self }.compactMap { other in
            gestures[other].map { .init(gesture: $0, name: other.ownerName) }
        }
    }

    func capture(gestures: [ShortcutRole: Gesture], hotkeys: [SymbolicHotkey]) -> ShortcutCapture {
        var capture = ShortcutCapture(saved: gestures[self] ?? defaultGesture, defaultGesture: defaultGesture)
        switch self {
        case .talk:
            capture.allowsChords = false
        case .type:
            capture.allowsChords = false
            capture.modifierKind = .doubleTap
        case .dictate:
            break
        case .wake:
            capture.modifierKind = .unsupported
        }
        capture.perryOwners = owners(gestures: gestures)
        capture.systemHotkeys = hotkeys
        return capture
    }
}
