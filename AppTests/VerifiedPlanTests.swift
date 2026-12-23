import CoreGraphics
import Foundation
import PerryBrain
import XCTest
@testable import Perry

final class VerifiedPlanTests: XCTestCase {
    private func ctl(
        _ label: String, role: String = "AXButton", value: String? = nil, enabled: Bool = true,
        frame: CGRect = CGRect(x: 0, y: 0, width: 80, height: 24)
    ) -> VerifiedControl {
        VerifiedControl(id: label, role: role, label: label, value: value, enabled: enabled, frame: frame)
    }

    private func field(_ label: String, value: String? = nil) -> VerifiedControl {
        ctl(label, role: "AXTextField", value: value)
    }

    private func plan(_ json: String, _ clock: FakeClock = FakeClock(), evidence: Duration = .seconds(4), total: Duration = .seconds(45)) throws -> VerifiedPlan {
        try VerifiedPlan(wire: JSONValue(parsing: Data(json.utf8)), timing: clock.timing(evidence: evidence, total: total))
    }

    private func run(_ plan: VerifiedPlan, _ app: FakeApp) async throws -> Int {
        try await plan.run(read: { try app.read(valueLabels: $0) }, perform: { try app.perform($0, $1) })
    }

    private func expectFailure(
        _ reason: VerifiedPlanError.Reason, step: Int, verified: Int = 0, sideEffect: Bool = false,
        _ plan: VerifiedPlan, _ app: FakeApp, file: StaticString = #filePath, line: UInt = #line
    ) async {
        do {
            _ = try await run(plan, app)
            XCTFail("expected \(reason)", file: file, line: line)
        } catch let error as VerifiedPlanError {
            XCTAssertEqual(error.reason, reason, file: file, line: line)
            XCTAssertEqual(error.step, step, file: file, line: line)
            XCTAssertEqual(error.verified, verified, file: file, line: line)
            XCTAssertEqual(error.possibleSideEffect, sideEffect, file: file, line: line)
        } catch {
            XCTFail("unexpected error \(error)", file: file, line: line)
        }
    }

