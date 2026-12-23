import PerryBrain
import XCTest
@testable import Perry

final class ErrandTests: XCTestCase {
    private func objection(_ request: String, done: [String], say: String, afterActing: Bool = true) -> String? {
        var errand = Errand(request: request, done: done)
        return errand.objection(to: say, afterActing: afterActing)
    }

    func testAPartNobodyMentionedKeepsTheTaskOpen() {
        let page = "Can you open up an empty page, write Shopping for Saturday, and make those words bold"
        XCTAssertTrue(objection(page, done: ["Clicked Create."], say: "Created a blank Pages document.")?.contains("write Shopping for Saturday") == true)
        XCTAssertNil(objection(page, done: ["Clicked Create.", "Typed “Shopping for Saturday”.", "Pressed cmd+a.", "Pressed cmd+b."], say: "Your page is ready."))
        XCTAssertNotNil(objection("Switch it to the scientific one and work out the square root of 1764", done: ["Chose View > Scientific."], say: "I switched to Scientific mode."))
        XCTAssertNil(objection("Make a new blank spreadsheet and stick the numbers 12, 30 and 8 down the first column", done: ["Clicked Create.", "Typed “12\n30\n8”."],
                               say: "Created a blank spreadsheet with 12, 30, and 8 entered down the first column."))
    }

    func testEachMissingPartIsAskedAboutOnce() {
        var errand = Errand(request: "Start a new slideshow, any basic theme, and then add two more slides to it", done: ["Clicked New Document."])
        XCTAssertTrue(errand.objection(to: "I started a new slideshow.", afterActing: true)?.contains("any basic theme") == true)
        errand.done += ["Selected Basic.", "Clicked Create."]
        XCTAssertTrue(errand.objection(to: "I started a new slideshow.", afterActing: true)?.contains("add two more slides") == true)
        XCTAssertNil(errand.objection(to: "I started a new slideshow.", afterActing: true), "The model has the last word")
    }

    func testTheUsersWordsAreKept() {
        let errand = Errand(request: "Jot down on a little yellow note that the boiler man comes Tuesday", typed: ["The boiler man\ncomes Tuesday"])
        XCTAssertNotNil(errand.objection(toLosing: "Call Sam about the keys"))
        XCTAssertNil(errand.objection(toLosing: " \n"))
        XCTAssertNil(errand.objection(toLosing: nil))
        XCTAssertNil(errand.objection(toLosing: "boiler man comes"), "Perry typed that itself")
        for request in ["replace this with hello", "delete the second line", "rewrite it so it's friendlier", "turn this into a list"] {
            XCTAssertNil(Errand(request: request).objection(toLosing: "Call Sam about the keys"), request)
        }
    }

    func testAHeldTaskIsNotFinished() {
        let store = AgentObservationStore(), run = UUID()
        store.begin("open Clock and start the stopwatch", seesPictures: true, runID: run)
        store.setTarget(.init(bundleID: "com.apple.clock"), runID: run)
        store.did("Opened Clock.", runID: run)
        XCTAssertNotNil(store.markFinished(callID: "1", text: "Opened Clock.", afterActing: true, runID: run))
        XCTAssertNil(store.finishedText(callID: "1", runID: run))
        XCTAssertNil(store.markFinished(callID: "2", text: "The stopwatch is running.", afterActing: true, runID: run))
        XCTAssertEqual(store.finishedText(callID: "2", runID: run), "The stopwatch is running.")
    }

