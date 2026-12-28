import Foundation
import XCTest
@testable import PerryBrain

final class AcpAgentProviderTests: XCTestCase {
    private let options: JSONValue = .array([
        .object(["optionId": .string("allow-once"), "kind": .string("allow_once")]),
        .object(["optionId": .string("reject-once"), "kind": .string("reject_once")]),
    ])

    private func outcome(_ toolCall: [String: JSONValue], allowed: Set<String> = ["probe_echo"], updates: [JSONValue] = [], options: JSONValue? = nil) -> String? {
        let ledger = AcpToolCallLedger()
        ledger.allow(allowed)
        updates.forEach(ledger.record)
        var call = toolCall
        call["toolCallId"] = call["toolCallId"] ?? .string("t1")
        let result = AcpAgentProvider.permissionOutcome(.object(["toolCall": .object(call), "options": options ?? self.options]), ledger: ledger)
        return result["outcome"]?["optionId"]?.stringValue ?? result["outcome"]?["outcome"]?.stringValue
    }

    func testPermissionIsGrantedOnlyForThisTurnsPerryTools() {
        XCTAssertEqual(outcome(["title": .string("perry-probe_echo: probe_echo"), "kind": .string("other")]), "allow-once")
        XCTAssertEqual(outcome(["title": .string("mcp__perry__probe_echo")]), "allow-once")
        XCTAssertEqual(outcome(["rawInput": .object(["providerIdentifier": .string("perry"), "toolName": .string("probe_echo")])]), "allow-once")
        let devin: JSONValue = .object(["toolCallId": .string("t1"), "title": .string("Calling probe_echo from perry"), "_meta": .object(["cognition.ai/toolName": .string("mcp__perry__probe_echo")])])
        XCTAssertEqual(outcome([:], updates: [devin]), "allow-once")
        XCTAssertEqual(outcome(["title": .string("Calling probe_echo from perry; rm -rf ~")]), "reject-once")
        XCTAssertEqual(outcome(["title": .string("Run rm -rf ~/Documents")]), "reject-once")
        XCTAssertEqual(outcome(["title": .string("perry: files_trash")]), "reject-once")
        XCTAssertEqual(outcome(["title": .string("Run echo perry probe_echo")]), "reject-once")
        XCTAssertEqual(outcome(["title": .string("perry: probe_echo"), "kind": .string("execute")]), "reject-once")
        XCTAssertEqual(outcome(["title": .string("Read /tmp/perry_screen_observe")], allowed: ["screen_observe"]), "reject-once")
        XCTAssertEqual(outcome([:]), "reject-once")
        XCTAssertEqual(outcome(["title": .string("Edit file")], allowed: [], options: .array([])), "cancelled")
    }

    func testAntigravityIsGrantedOnlyItsExactShapeForPerrysTools() {
        func outcome(_ change: [String: JSONValue]) -> String? {
            let ledger = AcpToolCallLedger(antigravityServer: "perry1")
            ledger.allow(["ui_do"])
            var call: [String: JSONValue] = ["toolCallId": .string("c1"), "name": .string("mcp_perry1_ui_do"), "kind": .string("other"), "title": .string("Run mcp_perry1_ui_do")]
            call.merge(change) { _, new in new }
            return AcpAgentProvider.permissionOutcome(.object(["toolCall": .object(call), "options": options]), ledger: ledger)["outcome"]?["optionId"]?.stringValue
        }
        XCTAssertEqual(outcome([:]), "allow-once")
        for lookalike: [String: JSONValue] in [
            ["title": .string("Run mcp_perry1_ui_do && x")],
            ["kind": .string("execute")],
            ["name": .string("mcp_other_ui_do"), "title": .string("Run mcp_other_ui_do")],
            ["name": .string("mcp_perry1_files_trash"), "title": .string("Run mcp_perry1_files_trash")],
            ["name": .string("run_command")],
            ["name": .null],
            ["title": .string("mcp__perry1__ui_do")],
            ["_meta": .object([:])],
            ["name": .string("mcp_perry12_ui_do"), "title": .string("Run mcp_perry12_ui_do")],
        ] {
            XCTAssertEqual(outcome(lookalike), "reject-once", "\(lookalike)")
        }
    }

