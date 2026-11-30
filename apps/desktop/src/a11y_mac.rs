//! Exposes the rendered tree through AppKit. Objective-C action callbacks
//! enqueue requests so they never enter GPUI while AppKit is querying it.
use crate::a11y::registry::{Id, Node, Rect, Registry};
use crate::a11y::{Action, Request, Role, Value};
use gpui::{App, Task, Window};
use objc2::rc::{Retained, Weak};
use objc2::runtime::{AnyObject, Bool, Sel};
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAccessibility, NSAccessibilityElement, NSAccessibilityFocusedUIElementChangedNotification,
    NSAccessibilityFrameInView, NSAccessibilityLayoutChangedNotification,
    NSAccessibilityPostNotification, NSAccessibilityRoleDescription,
    NSAccessibilityValueChangedNotification, NSView,
};
use objc2_foundation::{NSArray, NSNumber, NSPoint, NSRect, NSSize, NSString};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;
use tokio::sync::mpsc;

type Sender = mpsc::UnboundedSender<(Id, Request)>;

struct State {
    id: Id,
    view: Weak<NSView>,
    sender: Sender,
    node: RefCell<Node>,
    active: Cell<bool>,
}

define_class!(
    // SAFETY: The superclass is subclassable. Instances are created and
    // accessed on AppKit's main thread.
    #[unsafe(super(NSAccessibilityElement))]
    #[thread_kind = objc2::MainThreadOnly]
    #[name = "FlickAccessibilityElement"]
    #[ivars = State]
    struct NativeElement;

    impl NativeElement {
        #[unsafe(method(accessibilityPerformPress))]
        fn perform_press(&self) -> Bool {
            self.send(Request::Press).into()
        }

        #[unsafe(method(accessibilityPerformIncrement))]
        fn perform_increment(&self) -> Bool {
            self.send(Request::Increment).into()
        }

        #[unsafe(method(accessibilityPerformDecrement))]
        fn perform_decrement(&self) -> Bool {
            self.send(Request::Decrement).into()
        }

        #[unsafe(method_id(accessibilityValue))]
        fn value(&self) -> Option<Retained<AnyObject>> {
            let node = self.ivars().node.borrow();
            match &node.value {
                Some(Value::Text(text)) => Some(NSString::from_str(text).into()),
                Some(Value::Number { current, .. }) => Some(NSNumber::new_f64(*current).into()),
                Some(Value::Checked(on)) => Some(NSNumber::new_bool(*on).into()),
                None if node.role == Role::Tab => Some(NSNumber::new_bool(node.selected).into()),
                None if matches!(node.role, Role::Heading | Role::Text) => {
                    Some(NSString::from_str(&node.label).into())
                }
                None => None,
            }
        }

        #[unsafe(method(setAccessibilityValue:))]
        fn set_value(&self, value: Option<&AnyObject>) {
            if let Some(value) = value {
                if let Some(number) = value.downcast_ref::<NSNumber>() {
                    self.send(Request::Number(number.as_f64()));
                } else if let Some(text) = value.downcast_ref::<NSString>() {
                    self.send(Request::Text(text.to_string()));
                }
            }
        }

        #[unsafe(method(isAccessibilityFocused))]
        fn is_focused(&self) -> Bool {
            self.ivars().node.borrow().focused.into()
        }

        #[unsafe(method(setAccessibilityFocused:))]
        fn set_focused(&self, focused: Bool) {
            if focused.as_bool() {
                self.send(Request::Focus);
            }
        }

        #[unsafe(method(accessibilityFrame))]
        fn frame(&self) -> NSRect {
            let Some(view) = self.ivars().view.load() else {
                return NSRect::default();
            };
            let view_bounds = view.bounds();
            let bounds = self.ivars().node.borrow().bounds.in_view(
                Rect {
                    x: view_bounds.origin.x,
                    y: view_bounds.origin.y,
                    width: view_bounds.size.width,
                    height: view_bounds.size.height,
                },
                view.isFlipped(),
            );
            NSAccessibilityFrameInView(
                &view,
                NSRect::new(NSPoint::new(bounds.x, bounds.y), NSSize::new(bounds.width, bounds.height)),
            )
        }

        #[unsafe(method(isAccessibilitySelectorAllowed:))]
        fn selector_allowed(&self, selector: Sel) -> Bool {
            let node = self.ivars().node.borrow();
            if selector == sel!(accessibilityPerformPress) {
                return (!node.disabled && node.can_press).into();
            }
            if selector == sel!(accessibilityPerformIncrement) || selector == sel!(accessibilityPerformDecrement) {
                return (!node.disabled && node.can_set && matches!(node.role, Role::Slider | Role::ScrollBar)).into();
            }
            if selector == sel!(setAccessibilityValue:) {
                return (!node.disabled && node.can_set).into();
            }
            if selector == sel!(setAccessibilityFocused:) {
                return (!node.disabled && node.focusable).into();
            }
            // SAFETY: This is the superclass implementation of the same selector.
            unsafe { msg_send![super(self), isAccessibilitySelectorAllowed: selector] }
        }
    }
);

