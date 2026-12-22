import Darwin
import Foundation
import AppKit
import XCTest
import PerryBrain
import PerryRuntimes
@testable import Perry

final class ScreenWorkerProcessTests: XCTestCase {
    private func makeFixture(sharedTarget: Bool = false, windowOrigin: (x: Int, y: Int) = (0, 0)) throws -> (ScreenWorkerService, CuaFakeDriver) {
        let driver = try CuaFakeDriver()
        if sharedTarget { try driver.mark("shared-target") }
        if windowOrigin != (0, 0) { try driver.mark("window-origin", contents: "\(windowOrigin.x) \(windowOrigin.y)\n") }
        return (driver.install(in: self), driver)
    }

    func testPrewarmStartsOneDriverWithoutAnyToolCallAndTheCaptureReusesIt() async throws {
        let (service, driver) = try makeFixture(sharedTarget: true)
        try await service.withWorker(scope: .foreground, resources: []) { worker in
            await worker.prewarmDriver()
            await worker.prewarmDriver()
            XCTAssertEqual(driver.driverProcessIDs.count, 1)
            XCTAssertTrue(driver.calls().isEmpty, "\(driver.calls())")
            _ = try await worker.capture(target: ScreenTargetHint(bundleID: "fixture.shared"))
        }
        XCTAssertEqual(driver.driverProcessIDs.count, 1)
        XCTAssertEqual(driver.calls(named: "check_permissions").count, 0)
        XCTAssertEqual(driver.calls(named: "list_windows").count, 1)
        XCTAssertEqual(driver.calls(named: "get_window_state").count, 1)
    }

    func testCaptureStartedBeforePrewarmFinishesStillUsesTheSingleDriver() async throws {
        let (service, driver) = try makeFixture(sharedTarget: true)
        try await service.withWorker(scope: .foreground, resources: []) { worker in
            async let captured = worker.capture(target: ScreenTargetHint(bundleID: "fixture.shared"))
            async let warmed: Void = worker.prewarmDriver()
            _ = try await captured
            await warmed
        }
        XCTAssertEqual(driver.driverProcessIDs.count, 1)
    }

    func testCancelledPrewarmLeavesTheWorkerUsable() async throws {
        let (service, driver) = try makeFixture(sharedTarget: true)
        try await service.withWorker(scope: .foreground, resources: []) { worker in
            let warm = Task { await worker.prewarmDriver() }
            warm.cancel()
            await warm.value
            _ = try await worker.capture(target: ScreenTargetHint(bundleID: "fixture.shared"))
        }
        XCTAssertEqual(driver.driverProcessIDs.count, 1)
    }

    func testPrewarmAfterTheWorkerRetiredStartsNothingAndWarmedDriverStops() async throws {
        let (service, driver) = try makeFixture(sharedTarget: true)
        let retired = try await service.withWorker(scope: .foreground, resources: []) { worker in
            await worker.prewarmDriver()
            XCTAssertEqual(driver.driverProcessIDs.count, 1)
            return worker
        }
        try driver.assertDriversStopped()
        await retired.prewarmDriver()
        XCTAssertEqual(driver.driverProcessIDs.count, 1)
    }

    func testExactButtonDescriptionUsesObservedTokenAndRejectsAmbiguity() async throws {
        try XCTSkipUnless(PreparedAct.enabledInEnvironment)
        let (service, driver) = try makeFixture(sharedTarget: true)
        let observations = AgentObservationStore()
        let lease = ForegroundWorkerLease()
        let host = PerryToolHost(executors:
            ScreenTools(workers: service, lease: lease, observations: observations).executors
            + UITools(workers: service, lease: lease, observations: observations).executors
        )
        let context = ToolContext(surface: .agent, runID: UUID())
        try await service.withWorker(scope: .foreground, resources: []) { worker in
            lease.set(worker, for: context.runID)
            defer { lease.set(nil, for: context.runID) }
            let observe = ToolCall(id: "read", name: "screen.observe", arguments: .object(["bundleID": .string("fixture.shared")]))
            _ = await host.handle(observe, context: context)
            var snapshot = try XCTUnwrap(observations.snapshot(runID: context.runID))
            let save = try XCTUnwrap(snapshot.exactButton(named: "Save", bundleID: nil))
            XCTAssertNil(snapshot.exactButton(named: "Save", bundleID: "other"))
            XCTAssertNil(snapshot.exactButton(named: "save", bundleID: nil))
            let candidates = snapshot.clickCandidates(bundleID: nil)
            let candidate = try XCTUnwrap(candidates.first(where: { $0.label == "Save" }))
            XCTAssertEqual(snapshot.index.element(for: candidate.id), save)
            let bounds = try XCTUnwrap(snapshot.windowBoundsAX)
            XCTAssertEqual(candidate.frame, save.frame.offsetBy(dx: -bounds.minX, dy: -bounds.minY))
            XCTAssertTrue(snapshot.clickCandidates(bundleID: "other").isEmpty)
            snapshot.treeComplete = false
            XCTAssertTrue(snapshot.clickCandidates(bundleID: nil).isEmpty)
            XCTAssertNil(snapshot.exactButton(named: "Save", bundleID: nil))
            snapshot.treeComplete = true
            snapshot.index = ElementIndex(elements: [save, save])
            XCTAssertNil(snapshot.exactButton(named: "Save", bundleID: nil))
            let click = ToolCall(id: "press", name: "ui.click", arguments: .object(["describe": .string("Save")]))
            let result = await host.handle(click, context: context)
            XCTAssertFalse(result.isError, "\(result)")
        }
        XCTAssertEqual(driver.calls(named: "click").map(\.elementToken), ["s1:1"])
    }