    func testPressingByNameKeepsThePictureTheModelWasGiven() {
        let store = AgentObservationStore(), run = UUID()
        func window(_ id: Int64, width: Double = 800) -> ScreenWindowTarget {
            .init(bundleID: "com.apple.finder", processID: 1, windowID: id, title: "Files", x: 0, y: 0, width: width, height: 600)
        }
        func press(in window: ScreenWindowTarget) {
            store.prepare(.init(window: window, session: VerifiedAXSession(target: window), callID: "c", values: [:]), runID: run)
            XCTAssertNotNil(store.snapshot(runID: run)?.localPlan)
            XCTAssertTrue(store.consumeWindow(window, runID: run))
            XCTAssertFalse(store.consumeWindow(window, runID: run), "a prepared press is used once")
        }
        store.store(.init(index: ElementIndex(elements: []), window: window(7), screenshotData: Data([1]), windowBoundsAX: CGRect(x: 0, y: 0, width: 800, height: 600), imageSize: CGSize(width: 1600, height: 1200)), runID: run)
        press(in: window(7))
        XCTAssertEqual(store.snapshot(runID: run)?.imageSize?.width, 1600, "the next click takes its pixels from it")
        press(in: window(7, width: 900))
        XCTAssertNil(store.snapshot(runID: run)?.imageSize, "in a window of another size they are somewhere else")
    }

    func testCopyingBetweenTwoWindowsIsNotGoingRound() {
        var errand = Errand()
        for word in ["one", "two", "three", "four", "five"] {
            XCTAssertFalse(errand.isGoingRound("the list"))
            errand.typed.append(word)
            XCTAssertFalse(errand.isGoingRound("the form with \(errand.typed)"))
        }
    }

    func testTheSameResultAgainAndAgainIsNoticed() {
        var errand = Errand()
        func search(_ words: String) -> Errand.Progress { errand.progress("Done: Searched for “\(words)”.\n\n", isError: false, isUnchanged: false) }
        XCTAssertEqual(["Austin", "Austin, Texas", "Austin", "Austin, Texas"].map(search), [.fine, .fine, .fine, .fine])
        XCTAssertEqual([search("Austin"), search("Austin, Texas"), search("Austin")], [.stuck, .stuck, .stuck])

        errand = Errand()
        XCTAssertEqual((1...5).map { errand.progress("Done: Searched for “word \($0)”.", isError: false, isUnchanged: false) }, Array(repeating: .fine, count: 5))
        XCTAssertEqual((1...6).map { _ in errand.progress("Done: Clicked Next.", isError: false, isUnchanged: false) }, Array(repeating: .fine, count: 6))
        XCTAssertEqual((1...5).map { _ in errand.progress("Nothing was done.", isError: true, isUnchanged: false) }, [.fine, .fine, .stuck, .stuck, .stuck])

        errand = Errand(request: "make a shortcut")
        func type(_ words: String) -> Errand.Progress { errand.progress("Done: Clicked at 8, \(Int.random(in: 1...900)). Typed “\(words)”.", isError: false, isUnchanged: false) }
        XCTAssertEqual((1...6).map { _ in type("Yes") }, Array(repeating: .fine, count: 6))
        XCTAssertEqual((1...5).map { _ in type("Ask for a distance and divide it by three") }, [.fine, .fine, .stuck, .stuck, .stuck])
        errand = Errand(request: "put the same line under each heading")
        XCTAssertEqual((1...5).map { _ in type("Ask for a distance and divide it by three") }, Array(repeating: .fine, count: 5))
    }

