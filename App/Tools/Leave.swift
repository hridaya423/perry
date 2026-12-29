import AppKit
import os
import PerryBrain
import PerryCore
import PerryGuide

/// What Perry does only when the user asked for it, and otherwise asks them about first: sending, paying, removing, signing out,
/// typing into a terminal, and looking at a private window. Nothing here ever ends a task by itself.
enum Leave {
    enum Matter: String, Sendable { case send, pay, remove, goOut }

    private static let goOutName = #/^(?:sign out|log ?out|log off|shut down|restart(?:…|\.\.\.| now| computer| mac)|deactivate|revoke)\b/#.ignoresCase()
    private static let sendBackName = #/^send (?:to )?(?:back|backward|behind)/#
    private static let sendName = #/^(?:send|post|submit|publish|tweet|reply all)\b/#
    private static let payName = #/^(?:pay|buy|purchase|place (?:your |my )?(?:order|bid)|order now|(?:complete|confirm|submit) (?:your |my )?(?:order|purchase|payment|booking)|subscribe|donate|transfer|withdraw|book now|reserve|rent)\b/#
    private static let removeName = #/^(?:delete|erase|empty (?:trash|bin)|move .*(?:trash|bin|wastebasket)$|uninstall|wipe|factory reset|reset all|don't save|discard|revert|clear (?:history|all|browsing)|remove)\b/#
    private static let notSending = #/\b(?:don't|do not|without|never|not|before)\s+(?:\w+\s+){0,2}?(?:send|post|submit|publish|tweet|shar|reply)/#
    private static let notPaying = #/\b(?:don't|do not|without|never|not|before)\s+(?:\w+\s+){0,2}?(?:pay|buy|purchas|order|book|check ?out|subscri|donat|transfer|plac)/#
    private static let notRemoving = #/\b(?:don't|do not|without|never|not)\s+(?:\w+\s+){0,2}?(?:delet|remov|eras|los|clear|empty|discard)/#
    private static let notGoingOut = #/\b(?:don't|do not|without|never|not)\s+(?:\w+\s+){0,2}?(?:sign|log|shut|restart|quit)/#
    private static let courtesyPrefix = #/^(?:please|can you|could you|would you|go and|perry|hey perry)\s+/#
    private static let messageStart = #/^(?:message|text|email|e-mail|mail|dm|ping|invite|rsvp|apply)\b/#
    private static let sendAsked = #/\b(?:send|reply|respond|forward|post|share|submit|publish|tweet)\b|\btell (?!me\b|us\b)|\blet (?!me\b|us\b)\w+(?: \w+)? know\b/#
    private static let payAsked = #/\b(?:pay|buy|purchase|book|reserve|rent|subscribe|donate|transfer|withdraw|check ?out|top up|order (?:me|a|an|some|the|my|more|another|it|this|that|\d+|one|two|three)|place (?:an?|the|my) order)\b/#
    private static let removeAsked = #/\b(?:bin|trash|throw|lose|drop|kill|nuke|axe|toss|strip|prune|keep only|only keep|just keep|don't (?:want|need)|uninstall|tidy|clean|close|quit|discard|reset|unsubscribe|forget|don't save|without saving|ditch|scrap|chuck|kick|cull|get rid|(?:get|take|pull|kick) (?:\S+ ){1,6}(?:out|off))\b/#
    private static let goOutAsked = #/\b(?:sign|log) ?(?:me |\w+ )?(?:out|off)\b|\b(?:shut|restart|reboot|power|deactivate|revoke|disconnect)\b|\bturn (?:\w+ ){0,3}?off\b|\bswitch (?:account|user)/#
    private static let undoTitle = #/(?i)remove (?:from ([^:]+): )?(.+)/#
    private static let undoDone = #/\b(?:save|add|like|pin|star|bookmark)(?: to)? (.+)/#
    private static let pointsHerePattern = #/(?i)\b(?:this|here|these|page|screen|window|tab|form|check ?out|payments?|billing|bank\w*|(?:sign|log)(?:ing)?(?: me)? in|passwords?|pay|buy|purchase|book|subscribe)\b|^(?:please )?(?:click|press|tap|type|fill|scroll|read|choose|select|what)\b/#
    fileprivate static let terminalPattern = #/(?i)\b(?:terminal|command|shell|console|scripts?|git|npm|brew|ssh|iterm2?|warp|ghostty|python|run)\b/#

    // MARK: What a name does