    private func step(_ json: String) -> String { #"{"steps":[\#(json)]}"# }

    func testInterpreterCostWithoutOSOrModel() async throws {
        guard ProcessInfo.processInfo.environment["PERRY_PLAN_FIXTURE"] != nil else { throw XCTSkip("Opt-in latency measurement") }
        let names = ["City", "Region", "Country", "Color", "Season"]
        let inputs = names.map { field($0, value: "") } + [ctl("Overview")]
        var steps = names.map { name in JSONValue.array([.string("set"), .string(name), .string(""), .string("New")]) }
        steps.append(.array([.string("click"), .string("Overview"), .string("Details")]))
        let args = JSONValue.object(["steps": .array(steps)])
        var samples: [Duration] = []
        for _ in 0..<100 {
            let app = FakeApp(inputs) { action, control, screen in
                guard let i = screen.firstIndex(where: { $0.label == control.label }) else { return }
                switch action {
                case .setValue(let value): screen[i] = self.field(control.label, value: value)
                case .click: screen[i] = self.ctl("Details")
                }
            }
            let start = ContinuousClock.now
            let count = try await run(VerifiedPlan(wire: args), app)
            samples.append(start.duration(to: .now))
            XCTAssertEqual(count, 6)
            XCTAssertEqual(app.readCount, 7)
        }
        samples.sort()
        print("PLAN interpreter median", samples[49], "p95", samples[94])
    }

    func testTheExamplePlanRunsInOrderWithoutSleepingOnSuccess() async throws {
        let clock = FakeClock()
        let app = FakeApp([field("City", value: ""), ctl("Next")]) { action, control, screen in
            switch (action, control.label) {
            case (.setValue(let text), "City"): screen = [self.field("City", value: text), self.ctl("Next")]
            case (.click, "Next"): screen = [self.ctl("Summary", role: "AXStaticText")]
            default: XCTFail("unexpected \(action) on \(control.label)")
            }
        }
        let subject = try plan("""
        {"steps":[
          ["set","City","","Paris"],
          ["click","Next","Summary"],
          ["wait","Summary"]]}
        """, clock)
        let count = try await run(subject, app)
        XCTAssertEqual(count, 3)
        XCTAssertEqual(app.readCount, 3)
        XCTAssertEqual(app.performed.map(\.action), [.setValue("Paris"), .click])
        XCTAssertEqual(app.performed.map(\.label), ["City", "Next"])
        XCTAssertEqual(clock.sleeps, [], "evidence was already there, so nothing waited")
    }

    func testFieldReadbackAlsoPreparesTheNextWriteAcrossWaits() async throws {
        let app = FakeApp([field("City", value: ""), field("Region", value: "West"), ctl("Ready")]) { action, control, screen in
            if case .setValue(let value) = action {
                screen[control.label == "City" ? 0 : 1] = self.field(control.label, value: value)
            }
        }
        let subject = try plan("""
        {"steps":[["set","City","","Rome"],["wait","Ready"],["set","Region","West","East"]]}
        """)
        let count = try await run(subject, app)
        XCTAssertEqual(count, 3)
        XCTAssertEqual(app.readCount, 3)
    }

    func testEveryActionGetsAnIDFromTheReadRightBeforeIt() async throws {
        let app = FakeApp([field("City", value: ""), ctl("Next")]) { action, _, screen in
            if case .setValue(let text) = action { screen = [self.field("City", value: text), self.ctl("Next")] }
            if case .click = action { screen = [self.ctl("Done")] }
        }
        let subject = try plan("""
        {"steps":[["set","City","","Rome"],
                  ["click","Next","Done"]]}
        """)
        _ = try await run(subject, app)
        XCTAssertEqual(app.performed.map(\.idWasFromLatestRead), [true, true])
    }

    func testInvalidPlansAreRefusedBeforeAnythingRuns() throws {
        let long = String(repeating: "a", count: VerifiedPlan.maxLabelBytes + 1)
        let longValue = String(repeating: "v", count: VerifiedPlan.maxValueBytes + 1)
        let twelve = (0..<12).map { _ in #"["wait","A"]"# }.joined(separator: ",")
        let thirteen = twelve + #",["wait","A"]"#
        let cases: [(String, String)] = [
            ("[]", "not an object"),
            ("{}", "no steps"),
            (#"{"steps":[]}"#, "empty steps"),
            (#"{"steps":{}}"#, "steps not an array"),
            (#"{"steps":[["wait","A"]],"extra":1}"#, "extra top-level key"),
            ("{\"steps\":[\(thirteen)]}", "thirteen steps"),
            (step(#"3"#), "step not an array"),
            (step(#"{"label":"A"}"#), "no action"),
            (step(#"[1,"A"]"#), "action not a string"),
            (step(#"["tap","A"]"#), "unknown action"),
            (step(#"["wait"]"#), "wait without label"),
            (step(#"["wait",""]"#), "empty label"),
            (step(#"["wait",5]"#), "label not a string"),
            (step(#"["wait",null]"#), "null label"),
            (step(#"["wait","\#(long)"]"#), "label too long"),
            (step(#"["wait","A",1]"#), "unknown step key"),
            (step(#"["wait","A","B"]"#), "wait with expectLabel"),
            (step(#"["click","Next"]"#), "click without expectLabel"),
            (step(#"["click","Next",""]"#), "empty expectLabel"),
            (step(#"["click","Next","Next"]"#), "expectLabel equals label"),
            (step(#"["click","Next","B",0,0]"#), "coordinates"),
            (step(#"["set","City","x"]"#), "no expectedValue"),
            (step(#"["set","City",""]"#), "no value"),
            (step(#"["set","City","",7]"#), "value not a string"),
            (step(#"["set","City","x","x"]"#), "no-op set"),
            (step(#"["set","City","","\#(longValue)"]"#), "value too long"),
            (step(#"["set","City","\#(longValue)","x"]"#), "expectedValue too long"),
        ]
        for (json, name) in cases {
            XCTAssertThrowsError(try plan(json), name) { error in
                let failure = error as? VerifiedPlanError
                XCTAssertEqual(failure?.reason, .invalidPlan, name)
                XCTAssertEqual(failure?.verified, 0, name)
                XCTAssertEqual(failure?.possibleSideEffect, false, name)
            }
        }
        XCTAssertNoThrow(try plan("{\"steps\":[\(twelve)]}"), "twelve steps is the limit")
    }

    func testInvalidStepIndexIsReportedAndValuesNeverAre() throws {
        XCTAssertThrowsError(try plan(#"{"steps":[["wait","A"],["nope","hunter2-secret"]]}"#)) { error in
            let failure = error as? VerifiedPlanError
            XCTAssertEqual(failure?.step, 1)
            XCTAssertFalse(String(describing: error).contains("hunter2-secret"))
        }
    }

    func testSensitiveTargetsAreRefusedAtValidation() {
        let clicks = ["Delete", "Send", "Pay now", "Password", "Sign Out", "Empty Trash", "Confirm purchase"].map { #"["click","\#($0)","Done"]"# }
        let fields = ["Password", "New passcode", "Card number", "PIN", "API token", "Security code"].map { #"["set","\#($0)","","x"]"# }
        for json in clicks + fields {
            XCTAssertThrowsError(try plan(step(json)), json) { error in
                XCTAssertEqual((error as? VerifiedPlanError)?.reason, .sensitiveTarget, json)
                XCTAssertEqual((error as? VerifiedPlanError)?.step, 0)
            }
        }
    }

    func testAFieldMayBeCalledAfterSomethingThatWouldBeRiskyToPress() throws {
        for label in ["Order number", "Send to", "Format", "Replace with", "Invitees", "Shipping address"] {
            _ = try plan(step(#"["set","\#(label)","","x"]"#))
        }
    }

    func testSensitiveWordsAreFineAsEvidence() throws {
        _ = try plan(step(#"["click","Next","Payment received"]"#))
        _ = try plan(step(#"["wait","Delete"]"#))
    }

    func testAnAmbiguousLabelStopsBeforeAnyAction() async throws {
        let app = FakeApp([ctl("Next"), ctl("Next")])
        let subject = try plan(step(#"["click","Next","Done"]"#))
        await expectFailure(.labelAmbiguous, step: 0, subject, app)
        XCTAssertEqual(app.performed.count, 0)
    }

    func testTheWordsBesideAFieldAreNotAnotherField() async throws {
        let app = FakeApp([ctl("City", role: "AXStaticText"), field("City", value: "")]) { action, _, screen in
            if case .setValue(let text) = action { screen = [self.ctl("City", role: "AXStaticText"), self.field("City", value: text)] }
        }
        _ = try await run(try plan(step(#"["set","City","","Paris"]"#)), app)
        XCTAssertEqual(app.performed.count, 1)
    }

    func testAnAmountKeepsItsUnit() {
        for (typed, shown) in [("30", "30%"), ("12", "12 pt"), ("1.5", "1.50"), ("-4", "-4°")] { XCTAssertTrue(VerifiedPlan.isSameAmount(typed, shown), shown) }
        for (typed, shown) in [("30", "300%"), ("30", ""), ("3", "3 of 12"), ("2026", "2026-12-23"), ("7", "Room 7 upstairs"), ("Paris", "Paris ")] { XCTAssertFalse(VerifiedPlan.isSameAmount(typed, shown), shown) }
    }

    func testAnAmountIsReadBackWithItsUnit() async throws {
        for (old, isProof) in [("100%", true), ("", false)] {
            let app = FakeApp([field("Opacity", value: old)]) { _, _, screen in screen = [self.field("Opacity", value: "30%")] }
            let subject = try plan(step(#"["set","Opacity","\#(old)","30"]"#))
            if isProof { _ = try await run(subject, app) } else { await expectFailure(.readbackMismatch, step: 0, sideEffect: true, subject, app) }
        }
    }

    func testAButtonNamedLikeAFieldCountsAsAmbiguous() async throws {
        let app = FakeApp([ctl("City"), field("City", value: "")])
        let subject = try plan(step(#"["set","City","","Paris"]"#))
        await expectFailure(.labelAmbiguous, step: 0, subject, app)
        XCTAssertEqual(app.performed.count, 0)
    }

    func testLabelsMatchExactlyNotLoosely() async throws {
        let clock = FakeClock()
        let app = FakeApp([ctl("next"), ctl("Next "), ctl("Next step"), ctl("N\u{0435}xt")])
        let subject = try plan(step(#"["click","Next","Done"]"#), clock, evidence: .seconds(1))
        await expectFailure(.labelMissing, step: 0, subject, app)
        XCTAssertEqual(app.performed.count, 0)
        XCTAssertLessThanOrEqual(clock.elapsed, .seconds(1))
    }

    func testInvisibleControlsAreNotTargetsAndDoNotCauseAmbiguity() async throws {
        let hidden: [CGRect] = [
            .zero, CGRect(x: 0, y: 0, width: 0, height: 20), CGRect(x: 0, y: 0, width: 20, height: -1),
            .null, .infinite, CGRect(x: CGFloat.nan, y: 0, width: 10, height: 10),
        ]
        let app = FakeApp(hidden.map { ctl("Next", frame: $0) } + [ctl("Next")]) { _, _, screen in screen = [self.ctl("Done")] }
        let subject = try plan(step(#"["click","Next","Done"]"#))
        _ = try await run(subject, app)
        XCTAssertEqual(app.performed.count, 1)

        let onlyHidden = FakeApp(hidden.map { ctl("Next", frame: $0) })
        await expectFailure(.labelMissing, step: 0, try plan(step(#"["wait","Next"]"#), evidence: .seconds(1)), onlyHidden)
    }

    func testSetValueOnlyTouchesPlainTextFields() async throws {
        for role in ["AXSecureTextField", "AXTextArea", "AXSearchField", "AXComboBox", "AXButton", "AXStaticText"] {
            let app = FakeApp([ctl("City", role: role, value: "")])
            let subject = try plan(step(#"["set","City","","x"]"#))
            await expectFailure(.wrongRole, step: 0, subject, app)
            XCTAssertEqual(app.performed.count, 0, role)
        }
    }

    func testClickOnlyTouchesButtons() async throws {
        for role in ["AXLink", "AXMenuItem", "AXCheckBox", "AXTextField", "AXImage", "AXGroup"] {
            let app = FakeApp([ctl("Next", role: role)])
            let subject = try plan(step(#"["click","Next","Done"]"#))
            await expectFailure(.wrongRole, step: 0, subject, app)
            XCTAssertEqual(app.performed.count, 0, role)
        }
    }

    func testTheExpectedValuePreconditionIsExact() async throws {
        for current in ["Pari", "paris ", "Paris\u{200B}", "x"] {
            let app = FakeApp([field("City", value: current)])
            let subject = try plan(step(#"["set","City","Paris","Rome"]"#))
            await expectFailure(.valueMismatch, step: 0, subject, app)
            XCTAssertEqual(app.performed.count, 0, current)
        }
    }

    func testUnreadableValueCannotProveAnEmptyField() async throws {
        let app = FakeApp([field("City", value: nil)])
        let subject = try plan(step(#"["set","City","","Rome"]"#))
        await expectFailure(.valueMismatch, step: 0, subject, app)
        XCTAssertTrue(app.performed.isEmpty)
    }

    func testAnIgnoredWriteIsNotRetriedAndFailsWithASideEffectFlag() async throws {
        let clock = FakeClock()
        let app = FakeApp([field("City", value: "")])
        let subject = try plan(step(#"["set","City","","Rome"]"#), clock, evidence: .seconds(2))
        await expectFailure(.readbackMismatch, step: 0, sideEffect: true, subject, app)
        XCTAssertEqual(app.performed.count, 1, "no mutation retries")
        XCTAssertLessThanOrEqual(clock.elapsed, .seconds(2))
    }

    func testAValueThatChangesToSomethingElseFailsReadback() async throws {
        let app = FakeApp([field("City", value: "")]) { action, _, screen in
            if case .setValue(let text) = action { screen = [self.field("City", value: text + "!")] }
        }
        let subject = try plan(step(#"["set","City","","Rome"]"#), evidence: .seconds(1))
        await expectFailure(.readbackMismatch, step: 0, sideEffect: true, subject, app)
    }

    func testReadbackWaitsForALaggingTreeButOnlyAsNeeded() async throws {
        let clock = FakeClock()
        var pending: String?
        let app = FakeApp([field("City", value: "")], onPerform: { action, _, _ in
            if case .setValue(let text) = action { pending = text }
        }, onRead: { reads, screen in
            if reads == 4, let text = pending { screen = [self.field("City", value: text)] }
        })
        let subject = try plan(step(#"["set","City","","Rome"]"#), clock)
        _ = try await run(subject, app)
        XCTAssertEqual(clock.sleeps, [.milliseconds(25), .milliseconds(50)], "two lagging readbacks, then the value shows")
    }

    func testClickRefusesWhenTheExpectedLabelIsAlreadyOnScreen() async throws {
        let app = FakeApp([ctl("Next"), ctl("Summary", role: "AXStaticText")])
        let subject = try plan(step(#"["click","Next","Summary"]"#))
        await expectFailure(.expectationAlreadyPresent, step: 0, subject, app)
        XCTAssertEqual(app.performed.count, 0)
    }

    func testClickIsNotRetriedWhenTheExpectedLabelNeverAppears() async throws {
        let clock = FakeClock()
        let app = FakeApp([ctl("Next")])
        let subject = try plan(step(#"["click","Next","Summary"]"#), clock, evidence: .seconds(3))
        await expectFailure(.expectationNotReached, step: 0, sideEffect: true, subject, app)
        XCTAssertEqual(app.performed.count, 1)
        XCTAssertLessThanOrEqual(clock.elapsed, .seconds(3))
        XCTAssertEqual(clock.elapsed, .seconds(3), "uses the whole evidence budget, no more")
    }

    func testPollingBacksOffAndIsBounded() async throws {
        let clock = FakeClock()
        let app = FakeApp([])
        let subject = try plan(step(#"["wait","Never"]"#), clock, evidence: .seconds(4))
        await expectFailure(.labelMissing, step: 0, subject, app)
        let sleeps = clock.sleeps
        XCTAssertEqual(Array(sleeps.prefix(5)), [.milliseconds(25), .milliseconds(50), .milliseconds(100), .milliseconds(200), .milliseconds(200)])
        XCTAssertTrue(sleeps.allSatisfy { $0 <= .milliseconds(200) && $0 > .zero })
        XCTAssertEqual(sleeps.reduce(Duration.zero, +), .seconds(4))
        XCTAssertEqual(app.readCount, sleeps.count + 1)
    }

    func testTheClickedScreenMayAppearAfterAFewReads() async throws {
        let clock = FakeClock()
        var clicked = false
        let app = FakeApp([ctl("Next")], onPerform: { action, _, _ in
            if case .click = action { clicked = true }
        }, onRead: { reads, screen in
            if clicked, screen.first?.label == "Next", reads >= 4 { screen = [self.ctl("Summary", role: "AXStaticText")] }
        })
        let subject = try plan(step(#"["click","Next","Summary"]"#), clock)
        _ = try await run(subject, app)
        XCTAssertEqual(app.performed.count, 1)
        XCTAssertEqual(clock.sleeps, [.milliseconds(1), .milliseconds(2)])
    }

    func testATargetThatArrivesLateIsWaitedFor() async throws {
        let clock = FakeClock()
        let app = FakeApp([], onPerform: { _, _, screen in screen = [self.ctl("Done")] }, onRead: { reads, screen in
            if reads >= 3, screen.isEmpty { screen = [self.ctl("Next")] }
        })
        let subject = try plan(step(#"["click","Next","Done"]"#), clock)
        _ = try await run(subject, app)
        XCTAssertEqual(clock.sleeps, [.milliseconds(25), .milliseconds(50)])
    }

    func testADisabledControlIsWaitedForThenRefused() async throws {
        let clock = FakeClock()
        let stuck = FakeApp([ctl("Next", enabled: false)])
        await expectFailure(.disabled, step: 0, try plan(step(#"["click","Next","Done"]"#), clock, evidence: .seconds(1)), stuck)
        XCTAssertEqual(stuck.performed.count, 0)

        let enabling = FakeApp([ctl("Next", enabled: false)], onPerform: { _, _, screen in screen = [self.ctl("Done")] }, onRead: { reads, screen in
            if reads == 3 { screen = [self.ctl("Next")] }
        })
        let count = try await run(try plan(step(#"["click","Next","Done"]"#)), enabling)
        XCTAssertEqual(count, 1)
    }

    func testAmbiguousExpectationAfterTheClickReportsASideEffect() async throws {
        let app = FakeApp([ctl("Next")]) { _, _, screen in screen = [self.ctl("Done"), self.ctl("Done")] }
        let subject = try plan(step(#"["click","Next","Done"]"#))
        await expectFailure(.labelAmbiguous, step: 0, sideEffect: true, subject, app)
    }

    func testTheTotalBudgetCapsASlowPlan() async throws {
        let clock = FakeClock()
        let app = FakeApp([])
        let subject = try plan(step(#"["wait","Never"]"#), clock, evidence: .seconds(10), total: .seconds(1))
        await expectFailure(.planTimedOut, step: 0, subject, app)
        XCTAssertLessThanOrEqual(clock.elapsed, .seconds(1))
    }

    func testAFailureMidPlanReportsHowFarItGot() async throws {
        let app = FakeApp([field("City", value: ""), ctl("Next"), ctl("Next")]) { action, _, screen in
            if case .setValue(let text) = action { screen = [self.field("City", value: text), self.ctl("Next"), self.ctl("Next")] }
        }
        let subject = try plan("""
        {"steps":[["set","City","","Paris"],
                  ["click","Next","Done"]]}
        """)
        await expectFailure(.labelAmbiguous, step: 1, verified: 1, sideEffect: false, subject, app)
        XCTAssertEqual(app.performed.count, 1)
    }

    func testErrorsNeverCarryRawValuesOrLabels() async throws {
        struct Leaky: Error, CustomStringConvertible { var description: String { "token=sk-live-12345 City" } }
        let app = FakeApp([field("City", value: "")], failing: Leaky())
        let subject = try plan(step(#"["set","City","","4111-1111"]"#))
        do {
            _ = try await run(subject, app)
            XCTFail("expected failure")
        } catch let error as VerifiedPlanError {
            XCTAssertEqual(error.reason, .actionFailed)
            XCTAssertTrue(error.possibleSideEffect)
            let text = [error.description, error.localizedDescription, String(describing: error), String(reflecting: error)].joined()
            for secret in ["sk-live", "4111", "City", "token"] { XCTAssertFalse(text.contains(secret), secret) }
        }
    }

    func testAControlWithoutANameTakesTheWordsBeforeIt() {
        func text(_ label: String, _ x: Double, _ width: Double, y: Double = 100) -> VerifiedControl {
            VerifiedControl(id: label, role: "AXStaticText", label: label, value: nil, enabled: true, frame: CGRect(x: x, y: y, width: width, height: 16))
        }
        let texts = [text("Bullet/Number:", 20, 90), text("Start at", 20, 90, y: 130), text("of", 300, 12), text("%", 520, 10)]
        func caption(_ x: Double, _ y: Double = 98) -> String? { VerifiedAXSession.caption(of: CGRect(x: x, y: y, width: 80, height: 20), among: texts) }
        XCTAssertEqual(caption(118), "Bullet/Number")
        XCTAssertEqual(caption(118, 128), "Start at")
        XCTAssertNil(caption(118, 160), "another row")
        XCTAssertNil(caption(200), "too far away to be about this one")
        XCTAssertNil(caption(10), "the words come after it")
        XCTAssertNil(caption(534), "a sign is no name")
    }

    func testASliderTakesTheWordsOverOrUnderIt() {
        func text(_ label: String, _ x: Double, y: Double) -> VerifiedControl {
            VerifiedControl(id: label, role: "AXStaticText", label: label, value: nil, enabled: true, frame: CGRect(x: x, y: y, width: 80, height: 16))
        }
        let slider = CGRect(x: 100, y: 100, width: 80, height: 20)
        XCTAssertEqual(VerifiedAXSession.captionAbove(or: slider, among: [text("Aperture Size:", 100, y: 80)]), "Aperture Size")
        XCTAssertEqual(VerifiedAXSession.captionAbove(or: slider, among: [text("Speed", 100, y: 124)]), "Speed")
        XCTAssertNil(VerifiedAXSession.captionAbove(or: slider, among: [text("Aperture Size", 100, y: 80), text("Speed", 100, y: 124)]), "either could be its name")
        XCTAssertNil(VerifiedAXSession.captionAbove(or: slider, among: [text("Elsewhere", 300, y: 80), text("100", 100, y: 80)]))
    }

    func testAStepThatWasNeverSentCanBeTriedAgain() async throws {
        await expectFailure(.actionFailed, step: 0, sideEffect: false, try plan(step(#"["click","Next","Done"]"#)), FakeApp([ctl("Next")], failing: NothingSent()))
        await expectFailure(.actionFailed, step: 0, sideEffect: true, try plan(step(#"["click","Next","Done"]"#)), FakeApp([ctl("Next")], failing: VerifiedAXSession.Failure.rejected))
    }

    func testAReadFailureBeforeAnyActionHasNoSideEffect() async throws {
        let app = FakeApp([ctl("Next")], readError: URLError(.badServerResponse))
        let subject = try plan(step(#"["click","Next","Done"]"#))
        await expectFailure(.readFailed, step: 0, subject, app)
        XCTAssertEqual(app.performed.count, 0)
    }

    func testAReadFailureAfterTheActionReportsASideEffect() async throws {
        let app = FakeApp([ctl("Next")], onPerform: { _, _, _ in }, onRead: { _, _ in }, failReadsAfterPerform: URLError(.timedOut))
        let subject = try plan(step(#"["click","Next","Done"]"#))
        await expectFailure(.readFailed, step: 0, sideEffect: true, subject, app)
    }

    func testCancellationFromPerformReadAndSleepPropagatesUnwrapped() async throws {
        let click = step(#"["click","Next","Done"]"#)

        let performCancelled = FakeApp([ctl("Next")], failing: CancellationError())
        await expectCancellation(try await run(try plan(click), performCancelled))

        let readCancelled = FakeApp([ctl("Next")], readError: CancellationError())
        await expectCancellation(try await run(try plan(click), readCancelled))

        let clock = FakeClock(cancelOnSleep: true)
        await expectCancellation(try await run(try plan(step(#"["wait","Never"]"#), clock), FakeApp([])))
    }

    func testACancelledTaskDoesNotStartAnything() async throws {
        let app = FakeApp([ctl("Next")]) { _, _, screen in screen = [self.ctl("Done")] }
        let subject = try plan(step(#"["click","Next","Done"]"#))
        let task = Task {
            withUnsafeCurrentTask { $0?.cancel() }
            return try await self.run(subject, app)
        }
        await expectCancellation(try await task.value)
        XCTAssertEqual(app.performed.count, 0)
    }

    func testAFailureThatArrivesAfterCancellationIsReportedAsCancellation() async throws {
        let app = FakeApp([ctl("Next")], failing: URLError(.cancelled), cancelsOnFailure: true)
        let subject = try plan(step(#"["click","Next","Done"]"#))
        let task = Task { try await self.run(subject, app) }
        await expectCancellation(try await task.value)
    }

    func testTransitionsReplaceTheWholeScreenBetweenSteps() async throws {
        let app = FakeApp([ctl("Start")]) { _, control, screen in
            switch control.label {
            case "Start": screen = [self.ctl("Next"), self.ctl("Page 2", role: "AXStaticText")]
            case "Next": screen = [self.field("Name", value: ""), self.ctl("Finish")]
            default: XCTFail("unexpected \(control.label)")
            }
        }
        let subject = try plan("""
        {"steps":[["click","Start","Page 2"],
                  ["click","Next","Finish"],
                  ["wait","Finish"]]}
        """)
        let count = try await run(subject, app)
        XCTAssertEqual(count, 3)
    }
}

private func expectCancellation<T>(
    _ body: @autoclosure () async throws -> T, file: StaticString = #filePath, line: UInt = #line
) async {
    do {
        _ = try await body()
        XCTFail("expected cancellation", file: file, line: line)
    } catch is CancellationError {
    } catch {
        XCTFail("expected CancellationError, got \(error)", file: file, line: line)
    }
}

final class FakeClock: @unchecked Sendable {
    private let lock = NSLock()
    private var time = Duration.zero
    private var slept: [Duration] = []
    private let cancelOnSleep: Bool

    init(cancelOnSleep: Bool = false) { self.cancelOnSleep = cancelOnSleep }

    var elapsed: Duration { lock.withLock { time } }
    var sleeps: [Duration] { lock.withLock { slept } }

    func timing(evidence: Duration = .seconds(4), total: Duration = .seconds(45)) -> VerifiedPlan.Timing {
        VerifiedPlan.Timing(
            now: { [self] in elapsed },
            sleep: { [self] duration in
                if cancelOnSleep { throw CancellationError() }
                try Task.checkCancellation()
                lock.withLock {
                    time += duration
                    slept.append(duration)
                }
            },
            evidenceTimeout: evidence, totalTimeout: total
        )
    }
}

final class FakeApp: @unchecked Sendable {
    struct Performed {
        let action: VerifiedAction
        let label: String
        let idWasFromLatestRead: Bool
    }

    typealias Screen = [VerifiedControl]
    private let lock = NSLock()
    private var screen: Screen
    private var reads = 0
    private var log: [Performed] = []
    private var performedOnce = false
    private let onRead: (Int, inout Screen) -> Void
    private let onPerform: (VerifiedAction, VerifiedControl, inout Screen) -> Void
    private let readError: Error?
    private let performError: Error?
    private let failReadsAfterPerform: Error?
    private let cancelsOnFailure: Bool

    init(
        _ screen: Screen,
        onPerform: @escaping (VerifiedAction, VerifiedControl, inout Screen) -> Void = { _, _, _ in },
        onRead: @escaping (Int, inout Screen) -> Void = { _, _ in },
        readError: Error? = nil, failing: Error? = nil, failReadsAfterPerform: Error? = nil, cancelsOnFailure: Bool = false
    ) {
        self.screen = screen
        self.onRead = onRead
        self.onPerform = onPerform
        self.readError = readError
        self.performError = failing
        self.failReadsAfterPerform = failReadsAfterPerform
        self.cancelsOnFailure = cancelsOnFailure
    }

    var performed: [Performed] { lock.withLock { log } }
    var readCount: Int { lock.withLock { reads } }

    func read(valueLabels: Set<String>) throws -> [VerifiedControl] {
        try lock.withLock {
            reads += 1
            if let readError { throw readError }
            if performedOnce, let failReadsAfterPerform { throw failReadsAfterPerform }
            onRead(reads, &screen)
            return screen.map { control in
                VerifiedControl(
                    id: "r\(reads)/\(control.id)", role: control.role, label: control.label,
                    value: valueLabels.contains(control.label) ? control.value : nil,
                    enabled: control.enabled, frame: control.frame
                )
            }
        }
    }

    func perform(_ action: VerifiedAction, _ control: VerifiedControl) throws {
        try lock.withLock {
            log.append(Performed(action: action, label: control.label, idWasFromLatestRead: control.id.hasPrefix("r\(reads)/")))
            performedOnce = true
            if let performError {
                if cancelsOnFailure { withUnsafeCurrentTask { $0?.cancel() } }
                throw performError
            }
            onPerform(action, control, &screen)
        }
    }
}
