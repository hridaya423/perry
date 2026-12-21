import XCTest
@testable import PerryBrain

final class SteerRouterTests: XCTestCase {
    private typealias Candidate = SteerRouter.Candidate

    private let sheet = Candidate(id: "sheet", goal: "total the spreadsheet of expenses", apps: ["Numbers"],
                                  bundleIDs: ["com.apple.iWork.Numbers"], windowIDs: [1])
    private let mail = Candidate(id: "mail", goal: "draft a reply to Priya", apps: ["Mail"],
                                 bundleIDs: ["com.apple.mail"], windowIDs: [2])
    private let web = Candidate(id: "web", goal: "look up flights to Lisbon", apps: ["Google Chrome"],
                                bundleIDs: ["com.google.Chrome"], windowIDs: [3])

    func testRoutesCorrections() {
        let all = [sheet, mail, web]
        let nothing = SteerRouter.Pointing()
        var pausedSheet = sheet
        pausedSheet.state = .paused
        var finishedMail = mail
        finishedMail.state = .finished
        var secondSheet = sheet
        secondSheet.id = "sheet2"
        secondSheet.windowIDs = [4]

        let table: [(String, [Candidate], SteerRouter.Pointing, Bool, SteerRouter.Route)] = [
            ("no, that column", all, .init(windowIDs: [1]), false, .deliver("sheet")),
            ("no, that column", all, .init(bundleIDs: ["com.apple.mail"]), false, .deliver("mail")),
            ("no, that column", all, nothing, false, .ask(["sheet", "mail", "web"])),
            ("no, that column", [sheet], nothing, false, .deliver("sheet")),
            ("no, that column", [sheet], .init(windowIDs: [99]), false, .deliver("sheet")),
            ("no, in the spreadsheet use March", all, .init(windowIDs: [2]), false, .deliver("sheet")),
            ("actually send that in Chrome instead", all, nothing, false, .deliver("web")),
            ("no, the flights should be in May", all, nothing, false, .deliver("web")),
            ("no, that column", [sheet, secondSheet], .init(bundleIDs: ["com.apple.iWork.Numbers"]), false, .ask(["sheet", "sheet2"])),
            ("no, the other one in Numbers", [sheet, secondSheet], .init(windowIDs: [4]), false, .deliver("sheet2")),
            ("no, that column", [pausedSheet, mail], .init(windowIDs: [1]), false, .unavailable("sheet", .paused)),
            ("no, tell Priya Tuesday", [sheet, finishedMail], nothing, false, .unavailable("mail", .finished)),
            ("no, that column", [sheet, finishedMail], nothing, false, .deliver("sheet")),
            ("no, that column", [finishedMail], nothing, false, .notCorrection),
            ("no, that column", [finishedMail], .init(windowIDs: [2]), false, .unavailable("mail", .finished)),
            ("no, that column", [finishedMail], .init(bundleIDs: ["com.apple.mail"]), false, .notCorrection),
            ("open the spreadsheet of expenses", all, .init(windowIDs: [1]), false, .notCorrection),
            ("what is in that column", all, .init(windowIDs: [1]), false, .notCorrection),
            ("no, is that the right column?", all, .init(windowIDs: [1]), false, .notCorrection),
            ("actually open Safari", [sheet], nothing, false, .notCorrection),
            ("no thanks", [sheet], nothing, false, .notCorrection),
            ("never mind that", [sheet], nothing, false, .notCorrection),
            ("no", [sheet], nothing, false, .notCorrection),
            ("no, that column", [], .init(windowIDs: [1]), false, .notCorrection),
            ("make it blue", [sheet], nothing, true, .deliver("sheet")),
            ("make it blue", all, nothing, true, .ask(["sheet", "mail", "web"])),
            ("make it blue", all, .init(windowIDs: [3]), true, .deliver("web")),
            ("make it blue", [pausedSheet], nothing, true, .unavailable("sheet", .paused)),
        ]
        for (text, candidates, pointing, explicit, expected) in table {
            XCTAssertEqual(
                SteerRouter.route(text, candidates: candidates, pointing: pointing, explicit: explicit), expected,
                "\(text) with \(candidates.map(\.id)) pointing \(pointing)"
            )
        }
    }

    func testAnswersWhichTask() {
        let table: [(String, SteerRouter.Pointing, String?)] = [
            ("the spreadsheet one", .init(), "sheet"),
            ("Mail", .init(), "mail"),
            ("the second one", .init(), "mail"),
            ("that one", .init(windowIDs: [2]), "mail"),
            ("that one", .init(), nil),
            ("open the spreadsheet", .init(), nil),
            ("the fourth one", .init(), nil),
        ]
        for (text, pointing, expected) in table {
            XCTAssertEqual(SteerRouter.answer(text, candidates: [sheet, mail], pointing: pointing), expected, text)
        }
    }
}
