use super::translation::{Published, Translation};
use crate::a11y::registry::{Id, Node};
use crate::a11y::{Action, Request};
use accesskit::{ActionRequest, NodeId, Rect, TreeUpdate};
use gpui::{App, Pixels, Task, Window, px};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::sync::mpsc;

#[cfg(windows)]
type Adapter = accesskit_windows::SubclassingAdapter;
#[cfg(target_os = "linux")]
type Adapter = accesskit_unix::Adapter;

#[derive(Default)]
pub(crate) struct Bridge {
    translation: Translation,
    published: Arc<Mutex<Published>>,
    actions: HashMap<NodeId, Action>,
    adapter: Option<Adapter>,
    listener: Option<Task<()>>,
    #[cfg(target_os = "linux")]
    window_state: Option<(Rect, bool)>,
    /// Set once the window was found already visible, which AccessKit's
    /// subclassing adapter can't attach to, so later frames don't retry.
    #[cfg(windows)]
    unavailable: bool,
}

struct Activation(Arc<Mutex<Published>>);

impl accesskit::ActivationHandler for Activation {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        self.0.lock().unwrap().activate()
    }
}

struct ActionQueue(mpsc::UnboundedSender<ActionRequest>);

impl accesskit::ActionHandler for ActionQueue {
    fn do_action(&mut self, request: ActionRequest) {
        // Called on the adapter's thread, not GPUI's.
        tracing::debug!(
            action = ?request.action,
            node = ?request.target_node,
            "A screen reader asked for an action"
        );
        let _ = self.0.send(request);
    }
}

#[cfg(target_os = "linux")]
impl accesskit::DeactivationHandler for Activation {
    fn deactivate_accessibility(&mut self) {}
}