    func testPointClicksAreScreenshotPixelsAndReachTheDriverAsWindowPixels() async throws {
        let (service, driver) = try makeFixture(sharedTarget: true, windowOrigin: (100, 50))
        let retina = try XCTUnwrap(NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: 1600, pixelsHigh: 1200, bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0))
        try XCTUnwrap(retina.representation(using: .png, properties: [:])).base64EncodedString()
            .write(to: driver.directory.appendingPathComponent("image.b64"), atomically: true, encoding: .utf8)
        let observations = AgentObservationStore()
        let lease = ForegroundWorkerLease()
        let host = PerryToolHost(executors:
            ScreenTools(workers: service, lease: lease, observations: observations).executors
            + UITools(workers: service, lease: lease, observations: observations).executors
        )
        let context = ToolContext(surface: .agent, runID: UUID())
        try await service.withWorker(scope: .foreground, resources: []) { worker in
            lease.set(worker, for: context.runID)
            defer { lease.set(nil, for: context.runID) }
            _ = await host.handle(ToolCall(id: "observe", name: "screen.observe", arguments: .object(["bundleID": .string("fixture.shared")])), context: context)
            let result = await host.handle(ToolCall(id: "click", name: "ui.click", arguments: .object(["x": .number(98), "y": .number(98)])), context: context)
            XCTAssertFalse(result.isError, "\(result)")
        }
        let click = try XCTUnwrap(driver.calls(named: "click").last)
        XCTAssertNil(click.elementToken)
        XCTAssertEqual(try XCTUnwrap(click.x), 100, accuracy: 0.5, "\(click.arguments)")
        XCTAssertEqual(try XCTUnwrap(click.y), 100, accuracy: 0.5, "\(click.arguments)")
    }

    func testTypeWithoutTargetGoesToTheFocusedField() async throws {
        let (service, driver) = try makeFixture(sharedTarget: true)
        let observations = AgentObservationStore()
        let lease = ForegroundWorkerLease()
        let host = PerryToolHost(executors:
            ScreenTools(workers: service, lease: lease, observations: observations).executors
            + UITools(workers: service, lease: lease, observations: observations).executors
        )
        let context = ToolContext(surface: .agent, runID: UUID())
        try await service.withWorker(scope: .foreground, resources: []) { worker in
            lease.set(worker, for: context.runID)
            defer { lease.set(nil, for: context.runID) }
            _ = await host.handle(ToolCall(id: "observe", name: "screen.observe", arguments: .object(["bundleID": .string("fixture.shared")])), context: context)
            let unconfirmed = await host.handle(ToolCall(id: "unconfirmed", name: "ui.type", arguments: .object(["bundleID": .string("fixture.shared"), "text": .string("unconfirmed")])), context: context)
            XCTAssertFalse(unconfirmed.isError, "\(unconfirmed)")
            let result = await host.handle(ToolCall(id: "type", name: "ui.type", arguments: .object(["bundleID": .string("fixture.shared"), "text": .string("cedar-a.txt")])), context: context)
            XCTAssertFalse(result.isError, "\(result)")
            for name in ["ui.key", "ui.scroll"] {
                let lost = await host.handle(ToolCall(id: name, name: name, arguments: .object([
                    "key": .string("delete"), "direction": .string("down"), "elementID": .string("e999"),
                ].filter { name == "ui.key" ? $0.key != "direction" : $0.key != "key" })), context: context)
                XCTAssertTrue(lost.isError, "a target that is gone must not become whatever has focus: \(lost)")
            }
        }
        XCTAssertTrue(driver.calls(named: "press_key").isEmpty)
        XCTAssertTrue(driver.calls(named: "scroll").isEmpty)
        let typed = try XCTUnwrap(driver.calls(named: "type_text").last)
        XCTAssertNil(typed.elementToken, "text goes only to the focused field")
        XCTAssertNil(typed.x)
        XCTAssertEqual(typed.text, "cedar-a.txt")
        XCTAssertEqual(typed.arguments["delay_ms"] as? Int ?? 0, 0, "A positive delay disables batched input")
        XCTAssertTrue(driver.calls(named: "click").isEmpty, "\(driver.calls())")
    }

    func testFieldsWithoutPressAreClickedByReferenceAndShowTheirValue() async throws {
        let (service, driver) = try makeFixture()
        try driver.mark("finder")
        let observations = AgentObservationStore()
        let lease = ForegroundWorkerLease()
        let host = PerryToolHost(executors:
            ScreenTools(workers: service, lease: lease, observations: observations).executors
            + UITools(workers: service, lease: lease, observations: observations).executors
        )
        let context = ToolContext(surface: .agent, runID: UUID())
        try await service.withWorker(scope: .foreground, resources: []) { worker in
            lease.set(worker, for: context.runID)
            defer { lease.set(nil, for: context.runID) }
            let observed = await host.handle(ToolCall(id: "observe", name: "screen.observe", arguments: .object(["bundleID": .string("com.apple.finder")])), context: context)
            XCTAssertFalse(observed.isError, "\(observed)")
            let text = observed.content.compactMap { part -> String? in if case .text(let text) = part { return text } else { return nil } }.joined()
            XCTAssertTrue(text.contains(#""value":"draft-a.txt""#), text)
            let field = await host.handle(ToolCall(id: "field", name: "ui.click", arguments: .object(["elementID": .string("e2")])), context: context)
            XCTAssertFalse(field.isError, "\(field)")
            let button = await host.handle(ToolCall(id: "button", name: "ui.click", arguments: .object(["elementID": .string("v2e1")])), context: context)
            XCTAssertFalse(button.isError, "\(button)")
        }
        let clicks = driver.calls(named: "click")
        XCTAssertEqual(clicks.map(\.elementToken), ["s1:2", "s1:1"], "\(clicks.map(\.arguments))")
        XCTAssertTrue(clicks.allSatisfy { $0.x == nil && $0.y == nil }, "\(clicks.map(\.arguments))")
    }

    func testSetValueReplacesTheWholeValueThroughTheDriver() async throws {
        let (service, driver) = try makeFixture(sharedTarget: true)
        let observations = AgentObservationStore()
        let lease = ForegroundWorkerLease()
        let host = PerryToolHost(executors:
            ScreenTools(workers: service, lease: lease, observations: observations).executors
            + UITools(workers: service, lease: lease, observations: observations).executors
        )
        let context = ToolContext(surface: .agent, runID: UUID())
        try await service.withWorker(scope: .foreground, resources: []) { worker in
            lease.set(worker, for: context.runID)
            defer { lease.set(nil, for: context.runID) }
            _ = await host.handle(ToolCall(id: "observe", name: "screen.observe", arguments: .object(["bundleID": .string("fixture.shared")])), context: context)
            let set = await host.handle(ToolCall(id: "set", name: "ui.setValue", arguments: .object(["elementID": .string("e1"), "value": .string("cedar-a.txt")])), context: context)
            XCTAssertFalse(set.isError, "\(set)")
        }
        let set = try XCTUnwrap(driver.calls(named: "set_value").last)
        XCTAssertEqual(set.elementToken, "s1:1")
        XCTAssertEqual(set.arguments["value"] as? String, "cedar-a.txt")
    }

    func testADroppedActionIsReportedAndTheRunCarriesOnWithARespawnedDriver() async throws {
        let (service, driver) = try makeFixture(sharedTarget: true)
        try driver.mark("die-on-set")
        try driver.mark("stable-app")
        let observations = AgentObservationStore()
        let lease = ForegroundWorkerLease()
        let host = PerryToolHost(executors:
            ScreenTools(workers: service, lease: lease, observations: observations).executors
            + UITools(workers: service, lease: lease, observations: observations).executors
        )
        let context = ToolContext(surface: .agent, runID: UUID())
        try await service.withWorker(scope: .foreground, resources: []) { worker in
            lease.set(worker, for: context.runID)
            defer { lease.set(nil, for: context.runID) }
            _ = await host.handle(ToolCall(id: "observe", name: "screen.observe", arguments: .object(["bundleID": .string("fixture.shared")])), context: context)
            let dropped = await host.handle(ToolCall(id: "set", name: "ui.setValue", arguments: .object(["elementID": .string("e1"), "value": .string("cedar")])), context: context)
            XCTAssertTrue(dropped.isError)
            XCTAssertTrue("\(dropped)".contains("didn’t answer in time"), "\(dropped)")
            let again = await host.handle(ToolCall(id: "observe2", name: "screen.observe", arguments: .object(["bundleID": .string("fixture.shared")])), context: context)
            XCTAssertFalse(again.isError, "\(again)")
            let retried = await host.handle(ToolCall(id: "set2", name: "ui.setValue", arguments: .object(["elementID": .string("v2e1"), "value": .string("cedar")])), context: context)
            XCTAssertFalse(retried.isError, "\(retried)")
        }
    }

    func testForegroundStepsRunOneAtATimeSoThePointerCanFollow() async throws {
        let (service, driver) = try makeFixture(sharedTarget: true)
        let observations = AgentObservationStore()
        let lease = ForegroundWorkerLease()
        let host = PerryToolHost(executors:
            ScreenTools(workers: service, lease: lease, observations: observations).executors
            + UITools(workers: service, lease: lease, observations: observations).executors
        )
        let context = ToolContext(surface: .agent, runID: UUID())
        try await service.withWorker(scope: .foreground, resources: []) { worker in
            lease.set(worker, for: context.runID)
            defer { lease.set(nil, for: context.runID) }
            _ = await host.handle(ToolCall(id: "observe", name: "screen.observe", arguments: .object(["bundleID": .string("fixture.shared")])), context: context)
            let steps: JSONValue = .array([
                .object(["action": .string("click"), "elementID": .string("e1")]),
                .object(["action": .string("click"), "elementID": .string("e1")]),
                .object(["action": .string("key"), "key": .string("Return")]),
            ])
            let result = await host.handle(ToolCall(id: "steps", name: "ui.steps", arguments: .object(["steps": steps])), context: context)
            XCTAssertFalse(result.isError, "\(result)")
        }
        XCTAssertEqual(driver.calls(named: "click").map { $0.arguments["post_action_wait"] as? String }, ["none", nil],
                       "only a click followed by another click may skip Cua's window report")
        XCTAssertEqual(driver.calls(named: "press_key").first?.key, "return", "\(driver.calls())")
        XCTAssertTrue(driver.calls(named: "run_steps").isEmpty, "an attended run sends each step on its own")
    }

    func testUnattendedStepsRunInOrder() async throws {
        let (service, driver) = try makeFixture(sharedTarget: true)
        let observations = AgentObservationStore()
        let lease = ForegroundWorkerLease()
        let host = PerryToolHost(executors:
            ScreenTools(workers: service, lease: lease, observations: observations).executors
            + UITools(workers: service, lease: lease, observations: observations).executors
        )
        let context = ToolContext(surface: .agent, runID: UUID(), unattended: true)
        try await service.withWorker(scope: .foreground, resources: []) { worker in
            lease.set(worker, for: context.runID)
            defer { lease.set(nil, for: context.runID) }
            _ = await host.handle(ToolCall(id: "observe", name: "screen.observe", arguments: .object(["bundleID": .string("fixture.shared")])), context: context)
            let steps: JSONValue = .array([
                .object(["action": .string("click"), "elementID": .string("e1")]),
                .object(["action": .string("key"), "key": .string("Return")]),
                .object(["action": .string("type"), "text": .string("cedar")]),
            ])
            let batch = await host.handle(ToolCall(id: "steps", name: "ui.steps", arguments: .object(["steps": steps])), context: context)
            XCTAssertFalse(batch.isError, "\(batch)")
            let unknown = await host.handle(ToolCall(id: "bad", name: "ui.steps", arguments: .object(["steps": .array([.object(["action": .string("click"), "elementID": .string("e99")])])])), context: context)
            XCTAssertTrue(unknown.isError)
        }
        XCTAssertEqual(driver.calls(named: "run_steps").first?.arguments["delay_ms"] as? Int, 300)
        let batches = driver.calls(named: "run_steps")
        XCTAssertEqual(batches.count, 1, "\(driver.calls())")
        let steps = try XCTUnwrap(batches.first).steps
        XCTAssertEqual(steps.compactMap { $0["tool"] as? String }, ["click", "press_key", "type_text"], "\(steps)")
        XCTAssertEqual((steps[0]["args"] as? [String: Any])?["element_token"] as? String, "s1:1")
        XCTAssertEqual((steps[1]["args"] as? [String: Any])?["key"] as? String, "return")
        XCTAssertEqual((steps[2]["args"] as? [String: Any])?["text"] as? String, "cedar")
    }

    func testDirectFieldBatchOmitsFocusDelayOnlyForDistinctTokens() async throws {
        let (service, driver) = try makeFixture(sharedTarget: true)
        try driver.mark("form")
        let observations = AgentObservationStore()
        let lease = ForegroundWorkerLease()
        let host = PerryToolHost(executors:
            ScreenTools(workers: service, lease: lease, observations: observations).executors
            + UITools(workers: service, lease: lease, observations: observations).executors
        )
        let context = ToolContext(surface: .agent, runID: UUID(), unattended: true)
        try await service.withWorker(scope: .foreground, resources: []) { worker in
            lease.set(worker, for: context.runID)
            defer { lease.set(nil, for: context.runID) }
            let read = ToolCall(id: "read", name: "screen.observe", arguments: .object(["bundleID": .string("fixture.shared")]))
            _ = await host.handle(read, context: context)
            for ids in [["e1", "e2"], ["v2e2", "v2e2"]] {
                let steps = ids.map { id in JSONValue.object([
                    "action": .string("setValue"), "elementID": .string(id), "value": .string("fixture")
                ]) }
                let result = await host.handle(ToolCall(id: "fields", name: "ui.steps", arguments: .object(["steps": .array(steps)])), context: context)
                XCTAssertFalse(result.isError, "\(result)")
            }
        }
        XCTAssertEqual(driver.calls(named: "run_steps").compactMap { $0.arguments["delay_ms"] as? Int }, [0, 300])
    }

    func testMissedClickTargetKeepsTheWorkerAlive() async throws {
        let (service, _) = try makeFixture()
        try await service.withWorker(scope: .foreground, resources: []) { worker in
            _ = try await worker.capture(target: nil)
            let missing = ComputerAction(stepID: "missing", operation: .click(.label("Missing", point: nil)))
            do {
                _ = try await worker.execute(missing)
                XCTFail("A click on a missing control must fail")
            } catch let error as ScreenDriverError {
                XCTAssertEqual(error, .targetNotFound)
            }
            _ = try await worker.capture(target: nil)
        }
    }

    func testUnrelatedToolRunCannotBorrowForegroundWorker() async throws {
        let (service, _) = try makeFixture()
        let lease = ForegroundWorkerLease()
        try await service.withWorker(scope: .foreground, resources: []) { foreground in
            let runID = UUID()
            lease.set(foreground, for: runID)
            defer { lease.set(nil, for: runID) }
            let original = try await foreground.capture(target: nil)
            let owned = try await withScreenWorker(service, lease: lease, runID: runID, resources: []) { worker in
                try await worker.capture(target: nil)
            }
            XCTAssertEqual(owned.target.processID, original.target.processID)
            let unrelated = try await withScreenWorker(service, lease: lease, runID: UUID(), resources: []) { worker in
                try await worker.capture(target: nil)
            }
            XCTAssertNotEqual(unrelated.target.processID, original.target.processID)
        }
    }

    func testAnotherRunCannotBypassApplicationLockThroughForegroundLease() async throws {
        let (service, _) = try makeFixture(sharedTarget: true)
        let lease = ForegroundWorkerLease()
        try await service.withWorker(scope: .foreground, resources: [.application("fixture.shared")]) { foreground in
            let runID = UUID()
            lease.set(foreground, for: runID)
            defer { lease.set(nil, for: runID) }
            do {
                _ = try await withScreenWorker(
                    service, lease: lease, runID: UUID(), resources: [.application("fixture.shared")]
                ) { worker in
                    try await worker.capture(target: nil)
                }
                XCTFail("An unrelated run bypassed the application's resource lock")
            } catch let error as ScreenWorkerError {
                XCTAssertEqual(error, .resourceBusy)
            }
        }
    }

    func testScreenObservationReturnsPixelsAndIndexFromTheSameCapture() async throws {
        let (service, _) = try makeFixture(sharedTarget: true)
        let observations = AgentObservationStore()
        let host = PerryToolHost(executors: ScreenTools(workers: service, lease: nil, observations: observations).executors)
        let context = ToolContext(surface: .agent, threadID: "screen-test")
        let result = await host.handle(
            ToolCall(id: "capture", name: "screen.observe", arguments: .object(["bundleID": .string("fixture.shared")])),
            context: context
        )
        XCTAssertFalse(result.isError)
        XCTAssertEqual(result.callID, "capture")
        XCTAssertTrue(result.content.contains(.image(data: Data([1, 2]), mimeType: "image/png")))
        guard case .text(let text)? = result.content.first else { return XCTFail("Missing observation index") }
        let summary = try JSONValue(parsing: Data(text.utf8))
        XCTAssertEqual(summary["app"], .string("fixture.shared"))
        XCTAssertEqual(summary["elements"]?.arrayValue?.first?["label"], .string("Save"))
        XCTAssertEqual(observations.snapshot(runID: context.runID)?.screenshotData, Data([1, 2]))
        XCTAssertNil(observations.snapshot(runID: UUID()))
    }

    func testNewRunCannotResolvePreviousRunsElementsInTheSameConversation() async throws {
        let (service, _) = try makeFixture(sharedTarget: true)
        let observations = AgentObservationStore()
        let host = PerryToolHost(executors:
            ScreenTools(workers: service, lease: nil, observations: observations).executors
            + UITools(workers: service, lease: nil, observations: observations).executors
        )
        let observed = await host.handle(
            ToolCall(id: "observe", name: "screen.observe", arguments: .object(["bundleID": .string("fixture.shared")])),
            context: ToolContext(surface: .agent, threadID: "same-conversation")
        )
        guard case .text(let text)? = observed.content.first else { return XCTFail("Missing observation") }
        let summary = try JSONValue(parsing: Data(text.utf8))
        let elementID = try XCTUnwrap(summary["elements"]?.arrayValue?.first?["id"]?.stringValue)
        let result = await host.handle(
            ToolCall(id: "click", name: "ui.click", arguments: .object(["elementID": .string(elementID)])),
            context: ToolContext(surface: .agent, threadID: "same-conversation")
        )
        XCTAssertTrue(result.isError)
        XCTAssertTrue(result.content.contains { part in
            if case .text(let message) = part { return message.contains("stale or unknown") }
            return false
        })
    }

    func testMCPConnectionsKeepIndependentObservationScopes() async throws {
        let (service, _) = try makeFixture(sharedTarget: true)
        let observations = AgentObservationStore()
        let host = PerryToolHost(executors:
            ScreenTools(workers: service, lease: nil, observations: observations).executors
            + UITools(workers: service, lease: nil, observations: observations).executors
        )
        let first = AppMCPBridge(host: host)
        let second = AppMCPBridge(host: host)
        let capture = try await first.call(name: "screen.observe", arguments: .object(["bundleID": .string("fixture.shared")]))
        XCTAssertFalse(capture.isError)
        let snapshot = try XCTUnwrap(observations.snapshot(runID: first.runID))
        let element = try XCTUnwrap(snapshot.index.entries.first)
        XCTAssertNil(observations.snapshot(runID: second.runID))
        let result = try await second.call(name: "ui.click", arguments: .object(["elementID": .string(element.compactID)]))
        XCTAssertTrue(result.isError)
        XCTAssertTrue(result.content.contains { part in
            if case .text(let message) = part { return message.contains("stale or unknown") }
            return false
        })
    }

    @MainActor
    func testAgentRunKeepsObservationWorkerThroughActionAndRetiresIt() async throws {
        let (service, driver) = try makeFixture(sharedTarget: true)
        let observations = AgentObservationStore()
        let lease = ForegroundWorkerLease()
        let host = PerryToolHost(executors:
            ScreenTools(workers: service, lease: lease, observations: observations).executors
            + UITools(workers: service, lease: lease, observations: observations).executors
        )
        let coordinator = AgentCoordinator(
            provider: { _ in ObserveThenClickProvider(explicitTarget: false) }, host: host,
            threads: ThreadStore(directory: driver.directory.appendingPathComponent("threads")),
            consent: ToolConsentStore(directory: nil), observations: observations,
            workers: service, workerLease: lease
        )
        var results: [ToolResult] = []
        for await event in coordinator.run(threadID: UUID(), goal: "Click the fixture Save button", target: ScreenTargetHint(bundleID: "fixture.shared", windowID: 1)) {
            if case .toolCallFinished(let result) = event { results.append(result) }
        }
        XCTAssertEqual(results.count, 2)
        XCTAssertTrue(results.allSatisfy { !$0.isError }, "\(results)")
        XCTAssertEqual(driver.requestLogs.count, 1)
        XCTAssertEqual(driver.calls(named: "click").count, 1, "\(driver.calls())")
        try driver.assertDriversStopped()
    }

    @MainActor
    func testStopRetiresRunWorkerAndPreservesDeliveredTextWithoutClicking() async throws {
        let (service, driver) = try makeFixture(sharedTarget: true)
        let observations = AgentObservationStore()
        let lease = ForegroundWorkerLease()
        let host = PerryToolHost(executors:
            ScreenTools(workers: service, lease: lease, observations: observations).executors
            + UITools(workers: service, lease: lease, observations: observations).executors
        )
        let threads = ThreadStore(directory: driver.directory.appendingPathComponent("threads"))
        let coordinator = AgentCoordinator(
            provider: { _ in ObserveThenClickProvider(pauseBeforeClick: true) }, host: host,
            threads: threads, consent: ToolConsentStore(directory: nil), observations: observations,
            workers: service, workerLease: lease
        )
        let threadID = UUID()
        let runID = UUID()
        let delivered = expectation(description: "Observation text delivered")
        let stream = coordinator.run(threadID: threadID, goal: "Observe, then wait", runID: runID)
        let completion = Task { @MainActor in
            var terminal: AgentFinish?
            for await event in stream {
                if case .textDelta = event { delivered.fulfill() }
                if case .finished(let finish) = event { terminal = finish }
            }
            return terminal
        }
        await fulfillment(of: [delivered], timeout: 5)
        coordinator.stop(threadID: threadID)
        let finish = await completion.value
        XCTAssertEqual(finish, .interrupted)
        let saved = await threads.thread(id: threadID)
        XCTAssertEqual(saved?.turns.last?.answer, "Observed.")
        XCTAssertEqual(saved?.turns.last?.outcome, .interrupted)
        XCTAssertNil(lease.worker(for: runID))
        XCTAssertNil(observations.snapshot(runID: runID))
        XCTAssertTrue(driver.calls(named: "click").isEmpty, "\(driver.calls())")
        try driver.assertDriversStopped()
    }

    func testMCPSocketObservesClicksAndRetiresWorkerOnStop() async throws {
        let (service, driver) = try makeFixture(sharedTarget: true)
        let socketDirectory = URL(fileURLWithPath: "/tmp/perry-mcp-\(UUID())")
        let observations = AgentObservationStore()
        let lease = ForegroundWorkerLease()
        let host = PerryToolHost(executors:
            ScreenTools(workers: service, lease: lease, observations: observations).executors
            + UITools(workers: service, lease: lease, observations: observations).executors
        )
        let server = PerryMCPSocket(host: host, directory: socketDirectory, workers: service, workerLease: lease, observations: observations)
        try server.start()
        addTeardownBlock {
            await server.stop()
            try TestTempDirectory.remove(socketDirectory)
        }
        let client = try MCPFixtureClient(directory: socketDirectory)
        defer { client.close() }
        let observed = try client.request(#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"screen.observe","arguments":{"bundleID":"fixture.shared"}}}"#)
        XCTAssertEqual(observed["result"]?["isError"], .bool(false))
        let content = try XCTUnwrap(observed["result"]?["content"]?.arrayValue)
        XCTAssertEqual(content.last?["data"], .string("AQI="))
        let summary = try JSONValue(parsing: Data(try XCTUnwrap(content.first?["text"]?.stringValue).utf8))
        let elementID = try XCTUnwrap(summary["elements"]?.arrayValue?.first?["id"]?.stringValue)
        let clicked = try client.request("{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"ui.click\",\"arguments\":{\"elementID\":\"\(elementID)\"}}}")
        XCTAssertEqual(clicked["result"]?["isError"], .bool(false))
        await server.stop()
        XCTAssertTrue(client.isClosedByServer())
        XCTAssertEqual(driver.requestLogs.count, 1)
        try driver.assertDriversStopped()
    }

    func testMCPDisconnectAndServerStopCancelPendingWorkAndDropQueuedEffects() async throws {
        for disconnect in [true, false] {
            let (service, driver) = try makeFixture(sharedTarget: true)
            let socketDirectory = URL(fileURLWithPath: "/tmp/perry-mcp-\(UUID())")
            let entered = expectation(description: "Tool started")
            let cancelled = expectation(description: "Tool cancelled")
            let waiting = MCPWaitingExecutor(entered: { entered.fulfill() }, cancelled: { cancelled.fulfill() })
            let observations = AgentObservationStore()
            let lease = ForegroundWorkerLease()
            let host = PerryToolHost(executors:
                ScreenTools(workers: service, lease: lease, observations: observations).executors + [waiting]
            )
            let server = PerryMCPSocket(host: host, directory: socketDirectory, workers: service, workerLease: lease, observations: observations)
            try server.start()
            addTeardownBlock {
                await server.stop()
                try TestTempDirectory.remove(socketDirectory)
            }
            let client = try MCPFixtureClient(directory: socketDirectory)
            defer { client.close() }
            _ = try client.request(#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"screen.observe","arguments":{"bundleID":"fixture.shared"}}}"#)
            try client.sendLine(#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"fixture.wait"}}"#)
            await fulfillment(of: [entered], timeout: 5)
            try client.sendLine(#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"fixture.wait","arguments":{"effect":true}}}"#)
            if disconnect { client.close() }
            else {
                server.closeAdmission()
                XCTAssertThrowsError(try server.start())
                try await service.shutdown()
            }
            await fulfillment(of: [cancelled], timeout: 5)
            await server.stop()
            XCTAssertEqual(waiting.effects, 0)
            try driver.assertDriversStopped()
        }
    }

    func testMCPSocketPreservesLargeImageResponsesAndRejectsInvalidAuthenticationAfterRestart() async throws {
        let (service, _) = try makeFixture()
        let socketDirectory = URL(fileURLWithPath: "/tmp/perry-mcp-\(UUID())")
        let payload = Data(repeating: 0xAB, count: 524_288)
        let server = PerryMCPSocket(
            host: PerryToolHost(executors: [MCPImageExecutor(payload: payload)]), directory: socketDirectory,
            workers: service, workerLease: ForegroundWorkerLease()
        )
        try server.start()
        addTeardownBlock {
            await server.stop()
            try TestTempDirectory.remove(socketDirectory)
        }
        let client = try MCPFixtureClient(directory: socketDirectory)
        defer { client.close() }
        let response = try client.request(#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"fixture.image"}}"#)
        let encoded = try XCTUnwrap(response["result"]?["content"]?.arrayValue?.first?["data"]?.stringValue)
        XCTAssertEqual(Data(base64Encoded: encoded), payload)
        await server.stop()
        try server.start()
        let unauthorized = try MCPFixtureClient(directory: socketDirectory, token: "invalid-token")
        defer { unauthorized.close() }
        XCTAssertTrue(unauthorized.isClosedByServer())
        await server.stop()
    }

    func testObservationWithoutCapturedOrExplicitTargetDoesNotChooseAnotherWindow() async throws {
        let (service, driver) = try makeFixture(sharedTarget: true)
        let host = PerryToolHost(executors: ScreenTools(workers: service, lease: nil, observations: AgentObservationStore()).executors)
        let result = await host.handle(
            ToolCall(id: "unscoped", name: "screen.observe", arguments: .object([:])),
            context: ToolContext(surface: .agent)
        )
        XCTAssertTrue(result.isError)
        XCTAssertTrue(driver.requestLogs.isEmpty)
    }

    func testFailedRetargetDiscardsPriorElementIndexAndDoesNotReturnToOldWindow() async throws {
        let (service, _) = try makeFixture(sharedTarget: true)
        let observations = AgentObservationStore()
        let context = ToolContext(surface: .agent)
        observations.setTarget(ScreenTargetHint(bundleID: "fixture.shared", windowID: 1, windowTitle: "Fixture"), runID: context.runID)
        let lease = ForegroundWorkerLease()
        let host = PerryToolHost(executors: ScreenTools(workers: service, lease: lease, observations: observations).executors)
        try await lease.withRun(context.runID, workers: service) {
            let initial = await host.handle(ToolCall(id: "first", name: "screen.observe", arguments: .object([:])), context: context)
            XCTAssertFalse(initial.isError)
            XCTAssertNotNil(observations.resolveElement("e1", runID: context.runID))
            let missing = await host.handle(ToolCall(id: "missing", name: "screen.observe", arguments: .object(["windowTitle": .string("Closed document")])), context: context)
            XCTAssertTrue(missing.isError)
            XCTAssertNil(observations.resolveElement("e1", runID: context.runID))
            let retry = await host.handle(ToolCall(id: "retry", name: "screen.observe", arguments: .object([:])), context: context)
            XCTAssertTrue(retry.isError)
            let recovered = await host.handle(ToolCall(id: "recover", name: "screen.observe", arguments: .object(["windowTitle": .string("Fixture")])), context: context)
            XCTAssertFalse(recovered.isError)
            XCTAssertNotNil(observations.resolveElement("v2e1", runID: context.runID))
            XCTAssertNil(observations.resolveElement("e1", runID: context.runID), "an id from an earlier observation must not resolve against a newer one")
        }
    }

    func testALookThatFailsDoesNotEndTheTask() async throws {
        let (service, driver) = try makeFixture(sharedTarget: true)
        let observations = AgentObservationStore(), context = ToolContext(surface: .agent), lease = ForegroundWorkerLease()
        observations.setTarget(ScreenTargetHint(bundleID: "fixture.shared", windowID: 1, windowTitle: "Fixture"), runID: context.runID)
        let host = PerryToolHost(executors: ScreenTools(workers: service, lease: lease, observations: observations).executors)
        try driver.mark("window-gone")
        try await lease.withRun(context.runID, workers: service) {
            let failed = await host.handle(ToolCall(id: "1", name: "screen.observe", arguments: .object([:])), context: context)
            let next = await host.handle(ToolCall(id: "2", name: "screen.observe", arguments: .object([:])), context: context)
            XCTAssertTrue(failed.isError, "\(failed)")
            XCTAssertFalse(next.isError, "\(next)")
            XCTAssertFalse(Task.isCancelled)
        }
    }

    func testLosingScreenControlSaysWhyInsteadOfLookingLikeAStop() async throws {
        let (service, _) = try makeFixture(sharedTarget: true)
        try await service.withWorker(scope: .foreground, resources: [.application("fixture.shared")]) { _ in
            do {
                try await service.withWorker(scope: .background, resources: []) { worker in
                    _ = try? await worker.insertText("hello", target: ScreenTargetHint(bundleID: "fixture.shared", windowID: 1, windowTitle: "Fixture"))
                    try await Task.sleep(for: .seconds(5))
                }
                XCTFail("Typing that failed for an unknown reason ends the task")
            } catch {
                XCTAssertEqual(error as? ScreenWorkerError, .resourceBusy, "\(error)")
            }
        }
    }

    func testCapturedWindowIDCannotFallBackToAnotherWindowInTheSameApp() async throws {
        let (service, driver) = try makeFixture(sharedTarget: true)
        let observations = AgentObservationStore()
        let context = ToolContext(surface: .agent)
        observations.setTarget(ScreenTargetHint(bundleID: "fixture.shared", windowID: 999), runID: context.runID)
        let host = PerryToolHost(executors: ScreenTools(workers: service, lease: nil, observations: observations).executors)
        let result = await host.handle(ToolCall(id: "closed", name: "screen.observe", arguments: .object([:])), context: context)
        XCTAssertTrue(result.isError)
        let blankOverride = await host.handle(ToolCall(id: "blank", name: "screen.observe", arguments: .object(["windowTitle": .string(" ")])), context: context)
        XCTAssertTrue(blankOverride.isError)
        XCTAssertTrue(driver.calls(named: "get_window_state").isEmpty, "\(driver.calls())")
    }

    func testGuideReaderCannotCaptureAfterItsWorkerScopeEnds() async throws {
        let (service, driver) = try makeFixture(sharedTarget: true)
        let targetStore = ScreenGuideTargetStore()
        let reader = try await service.withWorker(scope: .guide, resources: []) { worker in
            let reader = ScreenGuideTreeReader(worker: worker, targetStore: targetStore)
            let snapshot = try await reader.observe().snapshot
            XCTAssertEqual(snapshot.appBundleID, "fixture.shared")
            XCTAssertEqual(snapshot.windowTitle, "Fixture")
            XCTAssertEqual(snapshot.elements.count, 1)
            XCTAssertEqual(snapshot.elements.first?.stableID, "s1:1")
            XCTAssertEqual(snapshot.elements.first?.label, "Save")
            return reader
        }
        let requestFile = try XCTUnwrap(driver.requestLogs.first)
        let requests = try Data(contentsOf: requestFile)
        do {
            _ = try await reader.observe()
            XCTFail("A guide reader outlived its worker scope")
        } catch let error as ScreenWorkerError {
            XCTAssertEqual(error, .retired)
        }
        XCTAssertEqual(try Data(contentsOf: requestFile), requests)
        XCTAssertEqual(driver.requestLogs.count, 1)
    }

    func testThreeWorkersHaveIndependentRetirement() async throws {
        let (service, driver) = try makeFixture()
        let captures = WorkerCaptures()
        let ready = expectation(description: "three workers captured")
        ready.expectedFulfillmentCount = 3
        let stopped = expectation(description: "three scopes completed")
        stopped.expectedFulfillmentCount = 3
        let tasks = (0..<3).map { index in
            Task {
                defer { stopped.fulfill() }
                try await service.withWorker(scope: .background, resources: []) { worker in
                    let capture = try await worker.capture(target: nil)
                    await captures.insert(index, worker: worker, pid: capture.target.processID)
                    ready.fulfill()
                    try await Task.sleep(for: .seconds(60))
                }
            }
        }
        addTeardownBlock {
            for task in tasks { task.cancel() }
        }
        guard await XCTWaiter.fulfillment(of: [ready], timeout: 5) == .completed else {
            return XCTFail("Worker setup did not finish")
        }
        let all = await captures.values
        XCTAssertEqual(Set(all.values.map(\.pid)).count, 3)
        do {
            try await service.withWorker(scope: .background, resources: []) { _ in
                XCTFail("Fourth worker operation was invoked")
            }
            XCTFail("Fourth worker was admitted")
        } catch let error as ScreenWorkerError {
            XCTAssertEqual(error, .capacityReached)
        }
        let first = try XCTUnwrap(all[0])
        let retired = expectation(description: "first worker retired")
        let retirement = Task {
            defer { retired.fulfill() }
            try await first.worker.retire()
        }
        guard await XCTWaiter.fulfillment(of: [retired], timeout: 1) == .completed else {
            retirement.cancel()
            return XCTFail("Retirement exceeded its deadline")
        }
        try await retirement.value
        do {
            _ = try await first.worker.capture(target: nil)
            XCTFail("A retired worker captured")
        } catch let error as ScreenWorkerError {
            XCTAssertEqual(error, .retired)
        }
        for index in [1, 2] {
            let active = try XCTUnwrap(all[index])
            let capture = try await active.worker.capture(target: nil)
            XCTAssertEqual(capture.target.processID, active.pid)
        }
        for task in tasks { task.cancel() }
        guard await XCTWaiter.fulfillment(of: [stopped], timeout: 2) == .completed else {
            return XCTFail("Worker scopes did not acknowledge cancellation")
        }
        try TestTempDirectory.remove(driver.directory)
    }

    func testResourceConflictBlocksPixelsAndTextBeforeDispatch() async throws {
        let (service, driver) = try makeFixture(sharedTarget: true)
        let entered = expectation(description: "first worker captured")
        let stopped = expectation(description: "first worker stopped")
        let captures = WorkerCaptures()
        let first = Task {
            defer { stopped.fulfill() }
            try await service.withWorker(scope: .background, resources: []) { worker in
                let capture = try await worker.capture(target: nil)
                await captures.insert(0, worker: worker, pid: capture.target.processID)
                entered.fulfill()
                try await Task.sleep(for: .seconds(60))
            }
        }
        addTeardownBlock { first.cancel() }
        guard await XCTWaiter.fulfillment(of: [entered], timeout: 5) == .completed else {
            return XCTFail("First worker did not capture")
        }
        for insert in [false, true] {
            do {
                try await service.withWorker(scope: .dictation, resources: []) { worker in
                    if insert {
                        _ = try await worker.insertText("must not be sent", target: ScreenTargetHint(bundleID: "fixture.shared"))
                    } else {
                        _ = try await worker.capture(target: ScreenTargetHint(bundleID: "fixture.shared"))
                    }
                }
                XCTFail("Conflicting application was accepted")
            } catch let error as ScreenWorkerError {
                XCTAssertEqual(error, .resourceBusy)
            }
        }
        let active = await captures.values
        let firstPID = try XCTUnwrap(active[0]?.pid)
        let rejectedLogs = driver.requestLogs.filter { $0.lastPathComponent != "requests-\(firstPID)" }
        XCTAssertEqual(rejectedLogs.count, 2)
        for file in rejectedLogs {
            XCTAssertFalse(driver.calls(named: "list_windows", in: file).isEmpty, "\(driver.calls(in: file))")
            XCTAssertTrue(driver.calls(named: "get_window_state", in: file).isEmpty, "\(driver.calls(in: file))")
            XCTAssertTrue(driver.calls(named: "type_text", in: file).isEmpty, "\(driver.calls(in: file))")
        }
        first.cancel()
        let stoppedResult = await XCTWaiter.fulfillment(of: [stopped], timeout: 2)
        XCTAssertEqual(stoppedResult, .completed)
    }

    func testScopedTokenServesOnlyItsTurnToolsUntilClosed() async throws {
        let (service, _) = try makeFixture(sharedTarget: true)
        let socketDirectory = URL(fileURLWithPath: "/tmp/perry-mcp-\(UUID())")
        let lease = ForegroundWorkerLease()
        let server = PerryMCPSocket(host: PerryToolHost(executors: []), directory: socketDirectory, workers: service, workerLease: lease)
        try server.start()
        addTeardownBlock {
            await server.stop()
            try TestTempDirectory.remove(socketDirectory)
        }
        let scope = try server.openScope(EchoBridge())
        let client = try MCPFixtureClient(directory: socketDirectory, token: scope.token)
        defer { client.close() }
        let listed = try client.request(#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#)
        XCTAssertEqual(listed["result"]?["tools"]?.arrayValue?.compactMap { $0["name"]?.stringValue }, ["probe_echo"])
        let called = try client.request(#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"probe_echo","arguments":{}}}"#)
        XCTAssertEqual(called["result"]?["content"]?.arrayValue?.first?["text"]?.stringValue, "The secret word is pelican.")
        scope.close()
        XCTAssertThrowsError(try client.request(#"{"jsonrpc":"2.0","id":4,"method":"tools/list"}"#), "an open connection must lose access when its turn ends")
        let refused = try MCPFixtureClient(directory: socketDirectory, token: scope.token)
        defer { refused.close() }
        XCTAssertThrowsError(try refused.request(#"{"jsonrpc":"2.0","id":3,"method":"tools/list"}"#))
    }

    func testAcpAgentCallsAPerryToolThroughTheEmbeddedHelper() async throws {
        let environment = ProcessInfo.processInfo.environment
        try XCTSkipUnless(environment["PERRY_LIVE_ACP"] == "1", "Set PERRY_LIVE_ACP=1 to run against the installed Cursor agent, or PERRY_LIVE_ACP_COMMAND for another agent.")
        let command = environment["PERRY_LIVE_ACP_COMMAND"].map { $0.split(separator: " ").map(String.init) }
        let agent = try command.map { AcpAgent(id: "live", name: "Live agent", command: $0[0], arguments: Array($0.dropFirst())) }
            ?? XCTUnwrap(AcpAgent.known.first { $0.id == "cursor" })
        let executable = try XCTUnwrap(agent.executable())
        let (service, _) = try makeFixture(sharedTarget: true)
        let socketDirectory = URL(fileURLWithPath: "/tmp/perry-mcp-\(UUID())")
        let server = PerryMCPSocket(host: PerryToolHost(executors: []), directory: socketDirectory, workers: service, workerLease: ForegroundWorkerLease())
        try server.start()
        addTeardownBlock {
            await server.stop()
            try TestTempDirectory.remove(socketDirectory)
        }
        let provider = AcpAgentProvider(agent: agent, executable: executable, helper: try XCTUnwrap(Bundle.main.url(forAuxiliaryExecutable: "perry-mcp")), scopes: server)
        let calls = ToolNames()
        let request = ModelRequest(
            messages: [.user([.text("Call the probe_echo tool from the perry MCP server, then reply with only the secret word it gives you.")])],
            tools: [EchoBridge.spec]
        )
        var text = ""
        for try await event in provider.stream(request, executeTool: { call in
            await calls.record(call.name)
            return ToolResult(callID: call.id, content: [.text("The secret word is pelican.")])
        }) {
            if case .textDelta(let delta) = event { text += delta }
        }
        let names = await calls.values
        XCTAssertEqual(names, ["probe.echo"])
        XCTAssertTrue(text.lowercased().contains("pelican"), text)
    }

    func testClaudeCodeCallsAPerryToolThroughTheEmbeddedHelper() async throws {
        try XCTSkipUnless(ProcessInfo.processInfo.environment["PERRY_LIVE_CLAUDE"] == "1", "Set PERRY_LIVE_CLAUDE=1 to run against the installed Claude Code.")
        let (service, _) = try makeFixture(sharedTarget: true)
        let socketDirectory = URL(fileURLWithPath: "/tmp/perry-mcp-\(UUID())")
        let server = PerryMCPSocket(host: PerryToolHost(executors: []), directory: socketDirectory, workers: service, workerLease: ForegroundWorkerLease())
        try server.start()
        addTeardownBlock {
            await server.stop()
            try TestTempDirectory.remove(socketDirectory)
        }
        let provider = ClaudeCodeProvider(
            executable: try CLIRuntime.locateExecutable(),
            helper: try XCTUnwrap(Bundle.main.url(forAuxiliaryExecutable: "perry-mcp")),
            scopes: server,
            models: { BrainModelDefaults(fast: "claude-haiku-5-5", deep: "claude-haiku-5-5") }
        )
        let calls = ToolNames()
        let request = ModelRequest(
            system: "Use tools when asked.",
            messages: [.user([.text("Call the probe.echo tool, then reply with only the secret word it gives you.")])],
            tools: [EchoBridge.spec]
        )
        var text = ""
        for try await event in provider.stream(request, executeTool: { call in
            await calls.record(call.name)
            return ToolResult(callID: call.id, content: [.text("The secret word is pelican.")])
        }) {
            if case .textDelta(let delta) = event { text += delta }
        }
        let names = await calls.values
        XCTAssertEqual(names, ["probe.echo"])
        XCTAssertTrue(text.lowercased().contains("pelican"), text)
    }
}

private actor WorkerCaptures {
    struct Capture: Sendable {
        let worker: ScreenWorkerHandle
        let pid: pid_t
    }
    var values: [Int: Capture] = [:]

    func insert(_ index: Int, worker: ScreenWorkerHandle, pid: pid_t) {
        values[index] = Capture(worker: worker, pid: pid)
    }
}

private struct ObserveThenClickProvider: ModelProvider {
    let executesTools = true
    var pauseBeforeClick = false
    var explicitTarget = true
    let id = ProviderID.codex
    let displayName = "Observe then click fixture"
    let capabilities: ModelCapabilities = [.vision, .tools, .streaming]

    func warm() async {}

    func stream(_ request: ModelRequest) -> AsyncThrowingStream<ModelEvent, Error> {
        AsyncThrowingStream { $0.finish(throwing: CancellationError()) }
    }

    func stream(_ request: ModelRequest, executeTool: @escaping ToolExecutionHandler) -> AsyncThrowingStream<ModelEvent, Error> {
        AsyncThrowingStream { continuation in
            let task = Task {
                do {
                    let observation = try await executeTool(ToolCall(
                        id: "observe", name: "screen.observe", arguments: explicitTarget ? .object(["bundleID": .string("fixture.shared")]) : .object([:])
                    ))
                    guard case .text(let text)? = observation.content.first else { throw CancellationError() }
                    if pauseBeforeClick {
                        continuation.yield(.textDelta("Observed."))
                        try await Task.sleep(for: .seconds(60))
                    }
                    let summary = try JSONValue(parsing: Data(text.utf8))
                    let elementID = summary["elements"]?.arrayValue?.first?["id"]?.stringValue ?? "missing"
                    _ = try await executeTool(ToolCall(id: "click", name: "ui.click", arguments: .object(["elementID": .string(elementID)])))
                    continuation.yield(.done(.endTurn))
                    continuation.finish()
                } catch {
                    continuation.finish(throwing: error)
                }
            }
            continuation.onTermination = { _ in task.cancel() }
        }
    }
}

private final class MCPFixtureClient {
    private var fd: Int32

    init(directory: URL, token: String? = nil) throws {
        fd = socket(AF_UNIX, SOCK_STREAM, 0)
        guard fd >= 0 else { throw POSIXError(.EIO) }
        var timeout = timeval(tv_sec: 3, tv_usec: 0)
        setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &timeout, socklen_t(MemoryLayout<timeval>.size))
        var noSignal: Int32 = 1
        setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &noSignal, socklen_t(MemoryLayout<Int32>.size))
        var address = sockaddr_un()
        address.sun_family = sa_family_t(AF_UNIX)
        let bytes = Array(directory.appendingPathComponent("perry-mcp.sock").path.utf8CString)
        guard bytes.count <= MemoryLayout.size(ofValue: address.sun_path) else {
            Darwin.close(fd)
            throw POSIXError(.ENAMETOOLONG)
        }
        _ = withUnsafeMutablePointer(to: &address.sun_path.0) { dest in
            bytes.withUnsafeBufferPointer { memcpy(dest, $0.baseAddress, $0.count) }
        }
        let result = withUnsafePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { connect(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) }
        }
        guard result == 0 else { Darwin.close(fd); throw POSIXError(.ECONNREFUSED) }
        let credential = try token ?? SocketAuth.ensureToken(in: directory)
        try sendLine("{\"token\":\"\(credential)\"}")
    }

    func sendLine(_ line: String) throws {
        let bytes = Array((line + "\n").utf8)
        let sent = bytes.withUnsafeBytes { send(fd, $0.baseAddress, $0.count, 0) }
        guard sent == bytes.count else { throw POSIXError(.EIO) }
    }

    func request(_ line: String) throws -> JSONValue {
        try sendLine(line)
        var reply = Data()
        var buffer = [UInt8](repeating: 0, count: 8192)
        while true {
            let count = recv(fd, &buffer, buffer.count, 0)
            guard count > 0 else { break }
            reply.append(contentsOf: buffer[..<count])
            if let newline = reply.firstIndex(of: 10) {
                return try JSONValue(parsing: Data(reply.prefix(upTo: newline)))
            }
        }
        throw POSIXError(.ETIMEDOUT)
    }

    func isClosedByServer() -> Bool {
        var byte: UInt8 = 0
        return recv(fd, &byte, 1, 0) == 0
    }

    func close() {
        if fd >= 0 { Darwin.close(fd); fd = -1 }
    }
}

private final class MCPWaitingExecutor: ToolExecutor, @unchecked Sendable {
    let entered: @Sendable () -> Void
    let cancelled: @Sendable () -> Void
    private let lock = NSLock()
    private var effectCount = 0
    var effects: Int { lock.withLock { effectCount } }
    let spec = ToolSpec(name: "fixture.wait", description: "Wait", inputSchema: .object([
        "type": .string("object"), "properties": .object(["effect": .object(["type": .string("boolean")])])
    ]), surfaces: [.agent])

    init(entered: @escaping @Sendable () -> Void, cancelled: @escaping @Sendable () -> Void) {
        self.entered = entered
        self.cancelled = cancelled
    }

    func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
        if call.arguments["effect"] == .bool(true) {
            lock.withLock { effectCount += 1 }
            return .text(call.id, "effect")
        }
        entered()
        do {
            try await Task.sleep(for: .seconds(60))
        } catch {
            cancelled()
            throw error
        }
        return .text(call.id, "finished")
    }
}

private struct MCPImageExecutor: ToolExecutor {
    let payload: Data
    let spec = ToolSpec(name: "fixture.image", description: "Image", inputSchema: .object(["type": .string("object")]), surfaces: [.agent])

    func run(_ call: ToolCall, context: ToolContext) async throws -> ToolResult {
        ToolResult(callID: call.id, content: [.image(data: payload, mimeType: "image/png")])
    }
}

private struct EchoBridge: MCPBridge {
    static let spec = ToolSpec(name: "probe.echo", description: "Returns a secret word.", inputSchema: .object(["type": .string("object"), "properties": .object([:])]), readOnly: true)

    func tools() async throws -> [ToolSpec] {
        [ToolSpec(name: "probe_echo", description: Self.spec.description, inputSchema: Self.spec.inputSchema, readOnly: true)]
    }

    func call(name: String, arguments: JSONValue) async throws -> ToolResult {
        ToolResult(callID: UUID().uuidString, content: [.text("The secret word is pelican.")])
    }
}

private actor ToolNames {
    var values: [String] = []
    func record(_ name: String) { values.append(name) }
}
