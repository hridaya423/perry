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

    func testWordsStayOutOfAWindowThatCameUpByItself() {
        func window(_ id: Int64?, of app: Int32 = 1) -> ScreenTargetHint { .init(processID: app, windowID: id) }
        let errand = Errand(writesIn: window(20))
        for (front, isOpen, strayed) in [(window(20), true, false), (window(20, of: 2), false, true), (window(30, of: 2), true, true), (window(30, of: 2), false, true), (window(30), true, true),
                                         (window(30), false, false), (window(10), false, true), (window(nil), true, false)] {
            XCTAssertEqual(errand.hasStrayed(to: front) { _ in isOpen }, strayed, "\(front) with the first window \(isOpen ? "open" : "gone")")
        }
        for (receipt, strayed) in [("Opened an app.", true), ("Typed “Dear Sam”.", true), ("Clicked New.", false), ("Pressed cmd+n.", false)] {
            var errand = errand
            errand.did(receipt)
            XCTAssertEqual(errand.hasStrayed(to: window(30)) { _ in true }, strayed, "after \(receipt)")
        }
    }

    func testAHeldTaskIsNotFinished() {
        let store = AgentObservationStore(), run = UUID()
        store.begin("open Clock and start the stopwatch", for: .vision, runID: run)
        store.setTarget(.init(bundleID: "com.apple.clock"), runID: run)
        store.did("Opened Clock.", runID: run)
        XCTAssertNotNil(store.markFinished(callID: "1", text: "Opened Clock.", afterActing: true, runID: run))
        XCTAssertNil(store.finishedText(callID: "1", runID: run))
        XCTAssertNil(store.markFinished(callID: "2", text: "The stopwatch is running.", afterActing: true, runID: run))
        XCTAssertEqual(store.finishedText(callID: "2", runID: run), "The stopwatch is running.")
    }

    func testWhatWasDoneWhileTheUserWasTalkingIsNotAskedForAgain() {
        for (early, inRun) in [(["Opened Safari.", "Opened Hacker News."], []), (["Opened Safari."], ["Opened news.ycombinator.com in Safari."])] {
            let store = AgentObservationStore(), run = UUID()
            store.begin("Open Safari and then go to hacker news, click past and scroll down", for: .vision, already: early, runID: run)
            for receipt in inRun + ["Scrolled down."] { store.did(receipt, runID: run) }
            XCTAssertNil(store.doubt("Clicked past. Scrolled down.", runID: run))
            XCTAssertNotNil(store.doubt("Scrolled down.", runID: run))
        }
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

    func testStepsThatKeptFailingWaitUntilTheWindowShowsSomethingNew() {
        var errand = Errand(request: "make a folder called Q2 and open it")
        func turn(_ receipt: String, look: String) -> Bool {
            errand.did(receipt)
            let isUnchanged = errand.isGoingRound(look)
            return errand.progress("Done: " + receipt, isError: false, isUnchanged: isUnchanged) != .fine && errand.warned()
        }
        let pause = OnePlan.Step.spot(Spot("click 512,740")!)
        XCTAssertFalse(turn("Clicked at 512, 740.", look: "recording"))
        XCTAssertFalse(turn("Clicked at 512, 740.", look: "recording"))
        XCTAssertFalse(errand.bars([pause]))
        XCTAssertTrue((1...3).map { _ in turn("Clicked at 512, 740.", look: "recording") }.contains(true))
        XCTAssertTrue(errand.bars([pause]))
        XCTAssertFalse(errand.bars([pause, .press("Folders")]), "Something new comes with it")
        _ = turn("Clicked Folders.", look: "all folders")
        XCTAssertFalse(errand.bars([pause]))
    }

    func testAWrongColourOrSwitchKeepsTheTaskOpen() {
        let line = "draw a line and make it blue"
        XCTAssertNotNil(objection(line, done: ["Clicked Line.", "Clicked red."], say: "I drew a blue line."))
        XCTAssertNil(objection(line, done: ["Clicked Line.", "Clicked blue 0433FF."], say: "I drew a blue line."))
        XCTAssertNil(objection("search for red shoes", done: ["Searched for “red shoes”.", "Clicked Black Friday deals this week."], say: "Here are red shoes."))
        XCTAssertNotNil(objection("turn on the grid", done: ["Clicked Show Grid. (It is now off.)"], say: "The grid is on."))
        XCTAssertNil(objection("turn on the grid", done: ["Clicked Show Grid. (It is now on.)"], say: "The grid is on."))
        XCTAssertNil(objection("switch off the grid", done: ["Clicked Show Grid. (It is now off.)"], say: "The grid is off."))
    }

    func testAMissedClickPressesOnlyTheOneHarmlessThingBesideIt() {
        let window = CGRect(x: 0, y: 0, width: 800, height: 600)
        func control(_ label: String, _ x: CGFloat, role: String = "AXButton", width: CGFloat = 60) -> VerifiedControl { .init(id: label, role: role, label: label, value: nil, enabled: true, frame: CGRect(x: x, y: 100, width: width, height: 24)) }
        let spot = CGPoint(x: 90, y: 112)
        XCTAssertEqual(SpotRunner.beside(spot, among: [control("Done", 104), control("Share", 300)], in: window)?.label, "Done")
        for others in [[control("Delete", 104)], [control("Close", 104)], [control("Done", 104), control("Back", 20)], [control("Notes", 0, role: "AXTextArea", width: 100), control("Done", 104)], [control("Done", 130)]] {
            XCTAssertNil(SpotRunner.beside(spot, among: others, in: window), "\(others.map(\.label))")
        }
        let toolbar = [control("Share", 80), control("Archive", 300), control("Reply", 400), control("Reply", 500)]
        XCTAssertEqual(SpotRunner.missed("the archive button", at: spot, among: toolbar)?.label, "Archive", "it says it means another one")
        for right in ["Share", "Reply", "red circle"] { XCTAssertNil(SpotRunner.missed(right, at: spot, among: toolbar), right) }
    }

    func testAWebAddressIsToldFromAFileOrAnApp() {
        for text in ["x.com", "news.ycombinator.com/newest", "https://example.org/a?b=c", "shop.localhost", "localhost:8080/a", "claude.ai", "192.168.1.1", "10.0.0.2:8080/status", "http://printer/setup"] { XCTAssertNotNil(AppTools.webAddress(text), text) }
        for text in ["Safari", "Report.pdf", "notes.txt", "Notes 2.0", "1.2.3", "com.apple.Notes", "budget.numbers", "my browser"] { XCTAssertNil(AppTools.webAddress(text), text) }
        XCTAssertNotNil(AppTools.app(called: "my browser"))
        let source = URL(filePath: "/Projects/River/report.txt")
        let other = URL(filePath: "/Archive/River/report.txt")
        for request in ["Copy /Projects/River/report.txt into Notes", "Open /Projects/River/report.txt in Code and paste it"] {
            let reference = FileFinder.Reference(request)
            XCTAssertEqual(reference?.matches(source), true)
            XCTAssertEqual(reference?.matches(other), false)
        }
        let spoken = FileFinder.Reference("Open the River folder, go to report dot txt and paste it into Mail")
        XCTAssertEqual(spoken?.matches(source), true)
        XCTAssertEqual(spoken?.matches(URL(filePath: "/Projects/Hill/report.txt")), false)
        XCTAssertNil(FileFinder.Reference("Open report.txt and budget.txt"))
        XCTAssertNil(FileFinder.Reference("Open claude.ai and email me@example.com"))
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

    func testSearchesThatAllFindNothingAreNoticed() {
        func vain(_ request: String, _ looks: [(String, String)]) -> [Bool] {
            var errand = Errand(request: request)
            return looks.map { word, look in
                errand.did("Searched for “\(word)”.")
                errand.did("Pressed Return.")
                _ = errand.isGoingRound(look)
                return !errand.vainNow.isEmpty
            }
        }
        func none(_ word: String) -> (String, String) { (word, "Search = \(word)\n0 results\n/search?q=\(word.replacing(" ", with: "+"))") }
        let words = ["dentist", "dental check", "teeth", "clinic"]
        XCTAssertEqual(vain("Is there an email about my check-up?", words.map(none)), [false, false, true, true])
        XCTAssertEqual(vain("Are Dentist, Dental check, Teeth or Clinic in here?", words.map(none)), [false, false, false, false])
        XCTAssertEqual(vain("Find it", words.enumerated().map { ($1, "Search = \($1)\n\($0 + 1) results") }), [false, false, false, false])
        XCTAssertEqual(vain("List some fruit", words.indices.map { (words[$0], words[...$0].joined(separator: "\n")) }), [false, false, false, false])
    }

    func testWhatToLeaveAloneIsNotAJob() {
        for request in ["Paste it and email it to a@example.org, actually don’t email it",
                        "OK, don't send it", "Send it, wait, cancel that", "Okay, write a draft",
                        "Please text Pat, but leave it as a draft"] {
            XCTAssertFalse(Leave.wasAsked(.send, title: "Send", request: request), request)
        }
        XCTAssertTrue(Leave.wasAsked(.send, title: "Send", request: "Paste it and email it to a@example.org"))
        let address = "a@example.org"
        func field(_ label: String, _ value: String) -> VerifiedControl {
            .init(id: label, role: "AXTextField", label: label, value: value, enabled: true, frame: .zero)
        }
        let to = field("To", address), other = "b@example.org"
        XCTAssertEqual(Leave.recipients([to, field("Cc", "")], requested: address), .confirmed)
        for fields in [[field("To", other), field("Subject", address)], [to, field("Bcc:", other)], [to, field("Cc", other)]] {
            XCTAssertEqual(Leave.recipients(fields, requested: address), .different)
        }
        XCTAssertEqual(Leave.recipients([field("Message", address)], requested: address), .unknown)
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

    func testANameThoughtUpWhileTheUserWasTalkingGetsItsCapitals() {
        let request = "Make a folder called Wild Goose, a playlist called Très Chill, and a file called notes. Email Bob's Bobcats."
        for (typed, meant) in [("wild goose", "Wild Goose"), ("tres chill", "Très Chill"), ("notes", "notes"), ("Wild goose", "Wild goose"), ("bobcat", "bobcat"), ("make", "make"), ("ild goose", "ild goose")] {
            XCTAssertEqual(Errand.asSaid(typed, in: request), meant)
        }
        XCTAssertEqual(Errand.asSaid("wild goose", in: "Write Wild Goose in lower case"), "wild goose")
    }

    func testAPosterIsNotAPost() {
        XCTAssertFalse(PreparedText.isSensitive("Flyers & Posters"))
        for label in ["Post", "Post reply", "Posting"] { XCTAssertTrue(PreparedText.isSensitive(label), label) }
    }

    func testACopyOrMoveNeverWritesOverAFile() async throws {
        let folder = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString), context = ToolContext(surface: .agent, runID: UUID())
        defer { try? FileManager.default.removeItem(at: folder) }
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        for name in ["a to b.txt", "kept.txt", "one.pdf"] { try Data(name.utf8).write(to: folder.appending(path: name)) }
        let file = folder.appending(path: "kept.txt").resolvingSymlinksInPath()
        let request = try XCTUnwrap(FileFinder.Reference("Open \(file.path) in TextEdit"))
        let found = await FileFinder.Lookup(request).result.value
        let original = try XCTUnwrap(found)
        XCTAssertTrue(original.isCurrent)
        try Data("kept.txt".utf8).write(to: file, options: .atomic)
        XCTAssertFalse(original.isCurrent)
        func run(_ text: String) async throws { _ = try await XCTUnwrap(FileStep(text), text).run(in: folder, context: context, asked: "") }
        for step in ["copy file a to b.txt to kept", "move file one.pdf to kept.txt", "bin file kept.txt"] {
            do { try await run(step); XCTFail(step) } catch is NamedStepsTool.Stopped {}
        }
        XCTAssertEqual(try String(contentsOf: folder.appending(path: "kept.txt"), encoding: .utf8), "kept.txt")
        for step in ["copy file a to b.txt to kept 2", "rename file kept.txt to Kept.txt", "move file \(folder.path)/*.pdf to \(folder.path)/Bills"] { try await run(step) }
        XCTAssertEqual(try FileManager.default.subpathsOfDirectory(atPath: folder.path).sorted(), ["Bills", "Bills/one.pdf", "Kept.txt", "a to b.txt", "kept 2.txt"])
    }

    func testNothingIsDeletedThatTheUserDidNotAskToLose() {
        let plain = Errand(request: "Make a new presentation and put Our Year as the title")
        XCTAssertNotNil(plain.objection(toRemovingIn: nil))
        XCTAssertNotNil(plain.objection(toRemovingIn: "AXOutline"))
        XCTAssertNil(plain.objection(toRemovingIn: "AXTextField"), "In a field the key only takes out letters")
        XCTAssertNil(Errand(request: "Delete the second slide").objection(toRemovingIn: nil))
        for (step, isMade) in [("Chose File > New.", true), ("Pressed cmd+n. (No name changed.)", true), ("Clicked Create.", true), ("Chose File > New Finder Window.", false), ("Pressed cmd+shift+n.", false), ("Clicked Budget.", false)] {
            var errand = plain
            errand.newestWindow = 40
            errand.did(step)
            XCTAssertEqual(errand.isOwn(41), isMade, step)
            XCTAssertFalse(errand.isOwn(40), "that one was there before")
            if isMade { errand.keep(own: 41) }
            errand.did("Double-clicked at 306, 506.")
            XCTAssertEqual(errand.isOwn(41), isMade, "a double-click in it opens nothing")
            errand.did("Opened Budget.numbers.")
            XCTAssertFalse(errand.isOwn(42), "a file of the user's")
        }
        for key in ["delete", "cmd+backspace", "forward delete"] { XCTAssertEqual(Keys.parse(key)?.removes, true, key) }
        for key in ["cmd+z", "return", "x"] { XCTAssertEqual(Keys.parse(key)?.removes, false, key) }
        for command in ["Move to Bin", "Move to Trash", "Empty Bin…", "Delete", "Remove from Sidebar"] { XCTAssertTrue(NamedStepsTool.removes(command), command) }
        XCTAssertTrue(Leave.undoes("Remove from Liked Songs: Harbour", done: ["Clicked at 820, 672. (That is “Save to Liked Songs: Harbour”.)"]))
        XCTAssertFalse(Leave.undoes("Remove from Liked Songs: Harbour", done: ["Clicked Play Harbour.", "Clicked at 1, 2. (That is “Save to Liked Songs: Tide”.)"]), "the user's own")
    }
}
