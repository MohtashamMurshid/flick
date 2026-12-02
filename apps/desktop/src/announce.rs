//! Spoken feedback for screen readers. This supplements the accessibility
//! tree with page, playback, volume, status, and error announcements.
//! `a11y::Tree::announce` speaks them: through VoiceOver on macOS, and as
//! live regions in the AccessKit tree on Windows and Linux.

use crate::i18n::{tr, trf};
use std::time::{Duration, Instant};

/// How long the volume must settle before it is spoken, so holding a key
/// says the final level once.
const VOLUME_SETTLE: Duration = Duration::from_millis(400);
/// How often to ask whether a screen reader is running.
const CHECK_EVERY: Duration = Duration::from_secs(2);

/// What the window shows, as the announcer compares it from tick to tick.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shown {
    /// The library page, while the library is on screen.
    pub page: Option<String>,
    /// The title while a file is loaded.
    pub title: Option<String>,
    pub paused: bool,
    /// Percent, or None while muted.
    pub volume: Option<u32>,
    pub status: Option<String>,
    /// The status only repeats something heard another way, such as the
    /// volume or mute, spoken once it settles, so it isn't spoken itself.
    pub quiet_status: bool,
    pub error: Option<String>,
}

#[derive(Default)]
pub struct Announcer {
    last: Shown,
    /// Set by the first comparison, so the page Flick opens on isn't spoken.
    started: bool,
    volume_changed: Option<Instant>,
    checked: Option<(Instant, bool)>,
}

impl Announcer {
    /// Whether anyone is listening: a screen reader is on, or
    /// `FLICK_SCREEN_READER=1` asks for announcements anyway.
    pub fn listening(&mut self) -> bool {
        if let Some((at, on)) = self.checked
            && at.elapsed() < CHECK_EVERY
        {
            return on;
        }
        let on = screen_reader_active();
        self.checked = Some((Instant::now(), on));
        on
    }

    /// What to say for the change from the last call to `now`, if anything.
    pub fn changes(&mut self, now: Shown) -> Vec<String> {
        let last = std::mem::replace(&mut self.last, now.clone());
        let started = std::mem::replace(&mut self.started, true);
        let mut said = Vec::new();
        // A page shown from the sidebar, a shortcut, or the player's Back
        // button; focus stays where it was, so nothing else says so.
        if started
            && now.page != last.page
            && let Some(page) = &now.page
        {
            said.push(page.clone());
        }
        if now.title != last.title
            && let Some(title) = &now.title
        {
            said.push(trf("Playing {0}", &[&title]));
        } else if now.title.is_some() && now.paused != last.paused {
            said.push(
                if now.paused {
                    tr("Paused")
                } else {
                    tr("Playing")
                }
                .to_owned(),
            );
        }
        if now.title.is_some() && now.title == last.title && now.volume != last.volume {
            self.volume_changed = Some(Instant::now());
        }
        if self
            .volume_changed
            .is_some_and(|at| at.elapsed() >= VOLUME_SETTLE)
        {
            self.volume_changed = None;
            said.push(match now.volume {
                Some(volume) => trf("Volume {0}%", &[&volume]),
                None => tr("Muted").to_owned(),
            });
        }
        if now.status != last.status
            && !now.quiet_status
            && let Some(status) = &now.status
        {
            said.push(status.clone());
        }
        if now.error != last.error
            && let Some(error) = &now.error
        {
            said.push(error.clone());
        }
        said
    }
}

/// Asks VoiceOver to speak `text` now.
#[cfg(target_os = "macos")]
pub fn speak(text: &str) {
    mac::speak(text);
}

/// Whether a screen reader is running: VoiceOver on macOS; on Windows, one
/// that set the system's screen reader flag, as NVDA, JAWS, and Narrator
/// do; on Linux, the desktop's screen reader setting or Orca.
pub(super) fn screen_reader_active() -> bool {
    std::env::var_os("FLICK_SCREEN_READER").is_some_and(|value| value == "1")
        || screen_reader_running()
}

#[cfg(target_os = "macos")]
fn screen_reader_running() -> bool {
    mac::voice_over_running()
}