    /// Nil for a name that does none of these, and for one that only opens a dialog, which has a button of its own.
    static func matter(of title: String) -> Matter? {
        let name = PreparedText.key(title.replacing("’", with: "'"))
        guard name.count <= 60 else { return nil }
        if name.firstMatch(of: goOutName) != nil { return .goOut }
        guard !name.hasSuffix("…"), !name.hasSuffix("...") else { return nil }
        if name.firstMatch(of: sendBackName) != nil { return nil }
        if name.firstMatch(of: sendName) != nil { return .send }
        if name.firstMatch(of: payName) != nil { return .pay }
        if name.firstMatch(of: removeName) != nil { return .remove }
        return nil
    }

    // MARK: What the user asked for

    private static let goAhead = #/^(?:yes|yeah|yep|ok|okay|sure|do it|go ahead|go for it|please do|confirm|approved?)\b.{0,40}$/#.ignoresCase()

    static func wasAsked(_ matter: Matter, title: String, request: String) -> Bool {
        let request = request.replacing("’", with: "'").lowercased()
        if request.trimmingCharacters(in: .whitespacesAndNewlines).wholeMatch(of: goAhead) != nil { return true }
        let isLeft = switch matter {
        case .send: request.firstMatch(of: notSending) != nil
        case .pay: request.firstMatch(of: notPaying) != nil
        case .remove: request.firstMatch(of: notRemoving) != nil
        case .goOut: request.firstMatch(of: notGoingOut) != nil
        }
        guard !isLeft else { return false }
        let first = MenuCommand.words(title).first, starts = Errand.parts(of: request).map { $0.replacing(courtesyPrefix, with: "") }
        if let first, starts.contains(where: { MenuCommand.words($0).first == first }) { return true }
        switch matter {
        case .send:
            if starts.contains(where: { $0.firstMatch(of: messageStart) != nil }) { return true }
            return request.firstMatch(of: sendAsked) != nil
        case .pay:
            return request.firstMatch(of: payAsked) != nil
        case .remove:
            return Errand.asksToChangeText(request) || request.firstMatch(of: removeAsked) != nil
        case .goOut:
            return request.firstMatch(of: goOutAsked) != nil
        }
    }

    /// "Remove from Liked Songs: Harbour" after Perry itself pressed "Save to Liked Songs: Harbour" by mistake.
    static func undoes(_ title: String, done: [String]) -> Bool {
        guard let thing = title.wholeMatch(of: undoTitle).map({ PreparedText.key("\($0.1.map { "\($0): " } ?? "")\($0.2)") }) else { return false }
        return done.contains { $0.hasPrefix("Clicked ") && PreparedText.key($0).firstMatch(of: undoDone).map { $0.1.hasPrefix(thing) } == true }
    }

    /// The user means the window they are in, so there is no need to ask whether Perry may look at it.
    static func pointsHere(_ request: String) -> Bool {
        request.firstMatch(of: pointsHerePattern) != nil
    }

    // MARK: Asking

    private struct Question: Hashable { let run: UUID, about: String }
    private struct State {
        var answers: [Question: (isYes: Bool, at: ContinuousClock.Instant)] = [:]
        var asking: Set<Question> = []
        var objected: Set<Question> = []
    }

    private static let state = OSAllocatedUnfairLock(uncheckedState: State())
    /// One yes covers another try at the same press, and not the next message.
    private static let life: Duration = .seconds(30)

    /// `lasts` when one answer holds for the rest of the task.
    static func ask(_ tool: String, _ label: String, detail: String? = nil, lasts: Bool, context: ToolContext) async -> Bool {
        let question = Question(run: context.runID, about: "\(tool) \(PreparedText.key(label))")
        while state.withLock({ !$0.asking.insert(question).inserted }) {
            guard (try? await Task.sleep(for: .milliseconds(50))) != nil else { return false }
        }
        defer { state.withLock { _ = $0.asking.remove(question) } }
        if let known = state.withLock({ $0.answers[question] }), !known.isYes || lasts || known.at.duration(to: .now) < life { return known.isYes }
        guard let approve = context.approve else { return false }
        var arguments: [String: JSONValue] = ["label": .string(label)]
        arguments["detail"] = detail.map { .string($0) }
        let front = NSWorkspace.shared.frontmostApplication?.processIdentifier
        PerfMark.write("leave.asked.\(tool)", runID: context.runID)
        let isYes = await approve(
            ToolCall(id: UUID().uuidString, name: tool, arguments: .object(arguments)),
            ToolSpec(name: tool, description: "", inputSchema: .object([:]), tier: .orange, surfaces: [.agent])
        ) != .denied
        guard !Task.isCancelled else { return false }
        state.withLock { $0.answers[question] = (isYes, .now) }
        // Answering put Perry in front, and the window being worked in has to come back first.
        let deadline = ContinuousClock.now + .milliseconds(1500)
        while !context.unattended, let front, NSWorkspace.shared.frontmostApplication?.processIdentifier != front, ContinuousClock.now < deadline, !Task.isCancelled {
            try? await Task.sleep(for: .milliseconds(20))
        }
        SharedLook.forget()
        return isYes
    }

