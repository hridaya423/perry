import SwiftUI

@MainActor
final class NotchExpansion: ObservableObject {
    @Published var open = false
    /// Nothing is drawn in a closed notch while the user talks to Perry elsewhere. Drawing it holds up the answer.
    @Published var isResting = false
    @Published var contentShown = false
    @Published var peeking = false
    @Published var onboardingHeight: CGFloat?
    @Published var homeHeight: CGFloat?
    @Published var pageHeight: CGFloat?
    @Published var peekHeight: CGFloat?
    @Published var peekThread: UUID?
}