impl Bridge {
    pub(crate) fn listen(&mut self, native: &Rc<RefCell<Self>>, window: &Window, cx: &App) {
        #[cfg(windows)]
        if self.unavailable {
            return;
        }
        if self.listener.is_some() {
            return;
        }
        #[cfg(windows)]
        let hwnd = {
            let Ok(handle) = HasWindowHandle::window_handle(window) else {
                return;
            };
            let RawWindowHandle::Win32(handle) = handle.as_raw() else {
                return;
            };
            let raw = handle.hwnd.get() as *mut std::ffi::c_void;
            // The adapter panics on a visible window. GPUI draws the first
            // frame before returning from `open_window`, and Flick opens its
            // windows hidden on Windows so this frame comes first.
            // SAFETY: GPUI's HWND is live for this callback on its own thread.
            if unsafe {
                windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(
                    windows::Win32::Foundation::HWND(raw),
                )
            }
            .as_bool()
            {
                tracing::warn!("The window was shown before UI Automation could attach to it");
                self.unavailable = true;
                return;
            }
            accesskit_windows::HWND(raw)
        };
        let (sender, mut receiver) = mpsc::unbounded_channel::<ActionRequest>();
        let activation = Activation(Arc::clone(&self.published));
        let queue = ActionQueue(sender);
        #[cfg(target_os = "linux")]
        let adapter = Adapter::new(activation, queue, Activation(Arc::clone(&self.published)));
        #[cfg(windows)]
        let adapter = Adapter::new(hwnd, activation, queue);
        self.adapter = Some(adapter);

        let native = Rc::downgrade(native);
        self.listener = Some(window.spawn(cx, async move |cx| {
            while let Some(request) = receiver.recv().await {
                let Some(native) = native.upgrade() else {
                    break;
                };
                let (action, request) = {
                    let native = native.borrow();
                    let Some(action) = native.actions.get(&request.target_node).cloned() else {
                        tracing::debug!(
                            node = ?request.target_node,
                            "Ignored an accessibility action: no handler for its node"
                        );
                        continue;
                    };
                    let kind = request.action;
                    let Some(request) = native.published.lock().unwrap().request(request) else {
                        tracing::debug!(
                            action = ?kind,
                            "Ignored an accessibility action its node doesn't support"
                        );
                        continue;
                    };
                    tracing::debug!(action = ?kind, "Performing an accessibility action");
                    (action, request)
                };
                if cx
                    .update(move |window, cx| perform(action, request, window, cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    /// Speaks `text` with the next frame's update, once a screen reader
    /// could be listening.
    pub(crate) fn announce(&mut self, text: &str) {
        if self.adapter.is_some() {
            self.translation.announce(text);
        }
    }

    pub(crate) fn sync(
        &mut self,
        window: &Window,
        entries: Vec<(Id, Node)>,
        actions: HashMap<Id, Action>,
    ) {
        let Some(adapter) = self.adapter.as_mut() else {
            return;
        };
        let size = window.viewport_size();
        let local = Rect::new(0., 0., pixels(size.width), pixels(size.height));
        #[cfg(windows)]
        let scale = f64::from(window.scale_factor());
        #[cfg(target_os = "linux")]
        let scale = {
            let wayland = HasWindowHandle::window_handle(window)
                .is_ok_and(|handle| matches!(handle.as_raw(), RawWindowHandle::Wayland(_)));
            let (bounds, scale) = if wayland {
                // Wayland clients know their surface size and use logical
                // coordinates, with no compositor-wide window position.
                (local, 1.)
            } else {
                let origin = window.bounds().origin;
                let scale = f64::from(window.scale_factor());
                let (x, y) = (pixels(origin.x), pixels(origin.y));
                (
                    Rect::new(
                        x * scale,
                        y * scale,
                        (x + local.width()) * scale,
                        (y + local.height()) * scale,
                    ),
                    scale,
                )
            };
            let focused = window.is_window_active();
            let previous = self.window_state.replace((bounds, focused));
            if previous.is_none_or(|(old, _)| old != bounds) {
                // Flick's client-side decorations share the GPUI coordinate
                // space and are included in the bounds of the client surface.
                adapter.set_root_window_bounds(bounds, bounds);
            }
            if previous.is_none_or(|(_, old)| old != focused) {
                adapter.update_window_focus_state(focused);
            }
            scale
        };

        let count = entries.len();
        let changed = self.translation.update(
            entries,
            local,
            scale,
            Instant::now(),
            &mut self.published.lock().unwrap(),
        );
        self.actions = actions
            .into_iter()
            .map(|(id, action)| (self.translation.id(&id), action))
            .collect();
        tracing::trace!(nodes = count, changed, "Synced the accessibility tree");
        if changed {
            tracing::debug!(nodes = count, "Publishing an accessibility tree update");
            // AccessKit may lock its adapter while requesting activation. Take
            // the snapshot lock inside the update callback in the same order.
            let update = || self.published.lock().unwrap().take_update();
            #[cfg(windows)]
            if let Some(events) = adapter.update_if_active(update) {
                // Raised after the snapshot lock is released.
                events.raise();
            }
            #[cfg(target_os = "linux")]
            adapter.update_if_active(update);
        }
    }
}

fn pixels(value: Pixels) -> f64 {
    f64::from(f32::from(value))
}

fn perform(action: Action, request: Request, window: &mut Window, cx: &mut App) {
    match request {
        Request::Focus => {
            if let Some(focus) = &action.focus {
                focus.focus(window);
            }
        }
        Request::ScrollIntoView => {
            if let Some((handle, target)) = action.scroll {
                let viewport = handle.bounds();
                let offset = handle.offset();
                let limit = handle.max_offset();
                let x = (offset.x
                    + scroll_delta(
                        target.left(),
                        target.right(),
                        viewport.left(),
                        viewport.right(),
                    ))
                .clamp(-limit.width, px(0.));
                let y = (offset.y
                    + scroll_delta(
                        target.top(),
                        target.bottom(),
                        viewport.top(),
                        viewport.bottom(),
                    ))
                .clamp(-limit.height, px(0.));
                if offset != gpui::point(x, y) {
                    handle.set_offset(gpui::point(x, y));
                    window.refresh();
                }
            }
        }
        _ => {
            if let Some(handler) = &action.handler {
                handler(request, action.bounds, window, cx);
            }
        }
    }
}

fn scroll_delta(start: Pixels, end: Pixels, lower: Pixels, upper: Pixels) -> Pixels {
    if start < lower && end < upper {
        (lower - start).min(upper - end)
    } else if end > upper && start > lower {
        (upper - end).max(lower - start)
    } else {
        px(0.)
    }
}
