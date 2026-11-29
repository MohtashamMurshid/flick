---
name: flick-ui-check
description: Run the Flick desktop app against a throwaway profile, drive it to a screen or state, and capture real screenshots, even on a Mac with a locked screen or no full Xcode. Covers building, libmpv, settings fixtures, the temporary screenshot driver, capturing by window id, loopback fixture servers, and cleanup. Use whenever a UI change needs to be seen, not just compiled, and record what was seen in docs/VALIDATION.md.
---

# Looking at Flick for real

The other UI skills (`gpui-motion`, `gpui-states`, `flick-break-ui`, `gpui-review-motion`) need captures of the running app. This is how to get them without touching the user's real library or settings.

A capture shows how a state **looks**. It doesn't show how it feels, and nobody clicked anything. Say so in the validation record.

## 1. Build

```sh
cargo build --locked --features runtime-shaders --bin flick   # Mac without full Xcode
cargo build --locked --bin flick                              # with Xcode (shipping configuration)
```

`runtime-shaders` compiles GPUI's Metal shaders at run time. It's for checks, not shipping.

## 2. libmpv

Flick loads libmpv at run time. Use one of:

- **Homebrew:** `brew install mpv`, then `FLICK_MPV_LIBRARY=$(brew --prefix)/lib/libmpv.2.dylib`.
- **IINA's copy, without installing mpv:**
  1. Copy `IINA.app/Contents/Frameworks` from IINA's signed release DMG into a temporary folder.
  2. Delete `libswift_Concurrency.dylib` and `Sparkle.framework` from the copy.
  3. Set `DYLD_LIBRARY_PATH=<dir>` and `FLICK_MPV_LIBRARY=<dir>/libmpv.2.dylib`.

Start the binary **directly**. Going through `/usr/bin/nohup` or `/usr/bin/env` strips `DYLD_*` variables (SIP), and libmpv then fails with "Library not loaded: @rpath/libass.9.dylib".

Without libmpv the library still draws, with an error banner.

## 3. A throwaway profile

```sh
P=$(mktemp -d /tmp/flick-ui.XXXX); mkdir -p "$P"/{data,downloads,out}
cat > "$P/settings.json" <<'EOF'
{"transfers":{"seed_completed":true},"remote":{"setup_done":true},
 "appearance":{"style":"mac","scheme":"dark"},
 "library":[{"path":"/Users/you/Movies/flick-test/Flick Test 1080p.mp4","title":"Flick Test 1080p"}]}
EOF
( export FLICK_SETTINGS_PATH="$P/settings.json" FLICK_DATA_DIR="$P/data" \
         FLICK_DOWNLOAD_DIR="$P/downloads" FLICK_LOCAL_TRANSFERS=1 FLICK_AUDIO=null \
         FLICK_MPV_LIBRARY=… DYLD_LIBRARY_PATH=… FLICK_SHOT_DRIVE="$P/drive";
  exec target/debug/flick ) > "$P/app.log" 2>&1 &
```

- `remote.setup_done` skips onboarding, and `transfers.seed_completed` skips the seeding question.
- `appearance.style` picks the style. Check `theme.rs` for the accepted values; don't guess.
- `FLICK_UPDATE_URL` points the update check at a fixture (§6).
- Never use the user's real settings file or library.

## 4. Capture

Find the window ID from the process ID:

```swift
// wid.swift — run: swift wid.swift <pid>
import CoreGraphics
let pid = Int32(CommandLine.arguments[1])!
let list = CGWindowListCopyWindowInfo([.optionAll], kCGNullWindowID) as! [[String: Any]]
for w in list where (w[kCGWindowOwnerPID as String] as? Int32) == pid && (w[kCGWindowLayer as String] as? Int) == 0 {
  print(w[kCGWindowNumber as String]!)
}
```

```sh
screencapture -x -o -l "$WID" "$P/out/home.png"   # retry once if it says "could not create image"
```

**If the screen is locked or the window is hidden**, GPUI stops drawing after the first frame because the display link stops. Synthetic clicks don't arrive either. Use the driver below; don't click at screen coordinates or try to unlock.

## 5. The temporary driver (never commit)

Add this to `Flick::new` in `ui.rs`, next to the tick loop. It reads commands from `$FLICK_SHOT_DRIVE` whenever that file changes and forces a frame every 300 ms:

```rust
// TEMPORARY SCREENSHOT DRIVER: never commit.
if let Ok(drive) = std::env::var("FLICK_SHOT_DRIVE") {
    cx.spawn_in(window, async move |this, cx| {
        let mut last = String::new();
        loop {
            cx.background_executor().timer(Duration::from_millis(300)).await;
            let command = std::fs::read_to_string(&drive).unwrap_or_default();
            if command != last {
                last = command.clone();
                let _ = this.update_in(cx, |this, window, cx| {
                    for line in command.lines() {
                        match line.split_whitespace().collect::<Vec<_>>().as_slice() {
                            ["home"] => this.page = Page::Home,
                            ["settings"] => this.page = Page::Settings,
                            ["size", w, h] => window.resize(gpui::size(
                                px(w.parse().unwrap_or(1100.)), px(h.parse().unwrap_or(740.)))),
                            // Add commands that call the SAME methods the real buttons call.
                            _ => {}
                        }
                    }
                    cx.notify();
                });
            }
            shot_force_frames();
        }
    })
    .detach();
}

// TEMPORARY SCREENSHOT DRIVER: never commit.
fn shot_force_frames() {
    use objc2::{class, msg_send, runtime::AnyObject, sel};
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let windows: *mut AnyObject = msg_send![app, windows];
        let count: usize = msg_send![windows, count];
        for i in 0..count {
            let window: *mut AnyObject = msg_send![windows, objectAtIndex: i];
            let content: *mut AnyObject = msg_send![window, contentView];
            if content.is_null() { continue; }
            let views: *mut AnyObject = msg_send![content, subviews];
            let n: usize = msg_send![views, count];
            // GPUI's view is a subview; displayLayer: on the content view does nothing.
            for j in 0..n {
                let view: *mut AnyObject = msg_send![views, objectAtIndex: j];
                let layer: *mut AnyObject = msg_send![view, layer];
                let responds: bool = msg_send![view, respondsToSelector: sel!(displayLayer:)];
                if !layer.is_null() && responds {
                    let _: () = msg_send![view, displayLayer: layer];
                }
            }
        }
    }
}
```

Rules:

- **Commands call the real methods** the buttons, switches, and menus call (`dismiss_update`, `set_update_checks`, `set_player`, `handle(Control::…)`), so the capture tests real code paths. Record which method stood in for which click.
- **Commit your feature first** (or keep it in a WIP commit), then add the driver, so removing it is `git checkout <commit> -- apps/desktop/src/ui.rs`.
- **Before committing, check it's gone:** `git diff | grep -n "SHOT\|shot_force_frames"` must print nothing. Undo any visibility changes you made for the driver.
- **Wait for the right log line**, not just any line that mentions the subject. "Could not check for a newer Flick" contains "newer Flick" too.

## 6. Loopback fixture servers

For network-fed screens (the update notice, remote listings), serve a fixture on `127.0.0.1` with a server that **reads the request headers before answering**. An `nc -l` loop answers first, closes early, and reqwest reports `Canceled`. Ruby is on every Mac:

```ruby
# serve.rb — ruby serve.rb <body-file> <port>
require "socket"
body = File.read(ARGV[0]); server = TCPServer.new("127.0.0.1", Integer(ARGV[1]))
loop do
  c = server.accept
  while (l = c.gets) && l != "\r\n"; end
  c.write "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: #{body.bytesize}\r\nConnection: close\r\n\r\n#{body}"
  c.close
end
```

Check it with `curl` before launching Flick. Python's `http.server` has hung on this machine without ever listening.

Torrent transfers use generated local fixtures and explicit local peers (`FLICK_LOCAL_TRANSFERS=1`, `FLICK_INITIAL_PEERS`), never public trackers or DHT (AGENTS.md).

## 7. Clean up and record

- Kill Flick and the fixture servers, delete the temporary profile, and remove the driver.
- If Flick moved anything to the Trash during the test (installers, deletes), find it and remove it.
- In `docs/VALIDATION.md` record:
  - the build configuration (`runtime-shaders` or not)
  - the libmpv source
  - the window sizes, styles, and schemes captured
  - which driver commands stood in for which clicks
  - what was **not** done: no real clicks, motion only seen as stills