impl NativeElement {
    fn new(id: Id, view: &NSView, sender: &Sender, node: &Node) -> Retained<Self> {
        let this = Self::alloc(view.mtm()).set_ivars(State {
            id,
            view: Weak::from(view),
            sender: sender.clone(),
            node: RefCell::new(node.clone()),
            active: Cell::new(true),
        });
        // SAFETY: Standard NSObject initializer on our allocated instance.
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        this.setAccessibilityElement(true);
        this.publish(node, None);
        this
    }

    fn send(&self, request: Request) -> bool {
        let state = self.ivars();
        let node = state.node.borrow();
        if !state.active.get() || node.disabled {
            return false;
        }
        let allowed = match &request {
            Request::Press => node.can_press,
            Request::Focus => node.focusable,
            Request::Increment | Request::Decrement => {
                node.can_set && matches!(node.role, Role::Slider | Role::ScrollBar)
            }
            Request::Number(value) => {
                node.can_set
                    && matches!(node.role, Role::Slider | Role::ScrollBar)
                    && value.is_finite()
            }
            Request::Text(_) => node.can_set && node.role == Role::Field,
            #[cfg(test)]
            Request::ScrollIntoView => false,
        };
        allowed && state.sender.send((state.id.clone(), request)).is_ok()
    }

