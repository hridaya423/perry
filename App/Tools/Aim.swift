import CoreGraphics
import Foundation
import PerryBrain

/// Some models know what to click but, with tools attached, no longer where in the picture it is. Those are asked where it is on
/// its own, with nothing but the picture, unless the Mac can read the place there itself.
struct Aim: Sendable {
    static let limit: Duration = .milliseconds(1800)
    private static let coordinate = #/(\d{1,4})(?:\.\d+)?\s*,\s*(\d{1,4})(?:\.\d+)?/#

    let provider: any ModelProvider

    init?(_ provider: any ModelProvider) {
        guard provider.capabilities.isSuperset(of: [.losesAimWithTools, .vision]) else { return nil }
        self.provider = provider
    }

    /// From 0 to 1000 across and down.
    func place(of thing: String, for request: String, in picture: Data) async -> CGPoint? {
        let started = ContinuousClock.now
        let reply = await QuickPick.reply(provider, ModelRequest(
            messages: [.user([.image(data: picture, mimeType: "image/jpeg"), .text(Self.question(thing, for: request))])], tier: .fast, maxOutputTokens: 40, minimalReasoning: true
        ), limit: Self.limit)
        let place = reply.flatMap(Self.place)
        PerfMark.write(place == nil ? "aim.failed" : "aim.\(Int(started.duration(to: .now) / .milliseconds(1)))ms", runID: nil)
        return place
    }

    static func question(_ thing: String, for request: String) -> String {
        """
        The user asked: \(request.prefix(400)). Click this: \(thing). Reply with only: click x,y, where x,y is the middle of it, \
        from 0 to 1000 across and down the picture. If it is not in the picture, reply only: none.
        """
    }

    static func place(_ reply: String) -> CGPoint? {
        guard let match = reply.firstMatch(of: coordinate), let x = Double(match.1), let y = Double(match.2), x <= 1000, y <= 1000 else { return nil }
        return CGPoint(x: x, y: y)
    }
}