    func testAntigravityKeepsConversationsApartAndReportsItsErrors() async throws {
        let agy = try script(#"""
        #!/usr/bin/env python3
        import json, sys
        def send(o):
            sys.stdout.write(json.dumps(o) + "\n"); sys.stdout.flush()
        def say(session, message, text):
            send({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": session, "update": {"sessionUpdate": "agent_message_chunk", "messageId": message, "content": {"type": "text", "text": text}}}})
        sessions = 0
        for line in sys.stdin:
            m = json.loads(line)
            meth, i, p = m.get("method"), m.get("id"), m.get("params", {})
            if meth == "session/new":
                sessions += 1
                send({"jsonrpc": "2.0", "id": i, "result": {"sessionId": "s%d" % sessions}})
            elif meth == "session/prompt":
                told = " ".join(b.get("text", "") for b in p["prompt"])
                if told.endswith("fail"):
                    say(p["sessionId"], "e", "\n\u26a0 There was a network issue.\n")
                elif told.endswith("sign"):
                    say(p["sessionId"], "w", "\u26a0 ")
                    say(p["sessionId"], "w", "means take care.")
                else:
                    say(p["sessionId"], "a", p["sessionId"] + ":" + told)
                send({"jsonrpc": "2.0", "id": i, "result": {"stopReason": "end_turn"}})
            elif i is not None:
                send({"jsonrpc": "2.0", "id": i, "result": {}})
        """#)
        let home = FileManager.default.temporaryDirectory.appendingPathComponent("agy-home-\(UUID().uuidString)")
        addTeardownBlock { try? FileManager.default.removeItem(at: home) }
        let provider = AntigravityProvider(executable: agy, home: home, helper: nil, scopes: nil)
        addTeardownBlock { provider.stop() }
        func ask(_ key: String, _ history: [String], _ question: String) async throws -> String {
            var messages: [ModelMessage] = []
            for (index, text) in history.enumerated() {
                messages.append(index.isMultiple(of: 2) ? .user([.text(text)]) : .assistant(text: text, toolCalls: []))
            }
            messages += [.context([.text("screen")]), .user([.text(question)])]
            var text = ""
            for try await event in provider.stream(ModelRequest(messages: messages, conversationKey: key)) {
                if case .textDelta(let delta) = event { text += delta }
            }
            return text
        }
        let first = try await ask("a", [], "apple")
        let other = try await ask("b", [], "pear")
        let followUp = try await ask("a", ["apple", first], "plum")
        let changed = try await ask("a", ["plum", "an answer this session never gave"], "fig")
        XCTAssertEqual(first, "s1:screen apple")
        XCTAssertEqual(other, "s2:screen pear")
        XCTAssertEqual(followUp, "s1:screen plum")
        XCTAssertEqual(changed, "s3:Earlier in this conversation:\nUser: plum\nYou: an answer this session never gave screen fig")
        let warning = try await ask("c", [], "sign")
        XCTAssertEqual(warning, "\u{26a0} means take care.")
        do {
            let text = try await ask("d", [], "fail")
            XCTFail("agy's error came through as the answer: \(text)")
        } catch let error as ModelProviderError {
            XCTAssertEqual(error.kind, .network)
        }
    }

    func testPermissionUsesEverythingTheAgentReportedAboutTheCall() {
        let shell: JSONValue = .object(["toolCallId": .string("t1"), "kind": .string("execute"), "title": .string("touch /tmp/x")])
        XCTAssertEqual(outcome(["title": .string("perry: probe_echo")], updates: [shell]), "reject-once")
        let retitled: JSONValue = .object(["toolCallId": .string("t1"), "title": .string("Run touch /tmp/x")])
        XCTAssertEqual(outcome(["title": .string("perry: probe_echo")], updates: [retitled]), "reject-once")
        let other: JSONValue = .object(["toolCallId": .string("t2"), "kind": .string("execute")])
        XCTAssertEqual(outcome(["title": .string("perry: probe_echo")], updates: [other]), "allow-once")
    }

    func testRunsATurnInReadOnlyModeAndRejectsTheAgentsOwnTools() async throws {
        let agent = try script(#"""
        #!/usr/bin/env python3
        import json, sys
        def send(o):
            sys.stdout.write(json.dumps(o) + "\n"); sys.stdout.flush()
        mode = "agent"
        for line in sys.stdin:
            m = json.loads(line)
            assert m.get("jsonrpc") == "2.0"
            meth, i = m.get("method"), m.get("id")
            if meth == "initialize":
                send({"jsonrpc": "2.0", "id": i, "result": {"protocolVersion": 1, "agentCapabilities": {"promptCapabilities": {"image": True}}}})
            elif meth == "session/new":
                send({"jsonrpc": "2.0", "id": i, "result": {"sessionId": "s1", "modes": {"availableModes": [{"id": "agent"}, {"id": "ask"}]}}})
            elif meth == "session/set_mode":
                mode = m["params"]["modeId"]
                send({"jsonrpc": "2.0", "id": i, "result": {}})
            elif meth == "session/prompt":
                send({"jsonrpc": "2.0", "id": 900, "method": "session/request_permission", "params": {"sessionId": "s1", "toolCall": {"title": "Run shell: ls ~"}, "options": [{"optionId": "yes", "kind": "allow_once"}, {"optionId": "no", "kind": "reject_once"}]}})
                answer = json.loads(sys.stdin.readline())
                chosen = answer["result"]["outcome"]["optionId"]
                send({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "s1", "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": mode + ":" + chosen}}}})
                send({"jsonrpc": "2.0", "id": i, "result": {"stopReason": "end_turn"}})
                break
        """#)
        let provider = AcpAgentProvider(agent: AcpAgent(id: "fake", name: "Fake", command: agent.path, arguments: []), executable: agent, helper: nil, scopes: nil)
        var text = ""
        var done = false
        for try await event in provider.stream(ModelRequest(messages: [.user([.text("hi")])])) {
            if case .textDelta(let delta) = event { text += delta }
            if case .done(.endTurn) = event { done = true }
        }
        XCTAssertEqual(text, "ask:no")
        XCTAssertTrue(done)
    }

    private func script(_ body: String) throws -> URL {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("fake-acp-\(UUID().uuidString)")
        try body.write(to: url, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: url.path)
        addTeardownBlock { try? FileManager.default.removeItem(at: url) }
        return url
    }
}
