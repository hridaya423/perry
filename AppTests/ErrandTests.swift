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

    func testOnePartIsNeverSecondGuessed() {
        XCTAssertNil(objection("My eyes are struggling, make everything on screen a bit bigger", done: ["Chose View > Zoom In.", "Chose View > Zoom In."], say: "It's bigger now."))
        XCTAssertNil(objection("make the writing bigger", done: ["Chose View > Zoom In."], say: "Done."))
        XCTAssertNil(objection("", done: [], say: "Done."))
    }

    func testAPromiseIsNotAnEnding() {
        XCTAssertNotNil(objection("start a new slideshow", done: ["Clicked Create."], say: "I’ll add two slides to the new slideshow."))
        XCTAssertFalse(Errand.isPromise("I added two slides."))
    }

    func testAnAnswerHasToBeReadFirst() {
        let question = "Go to the applications folder and then tell me whether Chess is in there"
        XCTAssertNotNil(objection(question, done: ["Selected Applications."], say: "Finder is open to Applications, and Chess is in there."))
        XCTAssertNil(objection("what's eighteen percent of 240", done: ["Clicked Equals."], say: "18% of 240 is 43.2."))
        XCTAssertFalse(Errand.wantsAnswer("Can you turn this note blue"))
        XCTAssertFalse(Errand.wantsAnswer("Could you show me the memory side of things"))
        XCTAssertTrue(Errand.wantsAnswer("What's hogging the most memory at the minute?"))
    }

    func testAMissingPartHoldsTheTaskOpenEveryTime() {
        var errand = Errand(request: "Start a new slideshow, any basic theme, and then add two more slides to it", done: ["Clicked New Document."])
        XCTAssertTrue(errand.objection(to: "I started a new slideshow.", afterActing: true)?.contains("any basic theme") == true)
        errand.done += ["Selected Basic.", "Clicked Create."]
        XCTAssertTrue(errand.objection(to: "I started a new slideshow.", afterActing: true)?.contains("add two more slides") == true)
        errand.done += ["Selected Basic."]
        for _ in 0..<2 { XCTAssertNotNil(errand.objection(to: "I started a new slideshow.", afterActing: true)) }
        XCTAssertNil(errand.objection(to: "I started a new slideshow.", afterActing: true), "It can't go on forever")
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

    func testALengthTheUserAskedForIsKept() {
        XCTAssertEqual(Errand.length(asked: "write a two thousand word short story"), 2000)
        XCTAssertEqual(Errand.length(asked: "a 2,000-word essay please"), 2000)
        XCTAssertNil(Errand.length(asked: "write five words"))
        XCTAssertNil(Errand.length(asked: "make a new document"))
        var errand = Errand(request: "write a two hundred word story", seesPictures: true, done: ["Typed “Once”."], typed: [Array(repeating: "word", count: 90).joined(separator: " ")])
        XCTAssertTrue(errand.objection(to: "The story is written.", afterActing: true)?.contains("200 words, and only 90") == true)
        errand.typed.append(Array(repeating: "more", count: 100).joined(separator: " "))
        XCTAssertNil(errand.objection(to: "The story is written.", afterActing: true))
        XCTAssertEqual(WriteTool.receipt("Milk and eggs"), "Typed “Milk and eggs”.")
        let long = WriteTool.receipt("Once " + Array(repeating: "more", count: 100).joined(separator: " ") + " ended")
        XCTAssertTrue(long.hasPrefix("Typed all 102 words, from “Once more") && long.hasSuffix("more ended”."), long)
    }

    func testAPictureSaysHowLongAfterTheLastStepItWasTaken() {
        let store = AgentObservationStore(), run = UUID()
        store.begin("open Clock", seesPictures: true, runID: run)
        XCTAssertNil(store.age(runID: run), "nothing has been done yet")
        store.did("Opened Clock.", runID: run)
        XCTAssertEqual(store.age(at: .now + .milliseconds(1240), runID: run), "1.2 s after your last step")
        XCTAssertEqual(store.age(at: .now - .seconds(3), runID: run), "0.0 s after your last step")
    }

    func testReadingTheSameWindowKeepsThePictureTheModelWasSent() {
        let store = AgentObservationStore(), run = UUID(), size = CGSize(width: 1600, height: 900)
        store.setTarget(.init(bundleID: "org.blenderfoundation.blender", windowID: 7), runID: run)
        store.store(.init(index: ElementIndex(elements: []), window: nil, screenshotData: Data([1]), imageSize: size), runID: run)
        store.setTarget(.init(bundleID: "org.blenderfoundation.blender", windowID: 7), runID: run)
        XCTAssertEqual(store.snapshot(runID: run)?.imageSize, size)
        XCTAssertEqual(store.snapshot(runID: run)?.liveDropped, true, "what it shows may have changed")
        store.setTarget(.init(bundleID: "org.blenderfoundation.blender", windowID: 8), runID: run)
        XCTAssertNil(store.snapshot(runID: run), "another window")
    }

    func testPressingByNameKeepsThePictureTheModelWasGiven() {
        let store = AgentObservationStore(), run = UUID()
        func window(_ id: Int64, width: Double = 800) -> ScreenWindowTarget {
            .init(bundleID: "com.apple.finder", processID: 1, windowID: id, connectionGeneration: 0, sessionID: "s", title: "Files", x: 0, y: 0, width: width, height: 600, zIndex: nil, isOnScreen: true, isOnCurrentSpace: true)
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

    func testPerryDoesSpotsAndKeysItself() {
        func step(_ fields: [String: JSONValue]) -> JSONValue { .object(fields) }
        let spot = step(["action": .string("click"), "x": .number(420), "y": .number(300)])
        let key = step(["action": .string("key"), "key": .string("Return")]), search = step(["action": .string("key"), "key": .string("F3")])
        let type = step(["action": .string("type"), "text": .string("UV Sphere")])
        XCTAssertEqual(UIStepsExecutor.native([spot, key, search, type, step(["action": .string("doubleclick"), "x": .number(4), "y": .number(3)])]),
                       [.spot(CGPoint(x: 420, y: 300)), .keys([.key("return"), .key("f3"), .type("UV Sphere")]), .spot(CGPoint(x: 4, y: 3), clicks: 2)])
        XCTAssertNil(UIStepsExecutor.native([step(["action": .string("click"), "elementID": .string("3:12")])]))
        XCTAssertEqual(UIStepsExecutor.native([spot, step(["action": .string("scroll"), "direction": .string("down")])]),
                       [.spot(CGPoint(x: 420, y: 300)), .scroll(nil, .init(direction: .down, lines: 3))])
        XCTAssertEqual(UIStepsExecutor.native([step(["action": .string("scroll"), "direction": .string("up"), "amount": .number(400), "x": .number(9), "y": .number(8)])]),
                       [.scroll(CGPoint(x: 9, y: 8), .init(direction: .up, lines: 10))])
        XCTAssertNil(UIStepsExecutor.native([step(["action": .string("scroll")])]))
        XCTAssertEqual(UIStepsExecutor.native([step(["action": .string("click"), "x": .number(1), "y": .number(1), "modifiers": .array([.string("shift")])])]),
                       [.spot(CGPoint(x: 1, y: 1), held: .maskShift)])
        XCTAssertNil(UIStepsExecutor.native([step(["action": .string("click"), "x": .number(1), "y": .number(1), "modifiers": .array([.string("hyper")])])]))
        XCTAssertNil(UIStepsExecutor.native([step(["action": .string("type"), "text": .string("Tea"), "x": .number(1), "y": .number(1)])]))
    }

    func testOnlyAClickJustBeforePutsTheCursorSomewhere() {
        var errand = Errand(request: "Put twelve in there")
        XCTAssertFalse(errand.hasJustClicked)
        errand.did("Clicked at 470, 350.")
        XCTAssertTrue(errand.hasJustClicked)
        errand.did("Pressed tab.")
        XCTAssertFalse(errand.hasJustClicked)
    }

    func testGoingBackAndForthIsNoticed() {
        var errand = Errand(request: "label the ports Preheat and Cook")
        XCTAssertEqual(["Preheat", "Cook", "Preheat", "Preheat", "Cook", "Preheat"].map { errand.isGoingRound($0) }, [false, false, false, false, false, true])
        XCTAssertFalse(errand.isGoingRound("Something new"))
    }

    func testCopyingBetweenTwoWindowsIsNotGoingRound() {
        var errand = Errand()
        for word in ["one", "two", "three", "four", "five"] {
            XCTAssertFalse(errand.isGoingRound("the list"))
            errand.typed.append(word)
            XCTAssertFalse(errand.isGoingRound("the form with \(errand.typed)"))
        }
    }

    func testTheSameResultAgainAndAgainEndsTheTask() {
        var errand = Errand()
        func search(_ words: String) -> Errand.Progress { errand.progress("Done: Searched for “\(words)”.\n\n", isError: false, isUnchanged: false) }
        XCTAssertEqual(["Austin", "Austin, Texas", "Austin", "Austin, Texas"].map(search), [.fine, .fine, .fine, .fine])
        XCTAssertEqual([search("Austin"), search("Austin, Texas"), search("Austin")], [.stuck, .stuck, .hopeless])

        errand = Errand()
        XCTAssertEqual((1...5).map { errand.progress("Done: Searched for “word \($0)”.", isError: false, isUnchanged: false) }, Array(repeating: .fine, count: 5))
        XCTAssertEqual((1...6).map { _ in errand.progress("Done: Clicked Next.", isError: false, isUnchanged: false) }, Array(repeating: .fine, count: 6))
        XCTAssertEqual((1...5).map { _ in errand.progress("Nothing was done.", isError: true, isUnchanged: false) }, [.fine, .fine, .stuck, .stuck, .hopeless])

        errand = Errand(request: "make a shortcut")
        func type(_ words: String) -> Errand.Progress { errand.progress("Done: Clicked at 8, \(Int.random(in: 1...900)). Typed “\(words)”.", isError: false, isUnchanged: false) }
        XCTAssertEqual((1...6).map { _ in type("Yes") }, Array(repeating: .fine, count: 6))
        XCTAssertEqual((1...5).map { _ in type("Ask for a distance and divide it by three") }, [.fine, .fine, .stuck, .stuck, .hopeless])
        errand = Errand(request: "put the same line under each heading")
        XCTAssertEqual((1...5).map { _ in type("Ask for a distance and divide it by three") }, Array(repeating: .fine, count: 5))
    }

    func testDoingTheSameStepsForAWindowAlreadySeenIsNoticed() {
        func progress(_ request: String, _ calls: [(steps: [String], look: String)]) -> [Errand.Progress] {
            var errand = Errand(request: request)
            return calls.map { call in
                call.steps.forEach { errand.did($0) }
                let isUnchanged = errand.isGoingRound(call.look)
                return errand.progress("Done: " + call.steps.joined(separator: " "), isError: false, isUnchanged: isUnchanged)
            }
        }
        // Each new game has a new number, so no two windows are the same.
        let games = (1...5).flatMap { game in [(steps: ["Pressed cmd+n."], look: "New game"), (steps: ["Clicked at \(480 + game), 18, and nothing visible changed."], look: "Game \(game)")] }
        XCTAssertEqual(progress("Start a two-player game", games).firstIndex(of: .repeating), 5)
        XCTAssertEqual(progress("Start a two-player game", games).last, .hopeless)

        XCTAssertEqual(progress("Turn it up", (1...6).map { (["Clicked Louder."], "Volume \($0)") }), Array(repeating: .fine, count: 6))
        XCTAssertEqual(progress("Find the recipe", ["soup", "bread", "cake", "tart", "stew"].map { (["Clicked at 900, 400."], $0) }), Array(repeating: .fine, count: 5))
        XCTAssertEqual(progress("Click it five times", (1...5).map { (["Clicked at 90, 40."], "Score \($0)") }), Array(repeating: .fine, count: 5))
        XCTAssertEqual(progress("Set the prices", [1.5, 1.6, 1.7, 1.8].map { (["Typed “\($0)”. (No name changed, as with colour.)"], "Prices") }).filter { $0 == .repeating }, [])
    }

    func testAWindowThatNeverChangesIsNoticed() {
        var errand = Errand(request: "search")
        let blank = WindowEyes.Pixels(rows: 300, bytes: .init(repeating: 200, count: 480 * 300)), full = WindowEyes.Pixels(rows: 300, bytes: .init(repeating: 20, count: 480 * 300))
        XCTAssertEqual([blank, full, blank, blank].map { errand.isGoingRound($0, width: 800, height: 500) }, [false, false, false, true])
    }

    func testOnlyCommandsThatTakeThingsAwayAreHeldBack() {
        for command in ["Move to Bin", "Move to Trash", "Empty Bin…", "Delete", "Remove from Sidebar"] { XCTAssertTrue(NamedStepsTool.removes(command), command) }
        for command in ["Rename", "Move To…", "Tags…", "Undelete", "Empty"] { XCTAssertFalse(NamedStepsTool.removes(command), command) }
        XCTAssertNotNil(Errand(request: "give it a green tag").objection(toRemovingIn: nil))
        XCTAssertNil(Errand(request: "delete that folder").objection(toRemovingIn: nil))
    }

    func testALineInAListIsToldFromAnyOther() {
        let list = "Shopping\n\t•\tmilk\n\t2)\teggs\n- tea\n2024. A year\n1.5 litres"
        func at(_ words: String) -> Bool { CursorText.isListed(list, at: (list as NSString).range(of: words).location) }
        XCTAssertTrue(at("milk"))
        XCTAssertTrue(at("eggs"))
        XCTAssertTrue(at("tea"))
        XCTAssertFalse(at("Shopping"))
        XCTAssertFalse(at("year"))
        XCTAssertFalse(at("litres"))
        XCTAssertFalse(CursorText.isListed("", at: 0))
        XCTAssertFalse(CursorText.isListed("a", at: 9))
    }

    func testASpotLooksTheSameUnderABlinkingCursorButNotUnderSomethingNew() {
        let window = ScreenWindowTarget(bundleID: "app", processID: 1, windowID: 1, connectionGeneration: 0, sessionID: "", title: "", x: 0, y: 0, width: 960, height: 200, zIndex: nil, isOnScreen: true, isOnCurrentSpace: true)
        let old = WindowEyes.Pixels(rows: 100, bytes: Array(repeating: 200, count: 48_000)), point = CGPoint(x: 400, y: 100)
        func changed(_ columns: Range<Int>, _ rows: Range<Int>) -> WindowEyes.Pixels {
            var bytes = old.bytes
            for row in rows { for column in columns { bytes[row * 480 + column] = 0 } }
            return .init(rows: 100, bytes: bytes)
        }
        XCTAssertTrue(changed(200..<201, 45..<55).looksSame(as: old, around: point, in: window))
        XCTAssertTrue(changed(0..<100, 0..<100).looksSame(as: old, around: point, in: window))
        XCTAssertFalse(changed(195..<206, 42..<58).looksSame(as: old, around: point, in: window))
    }

    func testClicksThatGiveNamesWithoutNumbersGoToUIDo() {
        let chooser = "- [0] AXSheet\n - [1] AXButton \"Close\"\n - AXButton (Quick Action)\n - AXStaticText = \"Basic\""
        func click(_ fields: [String: JSONValue]) -> JSONValue { .object(["action": .string("click")].merging(fields) { $1 }) }
        func named(_ steps: JSONValue...) -> [String]? { UIStepsExecutor.namedClicks(steps, in: chooser) }
        XCTAssertEqual(named(click(["elementID": .string("4:Basic")])), ["Basic"])
        XCTAssertEqual(named(click(["elementID": .string("Quick Action")]), click(["elementID": .string("Close")])), ["Quick Action", "Close"])
        XCTAssertNil(named(click(["elementID": .string("Close")])), "it has a number")
        for id in ["4:12", "12", "[3]", "e12", "_NS:72"] { XCTAssertNil(named(click(["elementID": .string(id)])), id) }
        XCTAssertNil(named(click(["elementID": .string("Basic")]), click(["x": .number(4), "y": .number(5)])))
        XCTAssertNil(named(click(["elementID": .string("Basic"), "modifiers": .array([.string("cmd")])])))
        XCTAssertNil(named(click(["action": .string("type"), "elementID": .string("Basic")])))
        XCTAssertNil(named())
    }

    func testAControlCanBeNamedInsteadOfNumbered() {
        let outline = """
        - [0] AXWindow "Untitled" [id=_NS:18 actions=[raise]]
         - [1] AXMenuButton (add) [id=_NS:72 actions=[press]]
         - [2] AXTextArea = "Call Sam" [id=First Text View]
         - [3] AXButton "Copy"
         - [4] AXButton "Copy"
        """
        XCTAssertEqual(LiveRows.row(named: "_NS:72", in: outline), 1)
        XCTAssertEqual(LiveRows.row(named: "Add", in: outline), 1)
        XCTAssertEqual(LiveRows.row(named: "3:Add", in: outline), 1)
        let chooser = "- [0] AXSheet\n - AXStaticText = \"Quick Action\"\n  - [1] AXList [enabled=false]\n   - AXButton (Workflow)\n   - AXButton (Quick Action)"
        XCTAssertEqual(LiveRows.unnumbered("1:quick action", in: chooser), "Quick Action")
        XCTAssertNil(LiveRows.unnumbered("Folder Action", in: chooser))
        XCTAssertEqual(LiveRows.row(named: "First Text View", in: outline), 2)
        XCTAssertNil(LiveRows.row(named: "Copy", in: outline), "two controls have that name")
        XCTAssertEqual(LiveRows.document(2, in: outline), "Call Sam")
        XCTAssertNil(LiveRows.document(1, in: outline))
    }

    func testLongListsSayHowMuchIsMissing() {
        func row(_ id: String) -> VerifiedControl { .init(id: id, role: "AXRow", label: id, value: nil, enabled: true, frame: CGRect(x: 0, y: 0, width: 90, height: 20)) }
        let text = NamedStepsTool.describe([row("1"), row("2")], app: "Activity Monitor", title: "", cells: .init(
            columns: ["Process Name", "Memory"], rows: ["1": ["Maps", "188 MB"], "2": ["Perry", "90 MB"]], total: 512, order: "% CPU, highest first"))
        XCTAssertTrue(text.contains("only 2 of 512, sorted by % CPU, highest first"), text)
    }

    func testReasonsAndArrangementsAreNotJobs() {
        XCTAssertNil(Errand.missing(from: "My eyes are struggling, make everything on screen a bit bigger", done: ["menu View > Zoom In"], say: "Everything is bigger."))
        XCTAssertNil(Errand.missing(from: "Write eggs and oat milk, one under the other", done: ["type eggs oat milk"], say: nil))
        XCTAssertEqual(Errand.missing(from: "Write eggs, and make my heading bold", done: ["type eggs"], say: nil), "make my heading bold")
    }

    func testWhatToLeaveAloneIsNotAJob() {
        XCTAssertNil(Errand.missing(from: "Type hello in a new script, but don't run it", done: ["Typed hello"], say: "Hello is in a new script."))
        XCTAssertEqual(Errand.missing(from: "Type hello, and don't forget the comma", done: ["Typed hello"], say: nil), "don't forget the comma")
    }

    func testANumberTheUserGaveCannotBeDropped() {
        let sheet = "I need a fresh sheet where one cell works out 450 divided by 6 for me"
        XCTAssertEqual(Errand.missing(from: sheet, done: ["Clicked New Document."], say: "I opened a fresh Numbers sheet."), sheet)
        XCTAssertNil(Errand.missing(from: sheet, done: ["Clicked New Document.", "Typed “=450/6”."], say: "The cell works it out."))
        XCTAssertNil(Errand.missing(from: "Add two more slides", done: ["Chose Slide > New Slide."], say: "There are three slides now."))
    }

    func testASumToWorkOutWantsAnAnswer() {
        XCTAssertTrue(Errand.wantsAnswer("Switch it to the scientific one and work out the square root of 1764"))
        XCTAssertFalse(Errand.wantsAnswer("Make a new spreadsheet with 12 and 30 in it"))
    }

    func testAnAnswerGivenBeforeLookingIsHeldEveryTime() {
        var errand = Errand(request: "Go to Applications and tell me whether Chess is there")
        for _ in 0..<2 { XCTAssertNotNil(errand.objection(to: "Chess is in Applications.", afterActing: true)) }
        XCTAssertNil(errand.objection(to: "Chess is in Applications.", afterActing: false))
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

    func testStyleGoesOnTheWordsPerryWrote() {
        func words(_ written: [String], in text: String) -> String? {
            CursorText.written(written, in: text).map { (text as NSString).substring(with: NSRange(location: $0.location, length: $0.length)) }
        }
        XCTAssertEqual(words(["Eggs\n", "Milk"], in: "Eggs\nMilk"), "Eggs\nMilk")
        XCTAssertEqual(words(["🥚 Eggs"], in: "Old 🥚 list\n🥚 Eggs"), "🥚 Eggs")
        XCTAssertNil(words(["Eggs"], in: "Something else"))
        XCTAssertNil(words([], in: "Something else"))
        XCTAssertEqual(["cmd+b", "cmd+i", "cmd+shift+b", "b"].map { Keys.parse($0)?.style }, ["bold", "italic", nil, nil])
    }

    func testAPosterIsNotAPost() {
        XCTAssertFalse(PreparedText.isSensitive("Flyers & Posters"))
        for label in ["Post", "Post reply", "Posting"] { XCTAssertTrue(PreparedText.isSensitive(label), label) }
    }

    func testBusyAppsAreReadOnlyWhenAskedAbout() async throws {
        for goal in ["Something's making the Mac feel sluggish, what's hogging the processor", "What's hogging the most memory at the minute", "Why is my Mac so slow",
                     "How much memory is Safari using", "what's slowing down my computer"] { XCTAssertTrue(BusyApps.isAskedAbout(goal), goal) }
        for goal in ["Show me the memory side of things", "Write a poem in memory of Sam", "Find a slow cooker recipe", "Make this slower"] { XCTAssertFalse(BusyApps.isAskedAbout(goal), goal) }
        let told = try XCTUnwrap(BusyApps.told(" 16.9  81808 WindowServer\n  8.0 1198432 T3 Code Helper (Renderer)\n 12.0 437504 T3 Code\nnonsense\n"))
        XCTAssertTrue(told.contains(": T3 Code 20%, WindowServer 17%"), told)
        XCTAssertNil(BusyApps.told(""))
        let now = await BusyApps.now()
        XCTAssertEqual(now?.contains("Memory: "), true)
    }

    func testAClickThatDidNothingIsNotWorthRepeatingStraightAway() {
        let now = ContinuousClock.now, spot = CGPoint(x: 325, y: 325)
        var errand = Errand()
        XCTAssertFalse(errand.isDead(spot, clicks: 1, at: now))
        errand.missed(spot, clicks: 1, at: now)
        XCTAssertTrue(errand.isDead(CGPoint(x: 328, y: 322), clicks: 1, at: now + .seconds(1)))
        XCTAssertFalse(errand.isDead(spot, clicks: 2, at: now + .seconds(1)))
        XCTAssertFalse(errand.isDead(CGPoint(x: 360, y: 325), clicks: 1, at: now + .seconds(1)))
        XCTAssertFalse(errand.isDead(spot, clicks: 1, at: now + .seconds(5)), "a slow app may have woken up")
        errand.did("Clicked at 325, 325, and nothing visible changed.", at: now)
        XCTAssertTrue(errand.isDead(spot, clicks: 1, at: now + .seconds(1)))
        errand.did("Clicked Choose.", at: now)
        XCTAssertFalse(errand.isDead(spot, clicks: 1, at: now + .seconds(1)), "something else was done since")
    }

    func testNothingIsDeletedThatTheUserDidNotAskToLose() {
        let plain = Errand(request: "Make a new presentation and put Our Year as the title")
        XCTAssertNotNil(plain.objection(toRemovingIn: nil))
        XCTAssertNotNil(plain.objection(toRemovingIn: "AXOutline"))
        XCTAssertNil(plain.objection(toRemovingIn: "AXTextField"), "In a field the key only takes out letters")
        XCTAssertNil(Errand(request: "Delete the second slide").objection(toRemovingIn: nil))
        for key in ["delete", "cmd+backspace", "forward delete"] { XCTAssertEqual(Keys.parse(key)?.removes, true, key) }
        for key in ["cmd+z", "return", "x"] { XCTAssertEqual(Keys.parse(key)?.removes, false, key) }
    }
}
