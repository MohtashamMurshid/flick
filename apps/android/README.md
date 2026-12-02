# Flick for Android

Flick runs on Android 8.0 (API 26) or later, on phones and tablets. It uses Kotlin, Jetpack Compose, and Media3 (ExoPlayer) and targets Android 17 (API 37). Build it from source; there is no Play Store release. The launcher icon and the Android TV banner are vector copies of the Flick brand artwork. [Brand icon](../../packages/brand/flick-app-icon.svg)

Use **On This Device → Add Videos** to pick videos with the system file picker. Flick keeps read access to each one and lists it with a frame as its thumbnail; the file stays where it is, and **Remove from Flick** only takes it off the list. A file manager or gallery can also hand a video to Flick with **Open with** or **Share**, and Flick plays it at once. It is listed too when the other app lets Flick keep access. Tap a video to play it and resume from the last saved position. Media3's controls seek, change speed, and choose audio and subtitle tracks inside the file. As on YouTube, double-tapping the left or right side of the video goes back or forward 10 seconds, and each further tap on that side while its arc shows adds 10 more. Touch and hold plays at 2× until you let go; a paused video plays while held and pauses again after, and the chosen speed comes back. A single tap shows or hides the controls; on the sides it waits a moment for a second tap. With TalkBack, the video's actions include going back or forward 10 seconds. Leaving the app while a video plays moves it to Picture in Picture; closing that window or leaving while paused stops playback. There is no background audio.

Use **Remote Libraries → Add Server** to enter the server's address and the six-digit code displayed by that Flick. The port defaults to 47117. Bracket an IPv6 address, as in [fd7a:115c:a1e0::1]:47117. For a Tailscale address, connect the phone or tablet to the same tailnet. Flick speaks plain HTTP to the server, so pair over your tailnet or a trusted LAN; the app allows cleartext traffic for that reason. Android 17 asks before an app reaches devices on the local network. Flick asks when you tap **Pair**. If access was refused, the library shows **Allow Access**, which asks again or opens Flick's settings. The token is encrypted with an AES key that stays in Android Keystore and is sent only to that server as a bearer header. Tokens and the local video list are left out of backups. Choose **Pair Again** from the server's menu with a new code if the server rotates its token.

Remote libraries group episodes by show, display server posters when available, and sync resume positions with the server. The player starts with **Original** and can switch to any HLS tier the server advertises, keeping the position. At a transcode tier, a file with several audio tracks gets an audio choice, which the server applies to the stream. The server needs FFmpeg and an H.264 encoder to offer HLS. Media3 and the device's decoders decide what plays at Original; try an HLS tier for a remote file the device cannot open as-is. **Server subtitles** lists the server's sidecar files, and at transcode tiers the file's text tracks too. Flick renders SRT, WebVTT, ASS/SSA, and MicroDVD with a frame-rate line as plain text in the system caption style. Styling and bitmap subtitles are outside the current implementation.

Android TV can install the app: it declares a TV banner and a leanback launcher entry. It has not been tried on a TV or with a remote, and the file picker may be missing there.

## Build and test

Install JDK 17 and the Android SDK command-line tools, then accept the SDK licenses. Gradle downloads the compile SDK and build tools it needs. Run from `apps/android`, with `ANDROID_HOME` pointing at the SDK or `sdk.dir` in `local.properties`.

    ./gradlew :app:assembleDebug :app:testDebugUnitTest :app:lintDebug

The debug APK is `app/build/outputs/apk/debug/app-debug.apk`. The unit tests run on the JVM against real flick-serve JSON captured from a loopback run, with the pairing token and port replaced in the fixtures, and cover pairing errors, URL building, redirects, progress, and subtitle parsing. Others cover the player's tap, double-tap, and hold logic, the speed a hold puts back, and when loading indicators show.

`./gradlew :app:assembleRelease` makes a minified, unsigned release APK. [Releasing](../../docs/RELEASING.md#android-apk) describes signing one.

## Playback verification on an emulator

Create an emulator with an arm64 or x86_64 system image for API 37. Run it without audio and turn off its emulated Wi-Fi, which does not reach the host. With Wi-Fi off, apps use the emulated cellular network, which maps 10.0.2.2 to the host's loopback. If the emulator's own H.264 decoder fails, start it with `-feature -HardwareDecoder`.

    emulator -avd YOUR_AVD -no-window -no-audio -no-snapshot -feature -HardwareDecoder
    adb shell svc wifi disable

Generate a 24-second video and sidecar, then start a local server. Run these commands from the repository root.

    mkdir -p build/android-verification/media
    media=build/android-verification/media
    ffmpeg -hide_banner -loglevel error -f lavfi -i 'testsrc2=size=640x360:rate=30' \
      -f lavfi -i 'anullsrc=channel_layout=stereo:sample_rate=48000' -t 24 \
      -c:v libx264 -pix_fmt yuv420p -c:a aac -movflags +faststart "$media/Flick Test S01E02.mp4"
    printf '1\n00:00:00,500 --> 00:00:20,000\nFlick sidecar subtitle\n' \
      > "$media/Flick Test S01E02.en.srt"

    CARGO_INCREMENTAL=0 cargo run -p flick-serve -- \
      --bind 127.0.0.1:0 --folder "$media" --name 'Flick Android Verification' \
      --no-wake-info --state-dir build/android-verification/state --pair-code

For the audio test, also add an MKV named `Generated Film.mkv` with two audio tracks, the second titled `Commentary`. Install both APKs and grant local network access, or allow it when the app asks.

    adb install -r -t apps/android/app/build/outputs/apk/debug/app-debug.apk
    adb install -r -t apps/android/app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk
    adb shell pm grant org.flickplayer.android android.permission.ACCESS_LOCAL_NETWORK

Set port and code from the server's `listen` and `pair_code` fields. The code is single-use: run `flick-serve --state-dir build/android-verification/state pair-code` for a fresh one before each run.

    adb shell am instrument -w -e class org.flickplayer.android.PlaybackTest \
      -e flickAddress 10.0.2.2:$port -e flickCode $code \
      org.flickplayer.android.test/androidx.test.runner.AndroidJUnitRunner

`PlaybackTest` starts the app muted and drives the real UI through pairing, browsing, Original playback, a sidecar subtitle, a switch to 480p, an audio track at 720p, and local playback with resume. The local test needs one video added first with **Add Videos**: `adb push` a video to `/sdcard/Movies` and pick it in the system file picker. The tests save screenshots in the app's external files folder (`adb pull /sdcard/Android/data/org.flickplayer.android/files/screenshots`), and `adb exec-out screencap -p` captures the live display.

`GestureTest` checks double-tap seeking, touch and hold, taps on the controls, and the accessibility seek actions with injected touches. It needs no server: push a video of at least a minute to `/sdcard/Movies`, find its MediaStore id, and pass its URI. The test opens it with `am start`, which grants the read access.

    adb push 'Flick Test.mp4' /sdcard/Movies/
    adb shell content call --uri content://media --method scan_volume --arg external_primary
    adb shell content query --uri content://media/external/video/media --projection _id:_display_name
    adb shell am instrument -w -e class org.flickplayer.android.GestureTest \
      -e flickVideo content://media/external/video/media/$id \
      org.flickplayer.android.test/androidx.test.runner.AndroidJUnitRunner
