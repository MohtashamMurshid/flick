//! Keys that control playback from any app, as VLC's global hotkeys: on
//! macOS through Carbon's `RegisterEventHotKey`, which needs no
//! accessibility permission. Each is Control-Option-Command with a key, so
//! none collides with an app's own shortcuts or Flick's Control-Option pan
//! keys. Other platforms have the media keys only.

use crate::shortcuts::Shortcut;

/// Control, Option, and Command, as Carbon's modifier bits.
#[cfg(target_os = "macos")]
const MODIFIERS: u32 = 4096 | 2048 | 256;

/// The keys, what they do, and their macOS virtual key codes.
pub const KEYS: [(Shortcut, &str, u32); 8] = [
    (Shortcut::PlayPause, "Space", 49),
    (Shortcut::SeekBack, "←", 123),
    (Shortcut::SeekForward, "→", 124),
    (Shortcut::PreviousEpisode, "[", 33),
    (Shortcut::NextEpisode, "]", 30),
    (Shortcut::VolumeUp, "↑", 126),
    (Shortcut::VolumeDown, "↓", 125),
    (Shortcut::Mute, "M", 46),
];

/// How Settings describes the keys.
pub fn description() -> String {
    let keys: Vec<&str> = KEYS.iter().map(|(_, key, _)| *key).collect();
    format!(
        "⌃⌥⌘ with {}: play or pause, seek, previous and next, volume, and mute",
        keys.join(" ")
    )
}

/// Registers the keys, or releases them. Call on the main thread; calling
/// again with the same value does nothing.
pub fn set_enabled(enabled: bool) {
    #[cfg(target_os = "macos")]
    mac::set_enabled(enabled);
    #[cfg(not(target_os = "macos"))]
    let _ = enabled;
}

/// What the keys pressed since the last call ask for, in order.
pub fn take() -> Vec<Shortcut> {
    #[cfg(target_os = "macos")]
    {
        mac::take()
    }
    #[cfg(not(target_os = "macos"))]
    {
        Vec::new()
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use super::{KEYS, MODIFIERS, Shortcut};
    use std::ffi::c_void;
    use std::sync::Mutex;

    #[repr(C)]
    struct EventTypeSpec {
        event_class: u32,
        event_kind: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct EventHotKeyId {
        signature: u32,
        id: u32,
    }

    type Handler = extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i32;

    #[link(name = "Carbon", kind = "framework")]
    unsafe extern "C" {
        fn GetApplicationEventTarget() -> *mut c_void;
        fn InstallEventHandler(
            target: *mut c_void,
            handler: Handler,
            count: usize,
            types: *const EventTypeSpec,
            user_data: *mut c_void,
            handler_ref: *mut *mut c_void,
        ) -> i32;
        fn RegisterEventHotKey(
            key_code: u32,
            modifiers: u32,
            id: EventHotKeyId,
            target: *mut c_void,
            options: u32,
            hot_key: *mut *mut c_void,
        ) -> i32;
        fn UnregisterEventHotKey(hot_key: *mut c_void) -> i32;
        fn GetEventParameter(
            event: *mut c_void,
            name: u32,
            desired_type: u32,
            actual_type: *mut u32,
            size: usize,
            actual_size: *mut usize,
            data: *mut c_void,
        ) -> i32;
    }

    const KEYBOARD_CLASS: u32 = u32::from_be_bytes(*b"keyb");
    const HOT_KEY_PRESSED: u32 = 5;
    const DIRECT_OBJECT: u32 = u32::from_be_bytes(*b"----");
    const HOT_KEY_ID_TYPE: u32 = u32::from_be_bytes(*b"hkid");
    const SIGNATURE: u32 = u32::from_be_bytes(*b"FLCK");

    struct State {
        handler_installed: bool,
        /// Registered hot keys, as addresses, while enabled.
        registered: Option<Vec<usize>>,
    }

    static STATE: Mutex<State> = Mutex::new(State {
        handler_installed: false,
        registered: None,
    });
    static PRESSED: Mutex<Vec<Shortcut>> = Mutex::new(Vec::new());

    extern "C" fn pressed(_next: *mut c_void, event: *mut c_void, _user: *mut c_void) -> i32 {
        let mut id = EventHotKeyId::default();
        // SAFETY: Carbon passes a live hot-key event; the parameter is an
        // EventHotKeyID written into `id`, whose size is given.
        let status = unsafe {
            GetEventParameter(
                event,
                DIRECT_OBJECT,
                HOT_KEY_ID_TYPE,
                std::ptr::null_mut(),
                size_of::<EventHotKeyId>(),
                std::ptr::null_mut(),
                (&raw mut id).cast(),
            )
        };
        if status == 0
            && id.signature == SIGNATURE
            && let Some((shortcut, _, _)) = KEYS.get(id.id as usize)
        {
            PRESSED
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(*shortcut);
        }
        0
    }

    pub fn set_enabled(enabled: bool) {
        let mut state = STATE.lock().unwrap_or_else(|e| e.into_inner());
        if enabled == state.registered.is_some() {
            return;
        }
        // SAFETY: Carbon calls on the main thread, as `set_enabled` is;
        // the handler and the hot keys live until released below.
        unsafe {
            let target = GetApplicationEventTarget();
            if !state.handler_installed {
                let spec = EventTypeSpec {
                    event_class: KEYBOARD_CLASS,
                    event_kind: HOT_KEY_PRESSED,
                };
                let status = InstallEventHandler(
                    target,
                    pressed,
                    1,
                    &spec,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                );
                if status != 0 {
                    tracing::warn!(status, "Could not listen for global keys");
                    return;
                }
                state.handler_installed = true;
            }
            if let Some(registered) = state.registered.take() {
                for hot_key in registered {
                    UnregisterEventHotKey(hot_key as *mut c_void);
                }
                return;
            }
            let mut registered = Vec::new();
            for (index, (_, key, code)) in KEYS.iter().enumerate() {
                let mut hot_key = std::ptr::null_mut();
                let id = EventHotKeyId {
                    signature: SIGNATURE,
                    id: index as u32,
                };
                let status = RegisterEventHotKey(*code, MODIFIERS, id, target, 0, &mut hot_key);
                if status == 0 {
                    registered.push(hot_key as usize);
                } else {
                    // Another app holds this one.
                    tracing::warn!(key, status, "Could not register a global key");
                }
            }
            state.registered = Some(registered);
        }
    }

    pub fn take() -> Vec<Shortcut> {
        std::mem::take(&mut *PRESSED.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_key_is_distinct_and_described() {
        for (index, (shortcut, key, code)) in KEYS.iter().enumerate() {
            for (other, other_key, other_code) in &KEYS[index + 1..] {
                assert_ne!(shortcut, other);
                assert_ne!(key, other_key);
                assert_ne!(code, other_code);
            }
            assert!(description().contains(key));
        }
    }
}
