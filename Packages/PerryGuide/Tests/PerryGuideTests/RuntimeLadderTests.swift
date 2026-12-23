import XCTest
@testable import PerryGuide
import PerryCore
import PerryRuntimes

private actor PromptCapture {
    private(set) var prompts: [String] = []
    func record(_ prompt: String) { prompts.append(prompt) }
}

final class RuntimeGuidePlannerTests: XCTestCase {
    private func button(_ id: String, label: String) -> AXElement {
        AXElement(
            stableID: id,
            role: .button,
            label: label,
            frame: AXElementFrame(x: 0, y: 0, width: 80, height: 24),
            isActionable: true
        )
    }

    private func observation() -> GuideObservation {
        GuideObservation(
            snapshot: AXSnapshot(
                appBundleID: "com.apple.finder",
                windowTitle: "Desktop",
                elements: [button("b1", label: "Tags"), button("s1", label: "Share")]
            ),
            windowBounds: AXElementFrame(x: 0, y: 0, width: 800, height: 600)
        )
    }

    private func planner(
        reply: @escaping @Sendable () throws -> String,
        capture: PromptCapture? = nil
    ) -> RuntimeGuidePlanner {
        RuntimeGuidePlanner(complete: { prompt, _ in
            await capture?.record(prompt)
            return try reply()
        })
    }

    func testAMalformedReplyIsAskedForOnceMore() async throws {
        let capture = PromptCapture()
        let replies = ReplyQueue([
            #"{"step":{"instruction":"x","target":"b1","post":{"label":"b1","equals":"="}}} Wait, corrected: {"step":{"instruction":"x","target":"b1"}}"#,
            #"{"step":{"instruction":"x","target":"b1"}}"#,
        ])
        let planner = RuntimeGuidePlanner(complete: { prompt, _ in
            await capture.record(prompt)
            return await replies.next()
        })
        let decision = try await planner.nextStep(goal: "g", observation: observation(), context: .empty)
        guard case .step(let step) = decision else { return XCTFail("expected step decision") }
        XCTAssertEqual(step.target, .axElement(stableID: "b1"))
        let prompts = await capture.prompts
        XCTAssertEqual(prompts.count, 2)
        XCTAssertTrue(prompts[1].contains("Your previous reply was rejected"))
    }

    func testVisiblePathRejectsAnyUngroundedStep() async throws {
        let planner = planner(reply: {
            #"{"steps":[{"instruction":"click Tags","target":"b1"},{"instruction":"ghost","target":"invented"},{"instruction":"click Share","target":"s1"}]}"#
        })

        do {
            _ = try await planner.visiblePath(goal: "tag a file", observation: observation(), context: .empty)
            XCTFail("expected invalidTarget")
        } catch GuidePlannerError.invalidTarget {}
    }

    func testParserAcceptsValidResponses() throws {
        XCTAssertEqual(
            try RuntimeGuidePlanner.parseNextStep(
                text: "  \n {\"done\":true} \n",
                observation: observation()
            ),
            .complete(evidence: .explanationOnly)
        )

        guard case .step(let verbal) = try RuntimeGuidePlanner.parseNextStep(
            text: #"{"step":{"instruction":"look at the toolbar","target":null,"wait":false}}"#,
            observation: observation()
        ) else {
            return XCTFail("expected step decision")
        }
        XCTAssertEqual(verbal.target.isVerbal, true)
        XCTAssertEqual(verbal.waitForUserAction, false)

        guard case .step(let element) = try RuntimeGuidePlanner.parseNextStep(
            text: #"{"step":{"instruction":"click Tags","target":"b1"}}"#,
            observation: observation()
        ) else {
            return XCTFail("expected step decision")
        }
        guard case .axElement(let id) = element.target else {
            return XCTFail("expected element target")
        }
        XCTAssertEqual(id, "b1")
        XCTAssertEqual(element.waitForUserAction, true)

        guard case .step(let pair) = try RuntimeGuidePlanner.parseNextStep(
            text: #"{"step":{"instruction":"click there","target":[10,20]}}"#,
            observation: observation()
        ) else {
            return XCTFail("expected step decision")
        }
        guard case .screenPoint(let p1) = pair.target else {
            return XCTFail("expected point target")
        }
        XCTAssertEqual(p1.x, 10)
        XCTAssertEqual(p1.y, 20)

        guard case .step(let dict) = try RuntimeGuidePlanner.parseNextStep(
            text: #"{"step":{"instruction":"click there","target":{"x":10.5,"y":20.25}}}"#,
            observation: observation()
        ) else {
            return XCTFail("expected step decision")
        }
        guard case .screenPoint(let p2) = dict.target else {
            return XCTFail("expected point target")
        }
        XCTAssertEqual(p2.x, 10.5)
        XCTAssertEqual(p2.y, 20.25)
    }

    func testJSONKeysAreScopedToTheirOwnObjectAndStringsStayOpaque() throws {
        let object = try RuntimeGuidePlanner.strictJSONObject(#"{"items":[{"key":"escaped quote: \" and colon: : and braces: {}"},{"key":"backslash: \\"}]}"#)
        XCTAssertEqual((object["items"] as? [[String: String]])?.count, 2)
        XCTAssertThrowsError(try RuntimeGuidePlanner.strictJSONObject(String(repeating: " ", count: 65_537) + #"{"done":true}"#))
    }
}

private actor ReplyQueue {
    private var replies: [String]
    init(_ replies: [String]) { self.replies = replies }
    func next() -> String { replies.removeFirst() }
}
