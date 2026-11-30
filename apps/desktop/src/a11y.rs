//! Semantics collected from laid-out GPUI elements and published per window.
use gpui::{App, Bounds, ClickEvent, ElementId, FocusHandle, ParentElement, Pixels, Window};
use std::rc::Rc;

type Handler = Rc<dyn Fn(Request, Bounds<Pixels>, &mut Window, &mut App)>;

#[cfg_attr(
    not(any(target_os = "macos", target_os = "linux", windows)),
    allow(dead_code)
)]
#[derive(Clone)]
pub(crate) enum Request {
    Press,
    Focus,
    Increment,
    Decrement,
    Number(f64),
    Text(String),
    #[cfg(any(target_os = "linux", windows, test))]
    ScrollIntoView,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Role {
    Button,
    Toggle,
    Slider,
    Field,
    Text,
    Heading,
    List,
    Row,
    Tab,
    Menu,
    MenuItem,
    Group,
    Dialog,
    Image,
    ScrollArea,
    #[cfg(any(target_os = "macos", target_os = "linux", windows))]
    ScrollBar,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Value {
    Text(String),
    Checked(bool),
    Number {
        current: f64,
        min: f64,
        max: f64,
        description: Option<String>,
    },
}

#[cfg_attr(
    not(any(target_os = "macos", target_os = "linux", windows)),
    allow(dead_code)
)]
pub(crate) struct A11y {
    id: ElementId,
    pub(crate) role: Role,
    pub(crate) label: String,
    pub(crate) help: Option<String>,
    pub(crate) value: Option<Value>,
    pub(crate) selected: bool,
    pub(crate) disabled: bool,
    pub(crate) expanded: Option<bool>,
    focus: Option<FocusHandle>,
    handler: Option<Handler>,
    can_press: bool,
    can_set: bool,
    live_value: bool,
    scroll: Option<gpui::ScrollHandle>,
}

impl A11y {
    pub(crate) fn new(id: impl Into<ElementId>, role: Role, label: impl AsRef<str>) -> Self {
        Self {
            id: id.into(),
            role,
            label: label.as_ref().to_owned(),
            help: None,
            value: None,
            selected: false,
            disabled: false,
            expanded: None,
            focus: None,
            handler: None,
            can_press: false,
            can_set: false,
            live_value: false,
            scroll: None,
        }
    }

