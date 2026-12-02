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

    /// Double taps on the sides seek, further taps add to the seek, the
    /// middle and AVKit's own buttons keep working, and holding plays at 2×.
    @MainActor func testSideTapsSeekAndHoldingPlaysFaster() throws {
        let app = silentApp()
        // A run of taps ends a second after the last one. XCUITest can take
        // that long between taps, on iPad especially, so give it 3 seconds.
        app.launchEnvironment["FLICK_SEEK_RUN_MS"] = "3000"
        app.launch()
        let item = app.buttons.matching(identifier: "local-video").firstMatch
        XCTAssertTrue(item.waitForExistence(timeout: 10), "Copy the generated fixture into Documents/Videos before running this test.")
        item.tap()
        assertPlayer(app)
        let video = app.otherElements["Video"]
        XCTAssertTrue(video.waitForExistence(timeout: 5))
        let left = video.coordinate(withNormalizedOffset: CGVector(dx: 0.1, dy: 0.35))
        let middle = video.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.35))
        let right = video.coordinate(withNormalizedOffset: CGVector(dx: 0.9, dy: 0.35))
        let playPause = app.buttons["Play/Pause"]

        let back = app.descendants(matching: .any)["seek-backward"]
        let forward = app.descendants(matching: .any)["seek-forward"]

        // While it plays with the controls hidden, a double tap on the left goes back.
        _ = playPause.waitForNonExistence(timeout: 8)
        left.doubleTap()
        XCTAssertTrue(back.exists, "The indicator shows at once")
        XCTAssertEqual(back.label, "10 seconds")
        attachScreenshot("seek-backward-playing")
        XCTAssertTrue(back.waitForNonExistence(timeout: 6), "The indicator leaves once the taps stop")

        // Pause with the system's controls, which then stay up, so positions hold still.
        if !playPause.exists { middle.tap() }
        XCTAssertTrue(playPause.waitForExistence(timeout: 3), "A tap in the middle shows the controls")
        if playPause.label == "Pause" { playPause.tap() }
        XCTAssertTrue(playPause.wait(for: \.label, toEqual: "Play", timeout: 3))

        // A double tap and two more taps on the left go back 30 seconds and
        // stop at the start; the video is 24 seconds long.
        left.doubleTap()
        left.tap()
        left.tap()
        XCTAssertTrue(back.exists, "The indicator shows at once")
        XCTAssertEqual(back.label, "30 seconds")
        XCTAssertTrue(playPause.exists, "Taps on a side don't toggle the controls")
        XCTAssertTrue(back.waitForNonExistence(timeout: 6), "The indicator leaves once the taps stop")
        XCTAssertEqual(position(app, show: middle), 0)

        // A double tap on the right goes forward 10 seconds.
        right.doubleTap()
        XCTAssertTrue(forward.exists, "The indicator shows at once")
        XCTAssertEqual(forward.label, "10 seconds")
        XCTAssertTrue(playPause.exists, "A double tap on a side doesn't toggle the controls")
        attachScreenshot("seek-forward-paused")
        XCTAssertTrue(forward.waitForNonExistence(timeout: 6))
        XCTAssertEqual(position(app, show: middle), 10)

        // The middle stays with the system: a double tap there doesn't seek.
        middle.doubleTap()
        sleep(1)
        XCTAssertFalse(back.exists || forward.exists)
        XCTAssertEqual(position(app, show: middle), 10)

        // A single tap on a side still hides and shows the controls, without seeking.
        if !playPause.exists { middle.tap() }
        XCTAssertTrue(playPause.waitForExistence(timeout: 3))
        right.tap()
        XCTAssertTrue(playPause.waitForNonExistence(timeout: 3), "A single tap on a side hides the controls")
        right.tap()
        XCTAssertTrue(playPause.waitForExistence(timeout: 3), "A single tap on a side shows the controls")
        XCTAssertEqual(position(app, show: middle), 10)

        // AVKit's skip buttons sit inside the side regions and still work.
        app.buttons["Skip Forward"].tap()
        XCTAssertEqual(position(app, show: middle), 20)
        app.buttons["Skip Backward"].tap()
        XCTAssertEqual(position(app, show: middle), 10)

        // Going back 20 seconds from 10 stops at the start.
        left.doubleTap()
        left.tap()
        XCTAssertTrue(back.exists, "The indicator shows at once")
        XCTAssertEqual(back.label, "20 seconds")
        XCTAssertTrue(back.waitForNonExistence(timeout: 6))
        XCTAssertEqual(position(app, show: middle), 0)

        // Holding plays at 2× (about 12 seconds of video in 6), and letting
        // go returns to 1× (about 4 seconds in 4).
        if !playPause.exists { middle.tap() }
        XCTAssertTrue(playPause.waitForExistence(timeout: 3))
        playPause.tap()
        middle.press(forDuration: 6)
        let afterHold = try XCTUnwrap(position(app, show: middle))
        XCTAssertGreaterThanOrEqual(afterHold, 10, "Holding for 6 seconds plays about 12 seconds")
        sleep(4)
        let afterRelease = try XCTUnwrap(position(app, show: middle))
        XCTContext.runActivity(named: "At \(afterHold) s after the hold, \(afterRelease) s 4 seconds later") { _ in }
        XCTAssertLessThanOrEqual(afterRelease - afterHold, 7, "Letting go restores 1×")
        XCTAssertGreaterThanOrEqual(afterRelease - afterHold, 3)
        app.buttons["close-player"].tap()
    }

    /// AVKit's full screen keeps playing the same video, takes the side
    /// gestures, and gives the same playback back when it closes.
    @MainActor func testFullScreenKeepsPlayingWithGestures() throws {
        let app = silentApp()
        app.launch()
        let item = app.buttons.matching(identifier: "local-video").firstMatch
        XCTAssertTrue(item.waitForExistence(timeout: 10), "Copy the generated fixture into Documents/Videos before running this test.")
        item.tap()
        assertPlayer(app)
        // The video element is the whole player inline and the picture in full screen.
        let video = app.otherElements["Video"]
        XCTAssertTrue(video.waitForExistence(timeout: 5))
        let middle = video.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.2))
        let left = video.coordinate(withNormalizedOffset: CGVector(dx: 0.1, dy: 0.2))
        let right = video.coordinate(withNormalizedOffset: CGVector(dx: 0.9, dy: 0.2))
        let playPause = app.buttons["Play/Pause"]
        let title = app.staticTexts["playing-title"]
        let back = app.descendants(matching: .any)["seek-backward"]
        let forward = app.descendants(matching: .any)["seek-forward"]

        // Pause at the start. Paused, AVKit's controls stay up.
        _ = playPause.waitForNonExistence(timeout: 8)
        middle.tap()
        XCTAssertTrue(playPause.waitForExistence(timeout: 3))
        if playPause.label == "Pause" { playPause.tap() }
        XCTAssertTrue(playPause.wait(for: \.label, toEqual: "Play", timeout: 3))
        for _ in 0..<3 { app.buttons["Skip Backward"].tap() }
        XCTAssertEqual(position(app, show: middle), 0)

        // Full screen covers the player screen and shows the same video.
        app.buttons["Fullscreen Button"].tap()
        XCTAssertTrue(title.waitForNonExistence(timeout: 5), "Full screen covers the player screen")
        XCTAssertEqual(position(app, show: middle), 0)

        // Double taps on either side seek there too.
        right.doubleTap()
        XCTAssertTrue(forward.exists, "The indicator shows at once in full screen")
        attachScreenshot("full-screen-seek")
        XCTAssertTrue(forward.waitForNonExistence(timeout: 3))
        XCTAssertEqual(position(app, show: middle), 10)
        left.doubleTap()
        XCTAssertTrue(back.exists, "The indicator shows at once in full screen")
        XCTAssertTrue(back.waitForNonExistence(timeout: 3))
        XCTAssertEqual(position(app, show: middle), 0)

        // It plays in full screen.
        if !playPause.exists { middle.tap() }
        XCTAssertTrue(playPause.waitForExistence(timeout: 3))
        playPause.tap()
        let start = try XCTUnwrap(position(app, show: middle))
        sleep(2)
        let later = try XCTUnwrap(position(app, show: middle))
        XCTAssertGreaterThanOrEqual(later - start, 1, "The video plays in full screen")
        attachScreenshot("full-screen-playing")

        // Closing full screen returns to the same playback, without reopening it.
        // While playing, AVKit hides its controls a few seconds after a tap,
        // so wait for that and bring them back before using them.
        let close = app.buttons["Close Button"]
        _ = close.waitForNonExistence(timeout: 8)
        middle.tap()
        XCTAssertTrue(close.waitForExistence(timeout: 3))
        close.tap()
        XCTAssertTrue(title.waitForExistence(timeout: 5), "Closing full screen shows the player screen again")
        let after = try XCTUnwrap(position(app, show: middle))
        XCTAssertGreaterThanOrEqual(after, later, "Playback carries on from full screen")
        sleep(2)
        XCTAssertGreaterThan(try XCTUnwrap(position(app, show: middle)), after, "The video keeps playing")
        attachScreenshot("full-screen-closed")
        app.buttons["close-player"].tap()
    }

    /// VoiceOver offers the side seeks as actions on the video.
    @MainActor func testVoiceOverOffersSeekActionsOnTheVideo() throws {
        // XCUIDevice.voiceOverService comes with Xcode 27's SDK. CI's older
        // Xcode compiles this test as a skip instead of failing the build.
        #if compiler(>=6.4)
        guard #available(iOS 27.0, *) else { throw XCTSkip("XCUIVoiceOverService needs iOS 27") }
        let app = silentApp()
        app.launch()
        let item = app.buttons.matching(identifier: "local-video").firstMatch
        XCTAssertTrue(item.waitForExistence(timeout: 10), "Copy the generated fixture into Documents/Videos before running this test.")
        item.tap()
        assertPlayer(app)
        let voiceOver = XCUIDevice.shared.voiceOverService
        do {
            try voiceOver.enable()
        } catch {
            throw XCTSkip("VoiceOver could not be turned on: \(error)")
        }
        addTeardownBlock { @MainActor in try? voiceOver.disable() }
        var spoken: [String] = []
        for _ in 0..<6 {
            let utterance = try voiceOver.moveForward().utterance
            spoken.append(utterance)
            if utterance.hasPrefix("Video") { break }
        }
        let video = try XCTUnwrap(spoken.last { $0.hasPrefix("Video") }, "VoiceOver never reached the video: \(spoken)")
        XCTAssertTrue(video.contains("Actions available"), video)
        #else
        throw XCTSkip("XCUIVoiceOverService needs Xcode 27's SDK")
        #endif
    }

    /// The app mutes its player under the null audio device, as desktop tests do.
    @MainActor private func silentApp() -> XCUIApplication {
        let app = XCUIApplication()
        app.launchEnvironment["FLICK_AUDIO"] = "null"
        return app
    }

    @MainActor private func assertPlayer(_ app: XCUIApplication, file: StaticString = #filePath, line: UInt = #line) {
        XCTAssertTrue(app.staticTexts["playing-title"].waitForExistence(timeout: 5), file: file, line: line)
        // "Opening video…" appears only once opening has taken 300 ms, so
        // give it the chance to appear before waiting for it to go.
        let opening = app.descendants(matching: .any)["opening-video"].firstMatch
        _ = opening.waitForExistence(timeout: 0.6)
        XCTAssertTrue(opening.waitForNonExistence(timeout: 30), file: file, line: line)
        XCTAssertFalse(app.staticTexts["Playback failed"].exists, app.debugDescription, file: file, line: line)
    }

    /// The playback position in whole seconds, read from AVKit's elapsed
    /// time. Shows the controls with a tap on `show` if they're hidden. Reads
    /// a snapshot, so controls that hide meanwhile don't fail the test.
    @MainActor private func position(_ app: XCUIApplication, show: XCUICoordinate) -> Int? {
        func elapsed() -> Int? {
            func find(_ element: XCUIElementSnapshot) -> String? {
                if element.identifier == "Elapsed Time" { return element.label }
                for child in element.children {
                    if let label = find(child) { return label }
                }
                return nil
            }
            guard let snapshot = try? app.snapshot(), let label = find(snapshot),
                  let match = label.firstMatch(of: /(\d+):(\d+)/),
                  let minutes = Int(match.1), let seconds = Int(match.2) else { return nil }
            return minutes * 60 + seconds
        }
        if let seconds = elapsed() { return seconds }
        show.tap()
        for _ in 0..<20 {
            if let seconds = elapsed() { return seconds }
            usleep(100_000)
        }
        return nil
    }

    @MainActor private func attachScreenshot(_ name: String) {
        let screenshot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        screenshot.name = name
        screenshot.lifetime = .keepAlways
        add(screenshot)
    }
}
