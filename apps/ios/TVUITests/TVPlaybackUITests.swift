import XCTest

/// Drives the Apple TV app with the Siri Remote, as a viewer would: pairs with
/// a loopback flick-serve, browses its library, and plays an episode.
final class TVPlaybackUITests: XCTestCase {
    private let remote = XCUIRemote.shared

    override func setUpWithError() throws {
        continueAfterFailure = false
    }

    @MainActor func testPairBrowseAndPlayRemoteVideo() throws {
        let environment = ProcessInfo.processInfo.environment
        let address = try XCTUnwrap(environment["FLICK_UI_ADDRESS"], "Use the loopback validation setup in README.md.")
        let code = try XCTUnwrap(environment["FLICK_UI_CODE"])
        let app = XCUIApplication()
        // The app mutes its player under the null audio device, as desktop tests do.
        app.launchEnvironment["FLICK_AUDIO"] = "null"
        app.launch()

        let add = app.buttons["add-server"].firstMatch
        XCTAssertTrue(add.waitForExistence(timeout: 20), app.debugDescription)
        attachScreenshot("tv-home")
        focus(add, in: app)
        remote.press(.select)

        let addressField = app.textFields["server-address"]
        XCTAssertTrue(addressField.waitForExistence(timeout: 10), app.debugDescription)
        enter(address, into: addressField, in: app)
        enter(code, into: app.textFields["pairing-code"], in: app)
        attachScreenshot("tv-pairing")
        let pair = app.buttons["pair-server"]
        XCTAssertTrue(pair.waitForExistence(timeout: 5), app.debugDescription)
        XCTAssertTrue(pair.isEnabled, "Pair stays disabled until the address and a six-digit code are entered.\n\(app.debugDescription)")
        focus(pair, in: app)
        remote.press(.select)

        // An episode no other test has played, so it starts from the
        // beginning and the captures below show its clock advancing.
        let episode = app.buttons.matching(identifier: "remote-video")
            .matching(NSPredicate(format: "label CONTAINS %@", "S01E03")).firstMatch
        XCTAssertTrue(episode.waitForExistence(timeout: 30), app.debugDescription)
        XCTAssertTrue(app.staticTexts["Flick Test"].exists, app.debugDescription)
        attachScreenshot("tv-library")
        focus(episode, in: app)
        remote.press(.select)

        let opening = app.descendants(matching: .any)["opening-video"].firstMatch
        let failed = app.descendants(matching: .any)["playback-error"].firstMatch
        sleep(1)
        XCTAssertTrue(opening.waitForNonExistence(timeout: 30), app.debugDescription)
        XCTAssertFalse(failed.exists, app.debugDescription)
        sleep(3)
        attachScreenshot("tv-playing")
        // A press of the touch surface shows the transport bar and its time.
        remote.press(.down)
        sleep(1)
        attachScreenshot("tv-transport-bar")
        sleep(4)
        attachScreenshot("tv-playing-later")
        XCTAssertFalse(failed.exists, app.debugDescription)
        // Menu closes the player and returns to the library.
        remote.press(.menu)
        sleep(1)
        if !episode.waitForExistence(timeout: 3) { remote.press(.menu) }
        XCTAssertTrue(episode.waitForExistence(timeout: 10), app.debugDescription)
        attachScreenshot("tv-library-after")
    }

    /// Moves focus to `element` with the remote's arrows: down and right
    /// through the screen, then back up and left.
    @MainActor private func focus(_ element: XCUIElement, in app: XCUIApplication,
                                  file: StaticString = #filePath, line: UInt = #line) {
        let sweep: [XCUIRemote.Button] = [.down, .down, .down, .right, .right, .right,
                                          .up, .up, .up, .up, .left, .left, .left, .left]
        if element.hasFocus { return }
        for button in sweep {
            remote.press(button)
            usleep(400_000)
            if element.hasFocus { return }
        }
        XCTFail("Could not move focus to \(element).\n\(app.debugDescription)", file: file, line: line)
    }

    /// Opens the on-screen keyboard for `field`, types `text`, and closes it.
    @MainActor private func enter(_ text: String, into field: XCUIElement, in app: XCUIApplication,
                                  file: StaticString = #filePath, line: UInt = #line) {
        XCTAssertTrue(field.waitForExistence(timeout: 5), app.debugDescription, file: file, line: line)
        focus(field, in: app, file: file, line: line)
        remote.press(.select)
        _ = app.keyboards.firstMatch.waitForExistence(timeout: 5)
        sleep(1)
        app.typeText(text)
        attachScreenshot("tv-keyboard-\(field.identifier)")
        // Menu leaves the full-screen keyboard, keeping what was typed.
        remote.press(.menu)
        _ = field.waitForExistence(timeout: 5)
        sleep(1)
        XCTAssertEqual(field.value as? String, text, app.debugDescription, file: file, line: line)
    }

    @MainActor private func attachScreenshot(_ name: String) {
        let screenshot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        screenshot.name = name
        screenshot.lifetime = .keepAlways
        add(screenshot)
    }
}