    /// True the first time. A model that does the step again after hearing why not knows something Perry doesn't.
    static func objects(_ reason: String, runID: UUID) -> Bool { state.withLock { $0.objected.insert(Question(run: runID, about: reason)).inserted } }

    static func forget(_ run: UUID) {
        state.withLock { state in
            state.answers = state.answers.filter { $0.key.run != run }
            state.objected = state.objected.filter { $0.run != run }
        }
        TrustGuard.forget(run)
    }

    /// Whether this window may be looked at. One that isn't private always may, and a password manager never.
    static func mayUse(_ bundleID: String, title: String, name: String? = nil, context: ToolContext? = .current) async -> Bool {
        let trust = TrustGuard(), window = WindowContext(appBundleID: bundleID, title: title)
        guard trust.asksFirst(window) else { return !trust.isWindowBlocked(window) }
        return await letIn(bundleID, name: name, context: context)
    }

    /// The same, once its title is known to be private.
    static func letIn(_ bundleID: String, name: String? = nil, context: ToolContext? = .current) async -> Bool {
        guard let context, !TrustGuard().isAppBlocked(bundleID) else { return false }
        let request = AgentObservationStore.shared.errand(runID: context.runID).request
        let mayLook = if !context.unattended, pointsHere(request) { true } else { await ask("window.look", name ?? QuickPick.appName(bundleID), lasts: true, context: context) }
        if mayLook { TrustGuard.allow(bundleID, for: context.runID) }
        return mayLook
    }
}

extension ToolWorkerContext {
    /// Returns when Perry may press this. Otherwise the user said no, or the model hasn't heard yet that nobody asked for it.
    func leave(toPress title: String, in bundleID: String?, context: ToolContext) async throws {
        guard bundleID != "com.apple.calculator", let matter = Leave.matter(of: title) else { return }
        let errand = observations.errand(runID: context.runID), request = errand.request
        guard !Leave.wasAsked(matter, title: title, request: request), !(matter == .remove && Leave.undoes(title, done: errand.done)) else { return }
        if matter == .remove, !request.isEmpty, Leave.objects("press \(PreparedText.key(title))", runID: context.runID) {
            PerfMark.write("leave.objected", runID: context.runID)
            throw NamedStepsTool.Stopped(reason: "“\(title)” takes something away. If the user's own words ask for that, however they put it, do the same step again. If they don't, leave it, and finish the rest.")
        }
        // Off a list, and not gone for good. The model has read their words again and says they mean it.
        if matter == .remove, !request.isEmpty, PreparedText.key(title).hasPrefix("remove ") { return }
        guard await Leave.ask("press.\(matter.rawValue)", title, detail: context.unattended ? request : nil, lasts: false, context: context) else {
            throw NamedStepsTool.Stopped(reason: "the user was asked, and didn't agree to “\(title)”. Leave it, and finish the rest of what they asked.")
        }
        try await context.checkContinuation()
    }

    /// What is typed in a terminal can do anything at all, so the user has to have meant one.
    func leaveToType(_ text: String, in bundleID: String?, context: ToolContext) async throws {
        guard let bundleID, NativeDocumentInput.terminals.contains(bundleID) else { return }
        let request = observations.errand(runID: context.runID).request
        guard request.firstMatch(of: Leave.terminalPattern) == nil else { return }
        guard await Leave.ask("terminal.type", QuickPick.appName(bundleID), detail: String(text.prefix(300)), lasts: true, context: context) else {
            throw NamedStepsTool.Stopped(reason: "the user was asked, and didn't agree to Perry typing in \(QuickPick.appName(bundleID)). Do it another way, or tell them what is left.")
        }
        try await context.checkContinuation()
    }
}
