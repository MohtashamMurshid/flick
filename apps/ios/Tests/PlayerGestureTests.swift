#if os(iOS)
import XCTest
@testable import Flick

final class PlayerGestureTests: XCTestCase {
    func testOnlyTheOuterSidesSeek() {
        XCTAssertEqual(SeekRun.direction(atX: 0, width: 400), .backward)
        XCTAssertEqual(SeekRun.direction(atX: 139, width: 400), .backward)
        XCTAssertNil(SeekRun.direction(atX: 141, width: 400))
        XCTAssertNil(SeekRun.direction(atX: 200, width: 400))
        XCTAssertNil(SeekRun.direction(atX: 259, width: 400))
        XCTAssertEqual(SeekRun.direction(atX: 261, width: 400), .forward)
        XCTAssertEqual(SeekRun.direction(atX: 400, width: 400), .forward)
        XCTAssertNil(SeekRun.direction(atX: 0, width: 0))
    }

    func testTapsOnTheSameSideAddUp() {
        var run = SeekRun()
        XCTAssertEqual(run.tap(.forward, position: 30, duration: 120), 40)
        XCTAssertEqual(run.seconds, 10)
        // The player may not have reached 40 yet; the run builds on its target.
        XCTAssertEqual(run.tap(.forward, position: 31, duration: 120), 50)
        XCTAssertEqual(run.tap(.forward, position: 33, duration: 120), 60)
        XCTAssertEqual(run.seconds, 30)
        XCTAssertEqual(run.direction, .forward)
    }

    func testTheOtherSideStartsAFreshCountFromTheTarget() {
        var run = SeekRun()
        _ = run.tap(.forward, position: 30, duration: 120)
        _ = run.tap(.forward, position: 30, duration: 120)
        XCTAssertEqual(run.tap(.backward, position: 32, duration: 120), 40)
        XCTAssertEqual(run.seconds, 10)
        XCTAssertEqual(run.direction, .backward)
    }

    func testSeeksStayWithinTheVideo() {
        var back = SeekRun()
        XCTAssertEqual(back.tap(.backward, position: 4, duration: 120), 0)
        XCTAssertEqual(back.tap(.backward, position: 0, duration: 120), 0)
        XCTAssertEqual(back.seconds, 20)

        var forward = SeekRun()
        XCTAssertEqual(forward.tap(.forward, position: 115, duration: 120), 120)
        XCTAssertEqual(forward.tap(.forward, position: 118, duration: 120), 120)

        var unknownLength = SeekRun()
        XCTAssertEqual(unknownLength.tap(.forward, position: 115, duration: nil), 125)
    }

    func testHoldPlaysAtTwiceAndRestoresTheExactRate() {
        var hold = HoldSpeed()
        XCTAssertEqual(hold.begin(currentRate: 1.25), 2)
        XCTAssertTrue(hold.isHolding)
        XCTAssertNil(hold.begin(currentRate: 2), "A second press while held changes nothing")
        XCTAssertEqual(hold.end(currentRate: 2), 1.25)
        XCTAssertFalse(hold.isHolding)
        XCTAssertNil(hold.end(currentRate: 1.25), "Release without a hold changes nothing")
    }

    func testHoldIgnoresAPausedVideo() {
        var hold = HoldSpeed()
        XCTAssertNil(hold.begin(currentRate: 0))
        XCTAssertFalse(hold.isHolding)
    }

    func testHoldLeavesARateSomethingElseChanged() {
        var hold = HoldSpeed()
        XCTAssertEqual(hold.begin(currentRate: 1), 2)
        // Playback ended or was paused while held.
        XCTAssertNil(hold.end(currentRate: 0))
        XCTAssertFalse(hold.isHolding)
    }

    func testOpeningIndicatorWaitsThenStaysLongEnoughToRead() {
        let start = ContinuousClock.now
        func at(_ ms: Int) -> ContinuousClock.Instant { start + .milliseconds(ms) }

        // Opening that finishes within 300 ms never shows it.
        var quick = OpeningDelay()
        XCTAssertFalse(quick.update(busy: true, now: at(0)))
        XCTAssertEqual(quick.nextChange, at(300))
        XCTAssertFalse(quick.update(busy: true, now: at(299)))
        XCTAssertFalse(quick.update(busy: false, now: at(299)))
        XCTAssertNil(quick.nextChange)

        // Slower opening shows it at 300 ms and keeps it for 400 ms.
        var slow = OpeningDelay()
        XCTAssertFalse(slow.update(busy: true, now: at(0)))
        XCTAssertTrue(slow.update(busy: true, now: at(300)))
        XCTAssertNil(slow.nextChange)
        XCTAssertTrue(slow.update(busy: false, now: at(350)))
        XCTAssertEqual(slow.nextChange, at(700))
        XCTAssertTrue(slow.update(busy: false, now: at(699)))
        XCTAssertFalse(slow.update(busy: false, now: at(700)))
        XCTAssertNil(slow.nextChange)

        // Opening that outlasts the minimum hides as soon as it's done.
        var long = OpeningDelay()
        _ = long.update(busy: true, now: at(0))
        XCTAssertTrue(long.update(busy: true, now: at(300)))
        XCTAssertFalse(long.update(busy: false, now: at(2_000)))

        // Opening again while still shown keeps it up without a gap.
        var again = OpeningDelay()
        _ = again.update(busy: true, now: at(0))
        _ = again.update(busy: true, now: at(300))
        XCTAssertTrue(again.update(busy: false, now: at(400)))
        XCTAssertTrue(again.update(busy: true, now: at(500)))
        XCTAssertTrue(again.update(busy: true, now: at(900)))
    }
}
#endif
