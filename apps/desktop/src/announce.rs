//! Spoken feedback for screen readers. GPUI 0.2.2 exposes no
//! accessibility tree, so VoiceOver can't read Flick's controls; the native
//! menu bar carries every player command, and this asks VoiceOver to speak
//! what the screen shows as it changes: what is playing, pausing, the
//! volume, status messages, and errors.

use crate::i18n::{tr, trf};
use std::time::{Duration, Instant};

/// How long the volume must settle before it is spoken, so holding a key
/// says the final level once.
const VOLUME_SETTLE: Duration = Duration::from_millis(400);
/// How often to ask whether VoiceOver is running.
const CHECK_EVERY: Duration = Duration::from_secs(2);

/// What the player shows, as the announcer compares it from tick to tick.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shown {
    /// The title while a file is loaded.
    pub title: Option<String>,
    pub paused: bool,
    /// Percent, or None while muted.
    pub volume: Option<u32>,
    pub status: Option<String>,
    pub error: Option<String>,
}

#[derive(Default)]
pub struct Announcer {
    last: Shown,
    volume_changed: Option<Instant>,
    checked: Option<(Instant, bool)>,
}

impl Announcer {
    /// Whether anyone is listening: VoiceOver is on, or
    /// `FLICK_SCREEN_READER=1` asks for announcements anyway.
    pub fn listening(&mut self) -> bool {
        if let Some((at, on)) = self.checked
            && at.elapsed() < CHECK_EVERY
        {
            return on;
        }
        let on = std::env::var_os("FLICK_SCREEN_READER").is_some_and(|value| value == "1")
            || voice_over_running();
        self.checked = Some((Instant::now(), on));
        on
    }

    /// What to say for the change from the last call to `now`, if anything.
    pub fn changes(&mut self, now: Shown) -> Vec<String> {
        let last = std::mem::replace(&mut self.last, now.clone());
        let mut said = Vec::new();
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

/// Asks the screen reader to speak `text` now.
pub fn speak(text: &str) {
    tracing::debug!(text, "Screen reader announcement");
    #[cfg(target_os = "macos")]
    mac::speak(text);
}

fn voice_over_running() -> bool {
    #[cfg(target_os = "macos")]
    {
        mac::voice_over_running()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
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
}