#[cfg(windows)]
fn screen_reader_running() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        SPI_GETSCREENREADER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
    };
    let mut on = windows::core::BOOL(0);
    // SAFETY: SPI_GETSCREENREADER writes one BOOL through the pointer.
    unsafe {
        SystemParametersInfoW(
            SPI_GETSCREENREADER,
            0,
            Some((&raw mut on).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .is_ok()
        && on.as_bool()
}

#[cfg(target_os = "linux")]
fn screen_reader_running() -> bool {
    linux::screen_reader_running()
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
fn screen_reader_running() -> bool {
    false
}

#[cfg(target_os = "linux")]
mod linux {
    use std::sync::Once;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    static RUNNING: AtomicBool = AtomicBool::new(false);
    static WATCH: Once = Once::new();

    /// Desktops publish their screen reader setting as AT-SPI's
    /// `ScreenReaderEnabled`; Orca started some other way, such as from a
    /// terminal, only shows as a process. A thread asks every two seconds,
    /// since a D-Bus call can stall.
    pub fn screen_reader_running() -> bool {
        WATCH.call_once(|| {
            let _ = std::thread::Builder::new()
                .name("flick-screen-reader".into())
                .spawn(|| {
                    let connection = zbus::blocking::Connection::session().ok();
                    loop {
                        let on = connection.as_ref().is_some_and(screen_reader_enabled)
                            || orca_running();
                        RUNNING.store(on, Ordering::Relaxed);
                        std::thread::sleep(Duration::from_secs(2));
                    }
                });
        });
        RUNNING.load(Ordering::Relaxed)
    }

    fn screen_reader_enabled(connection: &zbus::blocking::Connection) -> bool {
        use zbus::zvariant::{OwnedValue, Value};
        let Ok(reply) = connection.call_method(
            Some("org.a11y.Bus"),
            "/org/a11y/bus",
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &("org.a11y.Status", "ScreenReaderEnabled"),
        ) else {
            return false;
        };
        match reply.body().deserialize::<OwnedValue>().as_deref() {
            Ok(Value::Bool(on)) => *on,
            Ok(Value::Value(inner)) => matches!(**inner, Value::Bool(true)),
            _ => false,
        }
    }

    /// Orca, a Python script, names its process `orca`: its command name
    /// (`comm`), or with `setproctitle` its command line.
    fn orca_running() -> bool {
        let Ok(processes) = std::fs::read_dir("/proc") else {
            return false;
        };
        processes.flatten().any(|process| {
            let path = process.path();
            process
                .file_name()
                .to_str()
                .is_some_and(|pid| pid.bytes().all(|b| b.is_ascii_digit()))
                && (std::fs::read(path.join("comm"))
                    .is_ok_and(|name| name.trim_ascii_end() == b"orca")
                    || std::fs::read(path.join("cmdline")).is_ok_and(|line| super::is_orca(&line)))
        })
    }
}

/// Whether a NUL-separated command line runs Orca, directly or through
/// Python.
#[cfg(any(target_os = "linux", test))]
fn is_orca(command_line: &[u8]) -> bool {
    let base = |word: &[u8]| -> Vec<u8> {
        word.rsplit(|&b| b == b'/')
            .next()
            .unwrap_or_default()
            .to_vec()
    };
    // `setproctitle` may pad the title it writes over the arguments.
    let mut words = command_line
        .split(|&b| b == 0)
        .map(<[u8]>::trim_ascii)
        .filter(|w| !w.is_empty());
    match words.next().map(base) {
        Some(first) if first == b"orca" => true,
        Some(first) if first.starts_with(b"python") => {
            words.next().is_some_and(|script| base(script) == b"orca")
        }
        _ => false,
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use objc2::rc::autoreleasepool;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use std::ffi::CString;

    #[link(name = "AppKit", kind = "framework")]
    unsafe extern "C" {
        static NSAccessibilityAnnouncementRequestedNotification: *mut AnyObject;
        static NSAccessibilityAnnouncementKey: *mut AnyObject;
        static NSAccessibilityPriorityKey: *mut AnyObject;
        fn NSAccessibilityPostNotificationWithUserInfo(
            element: *mut AnyObject,
            notification: *mut AnyObject,
            user_info: *mut AnyObject,
        );
    }

    /// NSAccessibilityPriorityHigh: spoken at once, interrupting.
    const PRIORITY_HIGH: isize = 90;

    pub fn voice_over_running() -> bool {
        // SAFETY: NSWorkspace's shared instance and a BOOL property.
        unsafe {
            let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
            !workspace.is_null() && msg_send![workspace, isVoiceOverEnabled]
        }
    }

    pub fn speak(text: &str) {
        let Ok(text) = CString::new(text) else {
            return;
        };
        autoreleasepool(|_| {
            // SAFETY: AppKit objects created and used on the calling thread
            // inside an autorelease pool; the constants are AppKit's own.
            unsafe {
                let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
                if app.is_null() {
                    return;
                }
                let string: *mut AnyObject =
                    msg_send![class!(NSString), stringWithUTF8String: text.as_ptr()];
                let priority: *mut AnyObject =
                    msg_send![class!(NSNumber), numberWithInteger: PRIORITY_HIGH];
                let keys = [NSAccessibilityAnnouncementKey, NSAccessibilityPriorityKey];
                let values = [string, priority];
                let info: *mut AnyObject = msg_send![
                    class!(NSDictionary),
                    dictionaryWithObjects: values.as_ptr(),
                    forKeys: keys.as_ptr(),
                    count: 2usize
                ];
                NSAccessibilityPostNotificationWithUserInfo(
                    app,
                    NSAccessibilityAnnouncementRequestedNotification,
                    info,
                );
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn playing(title: &str) -> Shown {
        Shown {
            title: Some(title.into()),
            volume: Some(100),
            ..Default::default()
        }
    }

    #[test]
    fn opening_pausing_and_messages_are_spoken_once() {
        let mut announcer = Announcer::default();
        assert_eq!(announcer.changes(playing("Sintel")), ["Playing Sintel"]);
        assert!(announcer.changes(playing("Sintel")).is_empty());
        let paused = Shown {
            paused: true,
            ..playing("Sintel")
        };
        assert_eq!(announcer.changes(paused.clone()), ["Paused"]);
        let message = Shown {
            status: Some("Speed 1.5×".into()),
            ..paused
        };
        assert_eq!(announcer.changes(message.clone()), ["Speed 1.5×"]);
        assert!(announcer.changes(message).is_empty());
        assert_eq!(announcer.changes(playing("Next")), ["Playing Next"]);
    }

    #[test]
    fn orca_is_found_by_its_command_line() {
        assert!(is_orca(b"orca\0--replace\0"));
        assert!(is_orca(b"/usr/bin/orca\0"));
        assert!(is_orca(b"/usr/bin/python3\0/usr/bin/orca\0--debug\0"));
        assert!(is_orca(b"python3.12\0orca\0"));
        assert!(is_orca(b"orca      \0\0\0"));
        assert!(!is_orca(b"/usr/bin/python3\0/usr/bin/orca-dm\0"));
        assert!(!is_orca(b"/usr/bin/flick\0orca\0"));
        assert!(!is_orca(b"/opt/orca/bin/orca_6\0"));
        assert!(!is_orca(b""));
    }

    #[test]
    fn page_changes_are_spoken_but_not_the_first_page() {
        let page = |title: &str| Shown {
            page: Some(title.into()),
            ..Default::default()
        };
        let mut announcer = Announcer::default();
        assert!(announcer.changes(page("Home")).is_empty());
        assert!(announcer.changes(page("Home")).is_empty());
        assert_eq!(announcer.changes(page("Settings")), ["Settings"]);
        // The player has no page; coming back from it names the page again.
        assert_eq!(announcer.changes(playing("Sintel")), ["Playing Sintel"]);
        assert_eq!(announcer.changes(page("Settings")), ["Settings"]);
    }

    #[test]
    fn the_volume_is_spoken_once_it_settles() {
        let mut announcer = Announcer::default();
        announcer.changes(playing("Sintel"));
        let quieter = Shown {
            volume: Some(80),
            ..playing("Sintel")
        };
        assert!(announcer.changes(quieter.clone()).is_empty());
        announcer.volume_changed = Some(Instant::now() - VOLUME_SETTLE);
        assert_eq!(announcer.changes(quieter.clone()), ["Volume 80%"]);
        assert!(announcer.changes(quieter).is_empty());
    }

    #[test]
    fn a_volume_message_on_screen_is_spoken_once_not_twice() {
        let mut announcer = Announcer::default();
        announcer.changes(playing("Sintel"));
        let step = |volume: u32| Shown {
            volume: Some(volume),
            status: Some(format!("Volume {volume}%")),
            quiet_status: true,
            ..playing("Sintel")
        };
        // Each step's toast is silent; the settled level is said once.
        assert!(announcer.changes(step(95)).is_empty());
        assert!(announcer.changes(step(90)).is_empty());
        announcer.volume_changed = Some(Instant::now() - VOLUME_SETTLE);
        assert_eq!(announcer.changes(step(90)), ["Volume 90%"]);
        assert!(announcer.changes(step(90)).is_empty());
        // Muting says "Muted" once, from the volume, not from the toast.
        let muted = Shown {
            volume: None,
            status: Some("Muted".into()),
            quiet_status: true,
            ..playing("Sintel")
        };
        assert!(announcer.changes(muted.clone()).is_empty());
        announcer.volume_changed = Some(Instant::now() - VOLUME_SETTLE);
        assert_eq!(announcer.changes(muted), ["Muted"]);
        // Any other message is still spoken as it appears.
        let seek = Shown {
            status: Some("+30 s · 2:10".into()),
            ..playing("Sintel")
        };
        assert_eq!(announcer.changes(seek), ["+30 s · 2:10"]);
    }
}