    /// Gives this element's descendants a semantic parent without inserting a
    /// layout node. An open modal hides the background from assistive technology.
    #[track_caller]
    pub(crate) fn scope(self, element: impl gpui::IntoElement) -> gpui::AnyElement {
        #[cfg(any(target_os = "macos", target_os = "linux", windows))]
        {
            use gpui::IntoElement as _;
            frame::Scope::new(
                element.into_any_element(),
                self,
                std::panic::Location::caller(),
            )
            .into_any_element()
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
        {
            let _ = self;
            element.into_any_element()
        }
    }

    pub(crate) fn scrolling(mut self, handle: &gpui::ScrollHandle) -> Self {
        self.scroll = Some(handle.clone());
        self
    }

    pub(crate) fn button(id: impl Into<ElementId>, label: impl AsRef<str>) -> Self {
        Self::new(id, Role::Button, label)
    }

    pub(crate) fn text(mut self, text: impl AsRef<str>) -> Self {
        self.value = Some(Value::Text(text.as_ref().to_owned()));
        self
    }

    pub(crate) fn help(mut self, text: impl AsRef<str>) -> Self {
        let text = text.as_ref();
        if !text.is_empty() {
            self.help = Some(text.to_owned());
        }
        self
    }

    pub(crate) fn checked(mut self, checked: bool) -> Self {
        self.value = Some(Value::Checked(checked));
        self
    }

    pub(crate) fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub(crate) fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub(crate) fn expanded(mut self, expanded: bool) -> Self {
        self.expanded = Some(expanded);
        self
    }

    pub(crate) fn focus(mut self, focus: FocusHandle) -> Self {
        self.focus = Some(focus);
        self
    }

    pub(crate) fn set_text(mut self, set: impl Fn(&str, &mut Window, &mut App) + 'static) -> Self {
        self.can_set = true;
        self.handler = Some(Rc::new(move |request, _, window, cx| {
            if let Request::Text(text) = request {
                set(&text, window, cx);
            }
        }));
        self
    }

    pub(crate) fn number(
        mut self,
        current: f64,
        (min, max): (f64, f64),
        description: Option<String>,
    ) -> Self {
        self.value = Some(Value::Number {
            current,
            min,
            max,
            description,
        });
        self
    }

    pub(crate) fn live_value(mut self) -> Self {
        self.live_value = true;
        self
    }

    pub(crate) fn adjust(
        mut self,
        adjust: impl Fn(&Request, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.can_set = true;
        self.handler = Some(Rc::new(move |request, _, window, cx| {
            adjust(&request, window, cx)
        }));
        self
    }

    #[cfg(any(target_os = "macos", target_os = "linux", windows))]
    fn press(mut self, press: impl Fn(Bounds<Pixels>, &mut Window, &mut App) + 'static) -> Self {
        self.can_press = true;
        self.handler = Some(Rc::new(move |request, bounds, window, cx| {
            if matches!(request, Request::Press) {
                press(bounds, window, cx);
            }
        }));
        self
    }
}

pub(crate) trait A11yExt: ParentElement + Sized {
    #[track_caller]
    fn a11y(self, node: A11y) -> Self {
        #[cfg(any(target_os = "macos", target_os = "linux", windows))]
        {
            use gpui::Styled as _;
            use std::panic::Location;
            let location = Location::caller();
            self.child(
                gpui::canvas(frame::LayoutBounds::new, move |_, bounds, window, cx| {
                    frame::record(node, location, &bounds, window, cx);
                })
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
        {
            let _ = node;
            self
        }
    }
}

impl<E: ParentElement> A11yExt for E {}

pub(crate) trait A11yScopeExt: gpui::IntoElement {
    #[track_caller]
    fn a11y_scope(self, node: A11y) -> gpui::AnyElement {
        node.scope(self)
    }
}

impl<E: gpui::IntoElement> A11yScopeExt for E {}

pub(crate) trait A11yClickExt: A11yExt + gpui::StatefulInteractiveElement {
    #[track_caller]
    fn a11y_click(
        self,
        node: A11y,
        click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        #[cfg(any(target_os = "macos", target_os = "linux", windows))]
        {
            let click = Rc::new(click);
            let press = click.clone();
            self.a11y(node.press(move |bounds, window, cx| {
                press(
                    &ClickEvent::Keyboard(gpui::KeyboardClickEvent {
                        bounds,
                        ..Default::default()
                    }),
                    window,
                    cx,
                );
            }))
            .on_click(move |event, window, cx| click(event, window, cx))
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
        {
            let _ = node;
            self.on_click(click)
        }
    }
}

impl<E: A11yExt + gpui::StatefulInteractiveElement> A11yClickExt for E {}

/// An option whose semantics and style are built before its click handler.
pub(crate) struct ClickTarget(gpui::Stateful<gpui::Div>, A11y);

impl ClickTarget {
    pub(crate) fn new(element: gpui::Stateful<gpui::Div>, node: A11y) -> Self {
        Self(element, node)
    }

    #[track_caller]
    pub(crate) fn on_click(
        self,
        click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> gpui::Stateful<gpui::Div> {
        self.0.a11y_click(self.1, click)
    }
}

#[derive(Default)]
pub(crate) struct Tree {
    #[cfg(target_os = "macos")]
    native: Rc<std::cell::RefCell<crate::a11y_mac::Bridge>>,
    #[cfg(any(target_os = "linux", windows))]
    native: Rc<std::cell::RefCell<crate::a11y_accesskit::Bridge>>,
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    _disabled: (),
}

impl Tree {
    pub(crate) fn begin(&self, window: &Window, cx: &mut App) {
        #[cfg(any(target_os = "macos", target_os = "linux", windows))]
        frame::begin(&self.native, window, cx);
        #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
        let _ = (window, cx);
    }

    /// Has the screen reader speak `text`: VoiceOver at once, and on Windows
    /// and Linux a live region published with this window's next frame.
    pub(crate) fn announce(&self, text: &str) {
        tracing::debug!(text, "Screen reader announcement");
        #[cfg(target_os = "macos")]
        crate::announce::speak(text);
        #[cfg(any(target_os = "linux", windows))]
        self.native.borrow_mut().announce(text);
    }
}

#[cfg(any(target_os = "macos", target_os = "linux", windows, test))]
pub(crate) mod registry {
    use super::*;
    use std::collections::HashMap;
    use std::panic::Location;
    use std::time::{Duration, Instant};

    #[derive(Clone, Debug, Eq, Hash, PartialEq)]
    pub(crate) struct Id(pub(crate) &'static Location<'static>, pub(crate) ElementId);

    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    pub(crate) struct Rect {
        pub(crate) x: f64,
        pub(crate) y: f64,
        pub(crate) width: f64,
        pub(crate) height: f64,
    }

    impl Rect {
        // GPUI uses logical points from the top-left. AppKit takes view points
        // from its bounds origin, with y increasing up in an unflipped view.
        // Backing scale belongs to the raster surface, not the AX coordinate space.
        #[cfg(any(target_os = "macos", test))]
        pub(crate) fn in_view(self, view: Self, flipped: bool) -> Self {
            Self {
                x: view.x + self.x,
                y: view.y
                    + if flipped {
                        self.y
                    } else {
                        view.height - self.y - self.height
                    },
                ..self
            }
        }
    }

    #[derive(Clone, Debug, PartialEq)]
    pub(crate) struct Node {
        pub(crate) role: Role,
        pub(crate) label: String,
        pub(crate) help: Option<String>,
        pub(crate) value: Option<Value>,
        pub(crate) selected: bool,
        pub(crate) disabled: bool,
        pub(crate) expanded: Option<bool>,
        pub(crate) focused: bool,
        pub(crate) focusable: bool,
        pub(crate) can_press: bool,
        pub(crate) can_set: bool,
        #[cfg(any(target_os = "linux", windows, test))]
        pub(crate) can_scroll: bool,
        pub(crate) bounds: Rect,
        pub(crate) parent: Option<Id>,
        pub(crate) live_value: bool,
    }

    #[derive(Default)]
    pub(crate) struct Registry {
        pub(crate) nodes: HashMap<Id, Node>,
        pub(crate) children: HashMap<Option<Id>, Vec<Id>>,
        pub(crate) focused: Option<Id>,
        value_updates: HashMap<Id, Instant>,
    }

    #[derive(Default)]
    pub(crate) struct Diff {
        pub(crate) added: Vec<Id>,
        pub(crate) changed: Vec<Id>,
        pub(crate) removed: Vec<Id>,
        pub(crate) changed_children: Vec<Option<Id>>,
        pub(crate) values: Vec<Id>,
        pub(crate) focus_changed: bool,
    }

    impl Registry {
        pub(crate) fn update(&mut self, entries: Vec<(Id, Node)>, now: Instant) -> Diff {
            const VALUE_INTERVAL: Duration = Duration::from_millis(250);
            let mut diff = Diff::default();
            let mut nodes = HashMap::with_capacity(entries.len());
            let mut children = HashMap::<_, Vec<_>>::new();
            let mut focused = None;
            for (id, mut node) in entries {
                if nodes.contains_key(&id) {
                    continue;
                }
                if let Some(old) = self.nodes.get(&id) {
                    if node.live_value
                        && self
                            .value_updates
                            .get(&id)
                            .is_some_and(|at| now.duration_since(*at) < VALUE_INTERVAL)
                    {
                        node.value.clone_from(&old.value);
                    }
                    if old.value != node.value || old.selected != node.selected {
                        self.value_updates.insert(id.clone(), now);
                        diff.values.push(id.clone());
                    }
                    if old != &node {
                        diff.changed.push(id.clone());
                    }
                } else {
                    self.value_updates.insert(id.clone(), now);
                    diff.added.push(id.clone());
                }
                if node.focused {
                    focused = Some(id.clone());
                }
                children
                    .entry(node.parent.clone())
                    .or_default()
                    .push(id.clone());
                nodes.insert(id, node);
            }
            diff.removed.extend(
                self.nodes
                    .keys()
                    .filter(|id| !nodes.contains_key(*id))
                    .cloned(),
            );
            for id in &diff.removed {
                self.value_updates.remove(id);
            }
            diff.changed_children.extend(
                children
                    .keys()
                    .filter(|p| children.get(*p) != self.children.get(*p))
                    .cloned(),
            );
            diff.changed_children.extend(
                self.children
                    .keys()
                    .filter(|p| !children.contains_key(*p))
                    .cloned(),
            );
            diff.focus_changed = self.focused != focused;
            self.nodes = nodes;
            self.children = children;
            self.focused = focused;
            diff
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "linux", windows))]
mod frame {
    use super::registry::{Id, Node, Rect};
    use super::*;
    #[cfg(any(target_os = "linux", windows))]
    use crate::a11y_accesskit::Bridge;
    #[cfg(target_os = "macos")]
    use crate::a11y_mac::Bridge;
    use gpui::{AnyElement, Element, GlobalElementId, InspectorElementId, IntoElement, LayoutId};
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::panic::Location;

    #[derive(Default)]
    struct Frame {
        entries: Vec<(Id, Node)>,
        actions: HashMap<Id, Action>,
        scope: Option<Id>,
        modal: Option<Id>,
        #[cfg(any(target_os = "linux", windows))]
        scroll: Option<gpui::ScrollHandle>,
    }

    impl Frame {
        fn restrict_to_modal(&mut self) {
            if let Some(modal) = &self.modal {
                let mut visible = std::collections::HashSet::new();
                self.entries.retain_mut(|(id, node)| {
                    if id == modal {
                        node.parent = None;
                    } else if !node.parent.as_ref().is_some_and(|p| visible.contains(p)) {
                        return false;
                    }
                    visible.insert(id.clone());
                    true
                });
                self.actions.retain(|id, _| visible.contains(id));
            }
        }
    }

    pub(super) struct LayoutBounds {
        visible: Bounds<Pixels>,
        #[cfg(any(target_os = "linux", windows))]
        original: Bounds<Pixels>,
    }

    impl LayoutBounds {
        pub(super) fn new(bounds: Bounds<Pixels>, window: &mut Window, _: &mut App) -> Self {
            Self::clipped(bounds, window)
        }

        fn clipped(bounds: Bounds<Pixels>, window: &Window) -> Self {
            Self {
                visible: bounds.intersect(&window.content_mask().bounds),
                #[cfg(any(target_os = "linux", windows))]
                original: bounds,
            }
        }

        fn unclipped(bounds: Bounds<Pixels>) -> Self {
            Self {
                visible: bounds,
                #[cfg(any(target_os = "linux", windows))]
                original: bounds,
            }
        }
    }

    pub(super) struct Scope {
        child: AnyElement,
        node: Option<A11y>,
        at: &'static Location<'static>,
    }

    impl Scope {
        pub(super) fn new(child: AnyElement, node: A11y, at: &'static Location<'static>) -> Self {
            Self {
                child,
                node: Some(node),
                at,
            }
        }
    }

    fn scrollbar(
        node: &A11y,
        bounds: Bounds<Pixels>,
        handle: gpui::ScrollHandle,
    ) -> Option<(A11y, Bounds<Pixels>)> {
        let max = f64::from(f32::from(handle.max_offset().height));
        if max <= 0. {
            return None;
        }
        let id = ElementId::NamedChild(Box::new(node.id.clone()), "scroll".into());
        let current = -f64::from(f32::from(handle.offset().y)) / max;
        let page = f64::from(f32::from(bounds.size.height)) * 0.9 / max;
        let spec = A11y::new(id, Role::ScrollBar, &node.label)
            .number(current.clamp(0., 1.), (0., 1.), None)
            .adjust(move |request, window, _| {
                let offset = handle.offset();
                let current = -f64::from(f32::from(offset.y)) / max;
                let target = match *request {
                    Request::Increment => current + page,
                    Request::Decrement => current - page,
                    Request::Number(value) => value,
                    _ => return,
                };
                handle.set_offset(gpui::point(
                    offset.x,
                    gpui::px((-target.clamp(0., 1.) * max) as f32),
                ));
                window.refresh();
            });
        let mut track = bounds;
        track.size.width = gpui::px(8.).min(bounds.size.width);
        track.origin.x = bounds.right() - track.size.width;
        Some((spec, track))
    }

    impl IntoElement for Scope {
        type Element = Self;

        fn into_element(self) -> Self {
            self
        }
    }

    impl Element for Scope {
        type RequestLayoutState = ();
        type PrepaintState = LayoutBounds;

        fn id(&self) -> Option<ElementId> {
            None
        }

        fn source_location(&self) -> Option<&'static Location<'static>> {
            None
        }

        fn request_layout(
            &mut self,
            _: Option<&GlobalElementId>,
            _: Option<&InspectorElementId>,
            window: &mut Window,
            cx: &mut App,
        ) -> (LayoutId, ()) {
            (self.child.request_layout(window, cx), ())
        }

        fn prepaint(
            &mut self,
            _: Option<&GlobalElementId>,
            _: Option<&InspectorElementId>,
            bounds: Bounds<Pixels>,
            _: &mut (),
            window: &mut Window,
            cx: &mut App,
        ) -> LayoutBounds {
            self.child.prepaint(window, cx);
            LayoutBounds::clipped(bounds, window)
        }

        fn paint(
            &mut self,
            _: Option<&GlobalElementId>,
            _: Option<&InspectorElementId>,
            _: Bounds<Pixels>,
            _: &mut (),
            bounds: &mut LayoutBounds,
            window: &mut Window,
            cx: &mut App,
        ) {
            let mut node = self.node.take().expect("accessibility scope painted twice");
            let scroll = node.scroll.take();
            let scrollbar = scroll
                .clone()
                .and_then(|handle| scrollbar(&node, bounds.visible, handle));
            let modal = node.role == Role::Dialog;
            let id = record(node, self.at, bounds, window, cx);
            let window_id = window.window_handle().window_id();
            #[cfg(any(target_os = "linux", windows))]
            let mut outer_scroll = None;
            let outer = FRAMES.with_borrow_mut(|frames| {
                let frame = frames.get_mut(&window_id)?;
                if modal {
                    frame.modal.clone_from(&id);
                }
                #[cfg(any(target_os = "linux", windows))]
                if let Some(scroll) = scroll {
                    outer_scroll = Some(frame.scroll.replace(scroll));
                }
                std::mem::replace(&mut frame.scope, id)
            });
            self.child.paint(window, cx);
            if let Some((scrollbar, bounds)) = scrollbar {
                record(
                    scrollbar,
                    self.at,
                    &LayoutBounds::unclipped(bounds),
                    window,
                    cx,
                );
            }
            FRAMES.with_borrow_mut(|frames| {
                if let Some(frame) = frames.get_mut(&window_id) {
                    frame.scope = outer;
                    #[cfg(any(target_os = "linux", windows))]
                    if let Some(outer_scroll) = outer_scroll {
                        frame.scroll = outer_scroll;
                    }
                }
            });
        }
    }

    #[derive(Clone)]
    pub(crate) struct Action {
        pub(crate) bounds: Bounds<Pixels>,
        pub(crate) focus: Option<FocusHandle>,
        pub(crate) handler: Option<Handler>,
        #[cfg(any(target_os = "linux", windows))]
        pub(crate) scroll: Option<(gpui::ScrollHandle, Bounds<Pixels>)>,
    }

    thread_local! {
        static FRAMES: RefCell<HashMap<gpui::WindowId, Frame>> = RefCell::default();
    }

    pub(crate) fn begin(native: &Rc<RefCell<Bridge>>, window: &Window, cx: &mut App) {
        native.borrow_mut().listen(native, window, cx);
        let id = window.window_handle().window_id();
        FRAMES.with_borrow_mut(|frames| {
            frames.insert(id, Frame::default());
        });
        let native = Rc::downgrade(native);
        window.defer(cx, move |window, _| {
            let frame = FRAMES.with_borrow_mut(|frames| frames.remove(&id));
            if let (Some(mut frame), Some(native)) = (frame, native.upgrade()) {
                frame.restrict_to_modal();
                native
                    .borrow_mut()
                    .sync(window, frame.entries, frame.actions);
            }
        });
    }

    pub(crate) fn record(
        spec: A11y,
        at: &'static Location<'static>,
        layout: &LayoutBounds,
        window: &Window,
        _: &App,
    ) -> Option<Id> {
        let bounds = layout.visible;
        let to_f64 = |p: Pixels| f64::from(f32::from(p));
        let rect = Rect {
            x: to_f64(bounds.origin.x),
            y: to_f64(bounds.origin.y),
            width: to_f64(bounds.size.width),
            height: to_f64(bounds.size.height),
        };
        if rect.width <= 0. || rect.height <= 0. {
            return None;
        }
        FRAMES.with_borrow_mut(|frames| {
            let frame = frames.get_mut(&window.window_handle().window_id())?;
            let id = Id(at, spec.id);
            #[cfg(any(target_os = "linux", windows))]
            let scroll = frame.scroll.as_ref().filter(|handle| {
                let max = handle.max_offset();
                spec.role != Role::ScrollBar
                    && (max.width > gpui::px(0.) || max.height > gpui::px(0.))
            });
            let node = Node {
                role: spec.role,
                label: spec.label,
                help: spec.help,
                value: spec.value,
                selected: spec.selected,
                disabled: spec.disabled,
                expanded: spec.expanded,
                focused: spec
                    .focus
                    .as_ref()
                    .is_some_and(|focus| focus.is_focused(window)),
                focusable: spec.focus.is_some(),
                can_press: spec.can_press,
                can_set: spec.can_set,
                #[cfg(any(target_os = "linux", windows))]
                can_scroll: scroll.is_some(),
                #[cfg(all(target_os = "macos", test))]
                can_scroll: false,
                bounds: rect,
                parent: frame.scope.clone(),
                live_value: spec.live_value,
            };
            let actionable = spec.handler.is_some() || spec.focus.is_some();
            #[cfg(any(target_os = "linux", windows))]
            let actionable = actionable || scroll.is_some();
            if !spec.disabled && actionable {
                frame.actions.entry(id.clone()).or_insert(Action {
                    bounds,
                    focus: spec.focus,
                    handler: spec.handler,
                    #[cfg(any(target_os = "linux", windows))]
                    scroll: scroll.cloned().map(|handle| (handle, layout.original)),
                });
            }
            frame.entries.push((id.clone(), node));
            Some(id)
        })
    }
}

#[cfg(any(target_os = "macos", target_os = "linux", windows))]
pub(crate) use frame::Action;

#[cfg(test)]
mod tests {
    use super::registry::{Id, Node, Rect, Registry};
    use super::{Role, Value};
    use std::panic::Location;
    use std::time::{Duration, Instant};

    fn id(key: &'static str) -> Id {
        // Render helpers pass this same call site for each member of a list.
        fn row_site() -> &'static Location<'static> {
            Location::caller()
        }
        Id(row_site(), key.into())
    }

    fn node(role: Role, label: &str, parent: Option<Id>) -> Node {
        Node {
            role,
            label: label.into(),
            help: None,
            value: None,
            selected: false,
            disabled: false,
            expanded: None,
            focused: false,
            focusable: false,
            can_press: false,
            can_set: false,
            can_scroll: false,
            bounds: Rect::default(),
            parent,
            live_value: false,
        }
    }

    #[test]
    fn keys_stay_stable_as_rows_reorder_and_children_keep_their_parent() {
        let now = Instant::now();
        let mut registry = Registry::default();
        let list = id("videos");
        let a = id("path-a");
        let b = id("path-b");
        let group = (list.clone(), node(Role::List, "Videos", None));
        let first = (a.clone(), node(Role::Row, "First", Some(list.clone())));
        let second = (b.clone(), node(Role::Row, "Second", Some(list.clone())));
        let initial = registry.update(vec![group.clone(), first.clone(), second.clone()], now);
        assert_eq!(initial.added, [list.clone(), a.clone(), b.clone()]);
        assert_eq!(registry.children[&None], std::slice::from_ref(&list));
        assert_eq!(
            registry.children[&Some(list.clone())],
            [a.clone(), b.clone()]
        );

        let reordered = registry.update(vec![group, second, first], now);
        assert!(reordered.added.is_empty());
        assert!(reordered.changed.is_empty());
        assert!(reordered.removed.is_empty());
        assert_eq!(reordered.changed_children, [Some(list.clone())]);
        assert_eq!(registry.children[&Some(list)], [b, a]);
    }

    #[test]
    fn diff_reports_changes_removals_additions_and_focus() {
        let now = Instant::now();
        let mut registry = Registry::default();
        let play = id("play");
        let old = id("old");
        let next = id("next");
        let playing = node(Role::Toggle, "Pause", None);
        registry.update(
            vec![
                (play.clone(), playing.clone()),
                (old.clone(), node(Role::Button, "Previous", None)),
            ],
            now,
        );

        let mut paused = playing;
        paused.label = "Play".into();
        paused.focused = true;
        paused.value = Some(Value::Checked(false));
        let diff = registry.update(
            vec![
                (play.clone(), paused),
                (next.clone(), node(Role::Button, "Next", None)),
            ],
            now,
        );
        assert_eq!(diff.added, [next]);
        assert_eq!(diff.changed, std::slice::from_ref(&play));
        assert_eq!(diff.removed, [old]);
        assert_eq!(diff.values, std::slice::from_ref(&play));
        assert!(diff.focus_changed);
        assert_eq!(registry.focused, Some(play));
    }

    #[test]
    fn time_updates_are_throttled_without_delaying_other_state() {
        let now = Instant::now();
        let mut registry = Registry::default();
        let id = id("seek");
        let time = |current| {
            Some(Value::Number {
                current,
                min: 0.,
                max: 120.,
                description: None,
            })
        };
        let mut seek = node(Role::Slider, "Position", None);
        seek.live_value = true;
        seek.value = time(0.);
        registry.update(vec![(id.clone(), seek.clone())], now);
        seek.value = time(0.2);
        seek.focused = true;
        let early = registry.update(
            vec![(id.clone(), seek.clone())],
            now + Duration::from_millis(200),
        );
        assert!(early.focus_changed);
        assert!(early.values.is_empty());
        assert_eq!(registry.nodes[&id].value, time(0.));

        seek.value = time(0.3);
        let later = registry.update(vec![(id.clone(), seek)], now + Duration::from_millis(300));
        assert_eq!(registry.nodes[&id].value, time(0.3));
        assert_eq!(later.values, [id]);
    }

    #[test]
    fn gpui_points_convert_to_appkit_points_on_a_retina_view() {
        let (backing_width, backing_height, scale) = (2200., 1480., 2.);
        let view = Rect {
            x: 3.,
            y: 4.,
            width: backing_width / scale,
            height: backing_height / scale,
        };
        let control = Rect {
            x: 40.,
            y: 25.,
            width: 200.,
            height: 35.,
        };
        assert_eq!(
            control.in_view(view, true),
            Rect {
                x: 43.,
                y: 29.,
                ..control
            }
        );
        assert_eq!(
            control.in_view(view, false),
            Rect {
                x: 43.,
                y: 684.,
                ..control
            }
        );
    }
}
