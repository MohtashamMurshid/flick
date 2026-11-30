import XCTest

final class PlaybackUITests: XCTestCase {
    override func setUpWithError() throws {
        continueAfterFailure = false
    }

    @MainActor func testPairBrowseAndPlayRemoteVideo() throws {
        let environment = ProcessInfo.processInfo.environment
        let address = try XCTUnwrap(environment["FLICK_UI_ADDRESS"], "Use the loopback validation setup in README.md.")
        let code = try XCTUnwrap(environment["FLICK_UI_CODE"])
        let app = silentApp()
        app.launch()
        app.tabBars.buttons["Remote Libraries"].tap()
        app.buttons["add-server"].tap()
        let addressField = app.textFields["server-address"]
        addressField.tap()
        addressField.typeText(address)
        let codeField = app.textFields["pairing-code"]
        codeField.tap()
        codeField.typeText(code)
        app.buttons["pair-server"].tap()

        let episode = app.buttons.matching(identifier: "remote-video")
            .matching(NSPredicate(format: "label CONTAINS %@", "S01E02")).firstMatch
        XCTAssertTrue(episode.waitForExistence(timeout: 20), app.debugDescription)
        XCTAssertTrue(app.staticTexts["Flick Test"].exists)
        attachScreenshot("remote-library")
        episode.tap()
        assertPlayer(app)
        sleep(3)
        attachScreenshot("remote-original")

        app.buttons["server-subtitles"].tap()
        app.buttons["Flick Test S01E02.en.srt"].tap()
        sleep(1)
        attachScreenshot("remote-subtitles")

        app.buttons["quality"].tap()
        app.buttons["480p"].tap()
        assertPlayer(app)
        sleep(4)
        attachScreenshot("remote-480p")
        app.buttons["close-player"].tap()
        XCTAssertTrue(episode.waitForExistence(timeout: 5))
    }

    @MainActor func testLocalPlaybackAndResume() throws {
        let app = silentApp()
        app.launch()
        let video = app.buttons.matching(identifier: "local-video").firstMatch
        XCTAssertTrue(video.waitForExistence(timeout: 10), "Copy the generated fixture into Documents/Videos before running this test.")
        attachScreenshot("local-library")
        video.tap()
        assertPlayer(app)
        sleep(3)
        attachScreenshot("local-playback")
        app.buttons["close-player"].tap()
        XCTAssertTrue(video.waitForExistence(timeout: 5))
        video.tap()
        assertPlayer(app)
        sleep(1)
        app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.46)).tap()
        attachScreenshot("local-resume")
        app.buttons["close-player"].tap()
    }

    /// The app mutes its player under the null audio device, as desktop tests do.
    @MainActor private func silentApp() -> XCUIApplication {
        let app = XCUIApplication()
        app.launchEnvironment["FLICK_AUDIO"] = "null"
        return app
    }

    @MainActor private func assertPlayer(_ app: XCUIApplication, file: StaticString = #filePath, line: UInt = #line) {
        XCTAssertTrue(app.staticTexts["playing-title"].waitForExistence(timeout: 5), file: file, line: line)
        XCTAssertTrue(app.descendants(matching: .any)["opening-video"].firstMatch.waitForNonExistence(timeout: 30), file: file, line: line)
        XCTAssertFalse(app.staticTexts["Playback failed"].exists, app.debugDescription, file: file, line: line)
    }

    @MainActor private func attachScreenshot(_ name: String) {
        let screenshot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        screenshot.name = name
        screenshot.lifetime = .keepAlways
        add(screenshot)
    }
}
