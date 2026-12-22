@testable import Perry
import XCTest

final class MenuCommandTests: XCTestCase {
    private func entry(_ path: String, enabled: Bool = true, checked: Bool = false) -> MenuCommand.Entry {
        .init(path: path, isEnabled: enabled, isChecked: checked)
    }

    private var finder: [MenuCommand.Entry] {
        [entry("Finder > Settings…"), entry("Finder > Empty Trash…"), entry("File > New Folder"), entry("File > New Finder Window"), entry("File > Print", enabled: false),
         entry("File > Move to Trash"), entry("Edit > Select All"), entry("View > as Icons"), entry("View > as List", checked: true),
         entry("View > Show Path Bar"), entry("View > Hide Sidebar"), entry("Window > Zoom")]
    }

    private func path(_ goal: String, _ entries: [MenuCommand.Entry]? = nil, app: String = "Finder") -> String? {
        if case .command(let entry)? = MenuCommand.meant(goal, app: app, in: entries ?? finder) { entry.path } else { nil }
    }

    func testACommandIsFoundByItsOwnName() {
        XCTAssertEqual(path("Show the path bar in Finder"), "View > Show Path Bar")
        XCTAssertEqual(path("Hide the sidebar, please."), "View > Hide Sidebar")
        XCTAssertEqual(path("Make a new folder"), "File > New Folder")
        XCTAssertEqual(path("Can you create a new folder?"), "File > New Folder")
        XCTAssertEqual(path("Select all"), "Edit > Select All")
        let calculator = [entry("View > Basic", checked: true), entry("View > Scientific"), entry("Convert > Scientific Notation")]
        XCTAssertEqual(path("Change the calculator to scientific mode", calculator, app: "Calculator"), "View > Scientific")
        XCTAssertEqual(path("Switch to scientific", calculator, app: "Calculator"), "View > Scientific")
        XCTAssertEqual(MenuCommand.meant("Switch it back to basic mode", app: "Calculator", in: calculator), .already("It’s already set to Basic."))
    }

    func testAnythingShortOfTheNameIsLeftAlone() {
        for goal in ["Show the path", "New folder called Taxes", "What does show path bar do?", "Print", "Show the sidebar and the path bar", "Zoom in", "Change my wallpaper to icons"] {
            XCTAssertNil(MenuCommand.meant(goal, app: "Finder", in: finder), goal)
        }
        for goal in ["Empty the trash", "Move to trash"] { XCTAssertNil(MenuCommand.meant(goal, app: "Finder", in: finder), goal) }
        XCTAssertNil(MenuCommand.meant("Close", app: "X", in: [entry("File > Close"), entry("Window > Close")]), "two of the same name")
    }

    func testAColumnSettingIsNotTheTabOfThatName() {
        let monitor = [entry("View > Columns > % CPU", checked: true), entry("View > Columns > Memory", checked: true), entry("View > Dock Icon > Show CPU Usage")]
        for goal in ["Switch to CPU", "Click CPU", "Go to memory", "Press memory"] {
            XCTAssertNil(MenuCommand.meant(goal, app: "Activity Monitor", in: monitor), goal)
        }
    }

    func testWhatIsAlreadySoIsSaid() {
        XCTAssertEqual(MenuCommand.meant("Show the sidebar", app: "Finder", in: finder), .already("The sidebar is already showing."))
        XCTAssertEqual(MenuCommand.meant("Hide the path bar", app: "Finder", in: finder), .already("The path bar is already hidden."))
    }

    func testAModelIsShownOnlyWhatItMayChoose() {
        let list = MenuCommand.listing(finder)
        XCTAssertTrue(list.contains("View: as Icons | as List | Show Path Bar | Hide Sidebar"), list)
        XCTAssertFalse(list.contains("Trash") || list.contains("Print"), list)
        XCTAssertTrue(MenuCommand.listing([entry("View > Use Groups"), entry("View > Group By > Kind", enabled: false)]).hasSuffix("(dimmed until another command turns it on): Kind"))
        XCTAssertLessThan(MenuCommand.listing((0..<900).map { entry("File > Command number \($0)") }).utf8.count, 4500)
        XCTAssertTrue(OnePlan.mayChoose("File > New Folder", for: "make a new folder"))
        XCTAssertFalse(OnePlan.mayChoose("File > New Folder", for: "tidy my desktop"))
        XCTAssertFalse(OnePlan.mayChoose("File > Move to Trash", for: "move it to the trash"))
        XCTAssertTrue(MenuCommand.namesContent("Window > Letter to Sam"))
        XCTAssertFalse(MenuCommand.namesContent("View > Show Path Bar"))
    }

    func testWhatItDidIsToldPlainly() {
        XCTAssertEqual(MenuCommand.told("View > Show Path Bar"), "Showing the path bar.")
        XCTAssertEqual(MenuCommand.told("View > Hide Sidebar"), "Hid the sidebar.")
        XCTAssertEqual(MenuCommand.told("File > Export…"), "Chose Export.")
        XCTAssertTrue(MenuCommand.isHarmless(entry("View > Hide Sidebar")))
        XCTAssertFalse(MenuCommand.isHarmless(entry("File > Close Window")))
    }

    func testAPlanCanUseAMenu() {
        XCTAssertEqual(OnePlan(reply: "menu View > Scientific\nsay It’s in scientific mode.")?.steps, [.menu("View > Scientific")])
        XCTAssertEqual(PlanMemory.recipe(["change", "it"], steps: [.menu("View > Scientific")], say: nil)?.steps, [.init(kind: .menu, name: "View > Scientific")])
    }
}
