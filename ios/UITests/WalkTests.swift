import XCTest

/// Walks through the app against a Wickit with made-up prices on this machine (.github/workflows/ios.yml),
/// and leaves a picture of each screen for a person to look at.
final class WalkTests: XCTestCase {
    private let wickit = ProcessInfo.processInfo.environment["WICKIT_URL"] ?? "https://127.0.0.1:8446"
    private let folder = ProcessInfo.processInfo.environment["WICKIT_SHOTS"]
    /// Nothing listens here. Not a low port: WebKit refuses some of those before it tries them.
    private let nowhere = "http://127.0.0.1:8099"

    @MainActor
    private func picture(_ name: String) {
        Thread.sleep(forTimeInterval: 2)
        let shot = XCUIScreen.main.screenshot()
        guard let folder else { return }
        try? shot.pngRepresentation.write(to: URL(fileURLWithPath: folder).appendingPathComponent("\(name).png"))
    }

    @MainActor
    private func there(_ element: XCUIElement, _ what: String) {
        XCTAssert(element.waitForExistence(timeout: 60), what)
    }

    @MainActor
    func test1Unreachable() {
        continueAfterFailure = false
        let app = XCUIApplication()
        // Stands in for an address saved earlier.
        app.launchArguments = ["-server", nowhere]
        app.launch()
        there(app.buttons["Try again"], "No screen for a server that does not answer")
        picture("1-unreachable")
    }

    @MainActor
    func test2FirstRunAndAfter() {
        continueAfterFailure = false
        let app = XCUIApplication()
        app.launch()
        let address = app.textFields["address"]
        there(address, "No address screen on the first run")
        picture("2-connect")

        address.tap()
        address.typeText("\(nowhere)\n")
        let refused = app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'No Wickit answered'"))
        there(refused.firstMatch, "A wrong address was accepted")
        picture("3-wrong-address")

        app.terminate()
        app.launch()
        there(address, "A wrong address was saved")
        address.tap()
        address.typeText("\(wickit)\n")

        let page = app.webViews
        let starting = { (label: String) in
            page.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", label)).firstMatch
        }
        // The first one through Tailscale becomes the owner, as on the NAS.
        there(starting("Continue as"), "No sign-in through Tailscale")
        picture("4-welcome")
        // Whoever cannot sign in there can still go to another server.
        starting("Change server address").tap()
        there(app.buttons["Cancel"], "No way from the sign-in screen to another server")
        app.buttons["Cancel"].tap()
        there(starting("Continue as"), "Cancel did not go back to the sign-in screen")
        starting("Continue as").tap()
        let settings = page.buttons["Settings"].firstMatch
        there(settings, "The charts did not appear")
        picture("5-charts")

        settings.tap()
        there(starting("Server address"), "Settings do not offer the server address")
        picture("6-settings")

        page.buttons.matching(NSPredicate(format: "label CONTAINS 'No notifications in the app'")).firstMatch.tap()
        picture("7-alerts")

        // A download has to reach the share sheet.
        app.terminate()
        app.launch()
        there(settings, "The saved address was not used again")
        settings.tap()
        starting("Backups").tap()
        let download = page.links["Download my data"].firstMatch
        there(download, "No backup to download")
        download.tap()
        there(app.otherElements["ActivityListView"], "The download did not open the share sheet")
        picture("8-download")

        app.terminate()
        app.launch()
        there(settings, "The charts did not come back")
        settings.tap()
        starting("Server address").tap()
        there(app.buttons["Cancel"], "The page could not ask for the address screen")
        picture("9-change")
        app.buttons["Cancel"].tap()
        there(settings, "Cancel did not go back to the charts")
    }
}
