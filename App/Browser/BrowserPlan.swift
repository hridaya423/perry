import Foundation
import PerryBrain

/// A requested state, never an unconditional click. The browser resolves each name at the time it is needed.
struct BrowserPlan: Sendable, Equatable {
    private static let blocker = #/(?i)\b(?:except|unless|without|if|all|every|each|instead|neither|nor|not|never|before|after|until|skip|avoid)\b/#
    private static let connector = #/(?i)\b(?:and|then|also|next)\b|,/#
    private static let actionVerb = #/(?i)\b(?:open|show|switch|view|expand|select|choose|filter|check|uncheck|enable|disable|go to|take me|turn on)\b/#
    private static let labelPattern = #/[\p{L}\p{N}][\p{L}\p{N} '&’_-]*/#
    private static let trailingPeriod = #/\.$/#

    enum State: String, Sendable { case open, on, off }
    struct Step: Sendable, Equatable {
        let state: State
        let label: String

        var receipt: String {
            state == .open ? "Opened \(label)." : "\(label) is \(state.rawValue)."
        }
    }

    let steps: [Step]
    var receipt: String { steps.map(\.receipt).joined(separator: " ") }

    static func eligible(_ goal: String, target: ScreenTargetHint) -> Bool {
        guard QuickPick.languageSupported, PerryPreferences.browserIsConnected,
              target.bundleID.map(ChromeEndpoint.isBrowser) == true, target.windowID != nil,
              target.processID != nil, target.windowTitle?.isEmpty == false,
              goal.utf8.count <= OnePlan.maxGoalBytes, !goal.contains(where: \.isNewline),
              OnePlan.firstApp(goal) == nil, !SpokenSteps.takesBack(goal), !SpokenSteps(goal).endsInAQuestion, !SpokenSteps(goal).pointsAtSomething,
              !PreparedText.isSensitive(goal), !PreparedText.isSecret(goal),
              goal.firstMatch(of: blocker) == nil,
              goal.firstMatch(of: connector) != nil else { return false }
        return goal.firstMatch(of: actionVerb) != nil
    }

    init?(_ reply: String, goal: String) {
        var lines = reply.split(whereSeparator: \.isNewline)
        // Codex can emit the complete answer twice. Never replay a prefix or an individual action.
        if lines.count >= 4, lines.count.isMultiple(of: 2), lines.prefix(lines.count / 2).elementsEqual(lines.suffix(lines.count / 2)) {
            lines.removeLast(lines.count / 2)
        }
        guard (2...8).contains(lines.count) else { return nil }
        var steps = [Step]()
        let words = " " + Self.words(goal) + " "
        for line in lines {
            let pair = line.split(separator: " ", maxSplits: 1)
            guard pair.count == 2, let state = State(rawValue: pair[0].lowercased()) else { return nil }
            let label = String(pair[1])
            guard label.utf8.count <= 80, label.wholeMatch(of: Self.labelPattern) != nil,
                  !SpokenSteps.isConsequential(label), !PreparedText.isSecret(label),
                  words.contains(" " + Self.words(label) + " "),
                  !steps.contains(where: { Self.words($0.label) == Self.words(label) }) else { return nil }
            if state != .open {
                let commands = state == .on ? ["enable", "turn on", "check"] : ["disable", "uncheck"]
                let name = Self.words(label)
                guard commands.contains(where: { words.contains(" " + $0 + " " + name + " ") || words.contains(" " + $0 + " the " + name + " ") }) else { return nil }
            }
            steps.append(Step(state: state, label: label))
        }
        guard Errand.missing(from: goal, done: steps.map(\.receipt), say: nil) == nil else { return nil }
        self.steps = steps
    }

    private static func words(_ value: String) -> String {
        value.lowercased().split { !$0.isLetter && !$0.isNumber }.joined(separator: " ")
    }

    private struct Question: Equatable, Sendable {
        let goal: String
        let target: ScreenTargetHint
        let provider: ProviderID
        let model: String?
    }

    private static let early = EarlyAnswers<Question, BrowserPlan?>()

    static func forget() { early.forget() }

    static func request(_ goal: String = "") -> ModelRequest {
        ModelRequest(system: """
            You are a parser. Produce exactly one final answer. No progress messages, explanation or tool calls.
            Translate the entire request into desired states across pages of the same site. Return one line per state, in dependency order.
            open LABEL means follow a named link, reveal a tab or expand a section. on LABEL or off LABEL means set a named filter or toggle.
            These are instructions for another executor. You need no access to the page. Copy each LABEL exactly from the request, without articles or control kinds. Never infer a label or invent a step.
            If any part requires another site, a side effect beyond these states, a condition, a question, or an unclear target, return just no.
            """, messages: [.user([.text(goal)])], tier: .fast, maxOutputTokens: 192, minimalReasoning: true)
    }

    static func resolve(_ goal: String, target: ScreenTargetHint, provider: any ModelProvider, rehearsing: Bool) async -> BrowserPlan? {
        guard !Task.isCancelled else { return nil }
        let words = goal.trimmingCharacters(in: .whitespaces).replacing(trailingPeriod, with: "")
        let question = Question(goal: words, target: target, provider: provider.id,
                                model: provider.id == .codex ? PerryPreferences.chatGPTModel : nil)
        if !rehearsing, OnePlan.plansAheadOnly(provider) {
            return await early.answer(to: question, onlyIfReady: true) ?? nil
        }
        if !rehearsing, let answer = await early.answer(to: question) {
            PerfMark.mark("browser.plan.reused")
            return answer
        }
        let ask: @Sendable () async -> BrowserPlan? = {
            guard !Task.isCancelled else { return nil }
            PerfMark.mark("browser.plan.ask")
            guard let reply = await QuickPick.reply(provider, request(goal), limit: OnePlan.limit, maxBytes: 1600, requireEnd: true), !Task.isCancelled else { return nil }
            return BrowserPlan(reply, goal: goal)
        }
        if !rehearsing { return await ask() }
        await early.ask(question, ask)
        return await early.answer(to: question) ?? nil
    }
}