    func testDoingTheSameStepsForAWindowAlreadySeenIsNoticed() {
        func progress(_ request: String, _ calls: [(steps: [String], look: String)]) -> [Errand.Progress] {
            var errand = Errand(request: request)
            return calls.map { call in
                call.steps.forEach { errand.did($0) }
                errand.typed += call.steps.compactMap { $0.firstMatch(of: #/Typed “(.+)”/#).map { String($0.1) } }
                let isUnchanged = errand.isGoingRound(call.look)
                return errand.progress("Done: " + call.steps.joined(separator: " "), isError: false, isUnchanged: isUnchanged)
            }
        }
        // Each new game has a new number, so no two windows are the same.
        let games = (1...5).flatMap { game in [(steps: ["Pressed cmd+n."], look: "New game"), (steps: ["Clicked at \(480 + game), 18, and nothing visible changed."], look: "Game \(game)")] }
        XCTAssertEqual(progress("Start a two-player game", games).firstIndex(of: .repeating), 5)

        // What to type can say "each" without asking for anything to be done again.
        let toggling = (1...4).map { _ in (steps: ["Clicked at 98, 48.", "Clicked at 100, 95."], look: "Untitled") }
        XCTAssertEqual(progress("Type the pH of each soil sample and put it in blue", [(["Typed “the pH of each soil sample”."], "New")] + toggling).last, .repeating)

        XCTAssertEqual(progress("Turn it up", (1...6).map { (["Clicked Louder."], "Volume \($0)") }), Array(repeating: .fine, count: 6))
        XCTAssertEqual(progress("Find the recipe", ["soup", "bread", "cake", "tart", "stew"].map { (["Clicked at 900, 400."], $0) }), Array(repeating: .fine, count: 5))
        XCTAssertEqual(progress("Click it five times", (1...5).map { (["Clicked at 90, 40."], "Score \($0)") }), Array(repeating: .fine, count: 5))
        XCTAssertEqual(progress("Set the prices", [1.5, 1.6, 1.7, 1.8].map { (["Typed “\($0)”. (No name changed, as with colour.)"], "Prices") }).filter { $0 == .repeating }, [])
    }

    func testWhatToLeaveAloneIsNotAJob() {
        XCTAssertNil(Errand.missing(from: "Type hello in a new script, but don't run it", done: ["Typed hello"], say: "Hello is in a new script."))
        XCTAssertEqual(Errand.missing(from: "Type hello, and don't forget the comma", done: ["Typed hello"], say: nil), "don't forget the comma")
    }

    func testTypingHasToHaveHappened() {
        let said = "I started a blank Pages document and typed “Village Hall Summer Fete” at the top."
        XCTAssertTrue(Errand.claimsUntyped(said, done: ["Clicked New Document."]))
        XCTAssertFalse(Errand.claimsUntyped(said, done: ["Clicked New Document.", "Typed “Village Hall Summer Fete”."]))
        XCTAssertFalse(Errand.claimsUntyped("I opened a blank document.", done: ["Clicked New Document."]))
    }

    func testTheFirstCopyIsAskedAboutWhenPerryTypesAgain() {
        var errand = Errand(request: "Put 12, 30 and 8 in a new spreadsheet")
        errand.typed = ["12\n30\n8"]
        XCTAssertNil(errand.objection(to: "12, 30 and 8 are in.", afterActing: true))
        errand.typed.append("12\n30\n8")
        XCTAssertEqual(errand.objection(to: "12, 30 and 8 are in.", afterActing: true)?.contains("typed twice"), true)
        errand.done = ["Pressed cmd+z."]
        XCTAssertNil(errand.objection(to: "12, 30 and 8 are in.", afterActing: true))
    }

    func testAPosterIsNotAPost() {
        XCTAssertFalse(PreparedText.isSensitive("Flyers & Posters"))
        for label in ["Post", "Post reply", "Posting"] { XCTAssertTrue(PreparedText.isSensitive(label), label) }
    }

    func testNothingIsDeletedThatTheUserDidNotAskToLose() {
        let plain = Errand(request: "Make a new presentation and put Our Year as the title")
        XCTAssertNotNil(plain.objection(toRemovingIn: nil))
        XCTAssertNotNil(plain.objection(toRemovingIn: "AXOutline"))
        XCTAssertNil(plain.objection(toRemovingIn: "AXTextField"), "In a field the key only takes out letters")
        XCTAssertNil(Errand(request: "Delete the second slide").objection(toRemovingIn: nil))
        for key in ["delete", "cmd+backspace", "forward delete"] { XCTAssertEqual(Keys.parse(key)?.removes, true, key) }
        for key in ["cmd+z", "return", "x"] { XCTAssertEqual(Keys.parse(key)?.removes, false, key) }
        for command in ["Move to Bin", "Move to Trash", "Empty Bin…", "Delete", "Remove from Sidebar"] { XCTAssertTrue(NamedStepsTool.removes(command), command) }
    }
}