    fn publish(&self, node: &Node, previous: Option<&Node>) {
        if previous.is_none_or(|old| old.role != node.role) {
            let role = NSString::from_str(match node.role {
                Role::Button => "AXButton",
                Role::Toggle => "AXCheckBox",
                Role::Slider => "AXSlider",
                Role::Field => "AXTextField",
                Role::Text => "AXStaticText",
                Role::Heading => "AXHeading",
                Role::List => "AXList",
                Role::Row => "AXRow",
                Role::Tab => "AXRadioButton",
                Role::Menu => "AXMenu",
                Role::MenuItem => "AXMenuItem",
                Role::Group => "AXGroup",
                Role::Dialog => "AXGroup",
                Role::Image => "AXImage",
                Role::ScrollArea => "AXScrollArea",
                Role::ScrollBar => "AXScrollBar",
            });
            let subrole = (node.role == Role::Dialog).then(|| NSString::from_str("AXDialog"));
            self.setAccessibilityRole(Some(&role));
            self.setAccessibilitySubrole(subrole.as_deref());
            self.setAccessibilityRoleDescription(
                NSAccessibilityRoleDescription(&role, subrole.as_deref()).as_deref(),
            );
        }
        if previous.is_none_or(|old| old.label != node.label || old.role != node.role) {
            let label = NSString::from_str(&node.label);
            let labelled = !matches!(node.role, Role::Text | Role::Heading);
            self.setAccessibilityLabel(labelled.then_some(&*label));
            let titled = matches!(
                node.role,
                Role::Button | Role::Toggle | Role::Row | Role::Tab | Role::MenuItem
            );
            self.setAccessibilityTitle(titled.then_some(&*label));
        }
        if previous.is_none_or(|old| old.help != node.help) {
            self.setAccessibilityHelp(node.help.as_deref().map(NSString::from_str).as_deref());
        }
        if previous.is_none_or(|old| old.disabled != node.disabled) {
            self.setAccessibilityEnabled(!node.disabled);
        }
        if previous.is_none_or(|old| old.selected != node.selected) {
            self.setAccessibilitySelected(node.selected);
        }
        if previous.is_none_or(|old| old.expanded != node.expanded)
            && let Some(expanded) = node.expanded
        {
            self.setAccessibilityExpanded(expanded);
        }
        if let Some(Value::Number {
            min,
            max,
            description,
            ..
        }) = &node.value
        {
            let old_range = previous.and_then(|old| match &old.value {
                Some(Value::Number { min, max, .. }) => Some((min, max)),
                _ => None,
            });
            if old_range != Some((min, max)) {
                // SAFETY: AppKit expects NSNumber for slider limits.
                unsafe {
                    self.setAccessibilityMinValue(Some(&NSNumber::new_f64(*min)));
                    self.setAccessibilityMaxValue(Some(&NSNumber::new_f64(*max)));
                }
            }
            let old_description = previous.and_then(|old| match &old.value {
                Some(Value::Number { description, .. }) => description.as_ref(),
                _ => None,
            });
            if old_description != description.as_ref() {
                self.setAccessibilityValueDescription(
                    description.as_deref().map(NSString::from_str).as_deref(),
                );
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Bridge {
    registry: Registry,
    elements: HashMap<Id, Retained<NativeElement>>,
    actions: HashMap<Id, Action>,
    listener: Option<(Sender, Task<()>)>,
    attached: bool,
}

impl Bridge {
    pub(super) fn listen(&mut self, native: &Rc<RefCell<Self>>, window: &Window, cx: &App) {
        if self.listener.is_some() {
            return;
        }
        let (sender, mut receiver) = mpsc::unbounded_channel();
        let native = Rc::downgrade(native);
        let task = window.spawn(cx, async move |cx| {
            while let Some((id, request)) = receiver.recv().await {
                let Some(native) = native.upgrade() else {
                    break;
                };
                let action = native.borrow().actions.get(&id).cloned();
                if let Some(action) = action {
                    let result = cx.update(move |window, cx| {
                        if matches!(request, Request::Focus) {
                            if let Some(focus) = &action.focus {
                                focus.focus(window);
                            }
                        } else if let Some(handler) = &action.handler {
                            handler(request, action.bounds, window, cx);
                        }
                    });
                    if result.is_err() {
                        break;
                    }
                }
            }
        });
        self.listener = Some((sender, task));
    }

    pub(super) fn sync(
        &mut self,
        window: &Window,
        entries: Vec<(Id, Node)>,
        actions: HashMap<Id, Action>,
    ) {
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return;
        };
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            return;
        };
        // SAFETY: GPUI supplies its live NSView, borrowed for this callback
        // on the same main thread that owns the window.
        let view = unsafe { &*handle.ns_view.cast::<NSView>().as_ptr() };
        let Some((sender, _)) = &self.listener else {
            return;
        };
        if !self.attached {
            let Some(native_window) = view.window() else {
                return;
            };
            native_window.setAccessibilityElement(true);
            native_window.setAccessibilityRole(Some(&NSString::from_str("AXWindow")));
            view.setAccessibilityElement(true);
            view.setAccessibilityRole(Some(&NSString::from_str("AXGroup")));
            self.attached = true;
        }
        self.actions = actions;
        let diff = self.registry.update(entries, Instant::now());
        let mut reparented = diff.added.clone();
        for id in &diff.added {
            let node = &self.registry.nodes[id];
            let element = NativeElement::new(id.clone(), view, sender, node);
            self.elements.insert(id.clone(), element);
        }
        for id in &diff.changed {
            let element = &self.elements[id];
            let node = &self.registry.nodes[id];
            let previous = element.ivars().node.replace(node.clone());
            if previous.parent != node.parent {
                reparented.push(id.clone());
            }
            element.publish(node, Some(&previous));
        }
        for id in &reparented {
            let element = &self.elements[id];
            let node = &self.registry.nodes[id];
            let parent: &AnyObject = node
                .parent
                .as_ref()
                .map_or(view.as_ref(), |id| self.elements[id].as_ref());
            // SAFETY: Both potential parents are live AppKit accessibility objects.
            unsafe { element.setAccessibilityParent(Some(parent)) };
        }
        for id in &diff.removed {
            if let Some(element) = self.elements.remove(id) {
                element.ivars().active.set(false);
                element.setAccessibilityElement(false);
                // SAFETY: Clearing the retired element detaches it from the tree.
                unsafe {
                    element.setAccessibilityParent(None);
                    element.setAccessibilityChildren(None);
                }
            }
        }
        for parent in &diff.changed_children {
            let children = self
                .registry
                .children
                .get(parent)
                .into_iter()
                .flatten()
                .map(|id| self.elements[id].as_ref())
                .collect::<Vec<&AnyObject>>();
            let children = NSArray::from_slice(&children);
            // SAFETY: Children are all NSAccessibilityElements and each object
            // is retained by the array for the duration of the method.
            unsafe {
                if let Some(id) = parent {
                    if let Some(element) = self.elements.get(id) {
                        element.setAccessibilityChildren(Some(&children));
                        let mut child_ids =
                            self.registry.children.get(parent).into_iter().flatten();
                        let rows = child_ids
                            .clone()
                            .filter(|child| self.registry.nodes[*child].role == Role::Row)
                            .map(|child| &*self.elements[child])
                            .collect::<Vec<_>>();
                        for (index, row) in rows.iter().enumerate() {
                            row.setAccessibilityIndex(index as isize);
                        }
                        let role = self.registry.nodes[id].role;
                        if matches!(role, Role::List | Role::ScrollArea) {
                            let rows = rows
                                .iter()
                                .map(|row| row.as_ref())
                                .collect::<Vec<&AnyObject>>();
                            let rows = NSArray::from_slice(&rows);
                            element.setAccessibilityRows(Some(&rows));
                        }
                        if role == Role::ScrollArea {
                            let scrollbar = child_ids
                                .find(|child| self.registry.nodes[*child].role == Role::ScrollBar)
                                .map(|child| self.elements[child].as_ref());
                            element.setAccessibilityVerticalScrollBar(scrollbar);
                        }
                    }
                } else {
                    view.setAccessibilityChildren(Some(&children));
                }
            }
        }
        // SAFETY: All notifications target live AppKit accessibility objects.
        unsafe {
            if !diff.changed_children.is_empty() {
                NSAccessibilityPostNotification(
                    view.as_ref(),
                    NSAccessibilityLayoutChangedNotification,
                );
            }
            for id in &diff.values {
                NSAccessibilityPostNotification(
                    self.elements[id].as_ref(),
                    NSAccessibilityValueChangedNotification,
                );
            }
            if diff.focus_changed {
                let focused = self
                    .registry
                    .focused
                    .as_ref()
                    .map_or(view.as_ref(), |id| self.elements[id].as_ref());
                NSAccessibilityPostNotification(
                    focused,
                    NSAccessibilityFocusedUIElementChangedNotification,
                );
            }
        }
    }
}
