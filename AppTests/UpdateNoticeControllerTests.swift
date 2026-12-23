import XCTest
@testable import Perry

@MainActor
final class UpdateNoticeControllerTests: XCTestCase {
    func testUpdaterConfigurationRequiresHTTPSAndAnEdDSAPublicKey() {
        let key = Data(repeating: 7, count: 32).base64EncodedString()
        let configuration = PerryUpdaterConfiguration(info: [
            "SUFeedURL": "https://updates.perry.example/appcast.xml",
            "SUPublicEDKey": key,
        ])

        XCTAssertEqual(configuration?.feedURL.absoluteString, "https://updates.perry.example/appcast.xml")
        XCTAssertEqual(configuration?.publicKey, Data(repeating: 7, count: 32))
        XCTAssertNil(PerryUpdaterConfiguration(info: [
            "SUFeedURL": "http://updates.perry.example/appcast.xml",
            "SUPublicEDKey": key,
        ]))
        XCTAssertNil(PerryUpdaterConfiguration(info: [
            "SUFeedURL": "https://updates.perry.example/appcast.xml",
            "SUPublicEDKey": Data(repeating: 7, count: 31).base64EncodedString(),
        ]))
    }
}
