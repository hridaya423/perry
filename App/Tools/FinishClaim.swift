import Foundation
import PerryBrain

enum FinishClaim {
    /// What the model wants told to the user once its steps are done, or nil when there is nothing short enough to say.
    static func sentence(_ arguments: JSONValue) -> String? {
        guard let say = arguments["say"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines),
              !say.isEmpty, say.utf8.count <= 240 else { return nil }
        return say
    }
}
