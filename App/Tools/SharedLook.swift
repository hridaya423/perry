import Foundation

/// One read of the front window, shared by everything that asks about it in the moment after the user stops talking.
/// Pressing checks the control again, so a slightly old read can only cost time.
enum SharedLook {
    private struct Taken: Sendable {
        let view: VerifiedAXSession.QuickView
        let at: ContinuousClock.Instant
    }

    private static let last = EarlyAnswers<ScreenTargetHint, Taken>()
    private static let life: Duration = .milliseconds(250)

    static func take(_ hint: ScreenTargetHint) async {
        last.forget()
        await last.ask(hint) { Taken(view: await VerifiedAXSession.open(hint, runID: UUID(), budget: QuickPick.readLimit, mayClick: true), at: .now) }
    }

    static func open(_ hint: ScreenTargetHint, runID: UUID) async -> VerifiedAXSession.QuickView {
        if let taken = await last.answer(to: hint), taken.at.duration(to: .now) < life {
            PerfMark.write("quick.shared", runID: runID)
            return taken.view
        }
        return await VerifiedAXSession.open(hint, runID: runID, budget: QuickPick.readLimit, mayClick: true)
    }

    /// A press changes the page.
    static func forget() {
        last.forget()
        MenuCommand.forget()
    }
}
