use crate::a11y::registry::{Id, Node, Rect as LayoutRect, Registry};
use crate::a11y::{Request, Role, Value};
use accesskit::{
    Action, ActionData, ActionRequest, Affine, Live, Node as Accessible, NodeId, Rect,
    Role as Kind, Toggled, TreeId, TreeInfo, TreeUpdate,
};
use std::collections::{HashMap, HashSet};
use std::time::Instant;

const ROOT: NodeId = NodeId(0);
/// Live regions count down from here; registry nodes count up from 1.
const LIVE_REGIONS: u64 = u64::MAX;

impl From<LayoutRect> for Rect {
    fn from(rect: LayoutRect) -> Self {
        Self::new(rect.x, rect.y, rect.x + rect.width, rect.y + rect.height)
    }
}

#[derive(Default)]
pub(super) struct Translation {
    registry: Registry,
    // Keep IDs for the window's lifetime, including rows hidden by a modal or
    // temporarily scrolled out of the virtual list.
    ids: HashMap<Id, NodeId>,
    geometry: Option<(Rect, f64)>,
    /// What to announce with the next update.
    announcements: Vec<String>,
    /// The live region that spoke the last announcement, kept so a screen
    /// reader can still read its name when it handles the event.
    live_region: Option<NodeId>,
    spoken: u64,
}

impl Translation {
    pub(super) fn id(&self, id: &Id) -> NodeId {
        self.ids[id]
    }

    /// Queues `text` for the screen reader. The next update adds it as a new
    /// live region under the window, which AccessKit reports as an AT-SPI
    /// announcement or a UI Automation live region change. A new node each
    /// time makes a repeat ("Paused" twice) speak again.
    pub(super) fn announce(&mut self, text: &str) {
        if !text.is_empty() {
            self.announcements.push(text.to_owned());
        }
    }

    fn live_region(&mut self) -> Option<(NodeId, Accessible)> {
        if self.announcements.is_empty() {
            return None;
        }
        let mut text = String::new();
        for announcement in self.announcements.drain(..) {
            if !text.is_empty() {
                // Said together, as sentences, so the second doesn't cut
                // off the first.
                if !text.ends_with(['.', '!', '?', '…']) {
                    text.push('.');
                }
                text.push(' ');
            }
            text.push_str(&announcement);
        }
        self.spoken += 1;
        let mut node = Accessible::new(Kind::Label);
        node.set_value(text);
        node.set_live(Live::Assertive);
        Some((NodeId(LIVE_REGIONS - self.spoken), node))
    }

    pub(super) fn update(
        &mut self,
        entries: Vec<(Id, Node)>,
        bounds: Rect,
        scale: f64,
        now: Instant,
        published: &mut Published,
    ) -> bool {
        let diff = self.registry.update(entries, now);
        for id in &diff.added {
            let next = NodeId(self.ids.len() as u64 + 1);
            self.ids.entry(id.clone()).or_insert(next);
        }

        let live_region = self.live_region();
        if let Some((id, _)) = &live_region
            && let Some(old) = self.live_region.replace(*id)
        {
            published.nodes.remove(&old);
        }
        let geometry = (bounds, scale);
        let root_changed = self.geometry != Some(geometry)
            || diff.changed_children.contains(&None)
            || live_region.is_some();
        self.geometry = Some(geometry);

        let changed = diff
            .added
            .iter()
            .chain(&diff.changed)
            .chain(diff.changed_children.iter().flatten())
            .filter(|id| self.registry.nodes.contains_key(*id))
            .collect::<HashSet<_>>();
        let mut nodes = Vec::with_capacity(changed.len() + usize::from(root_changed));
        for id in changed {
            let mut node = translate(&self.registry.nodes[id]);
            node.set_children(self.children(Some(id.clone())));
            nodes.push((self.id(id), node));
        }
        if root_changed {
            let mut root = Accessible::new(Kind::Window);
            root.set_label("Flick");
            root.set_bounds(bounds);
            let mut children = self.children(None);
            children.extend(self.live_region);
            root.set_children(children);
            if scale != 1. {
                root.set_transform(Affine::scale(scale));
            }
            nodes.push((ROOT, root));
        }
        nodes.extend(live_region);

        let focus = self
            .registry
            .focused
            .as_ref()
            .map_or(ROOT, |id| self.id(id));
        for id in diff.removed {
            published.nodes.remove(&self.id(&id));
        }
        published.update(nodes, focus)
    }

    fn children(&self, parent: Option<Id>) -> Vec<NodeId> {
        self.registry
            .children
            .get(&parent)
            .into_iter()
            .flatten()
            .map(|id| self.id(id))
            .collect()
    }
}

pub(super) struct Published {
    nodes: HashMap<NodeId, Accessible>,
    focus: NodeId,
    pending: Option<TreeUpdate>,
}

impl Default for Published {
    fn default() -> Self {
        Self {
            nodes: HashMap::new(),
            focus: ROOT,
            pending: None,
        }
    }
}

impl Published {
    fn update(&mut self, mut nodes: Vec<(NodeId, Accessible)>, focus: NodeId) -> bool {
        let initial = !self.nodes.contains_key(&ROOT);
        nodes.retain(|(id, node)| self.nodes.get(id) != Some(node));
        if nodes.is_empty() && self.focus == focus {
            return false;
        }
        self.nodes.extend(nodes.iter().cloned());
        self.focus = focus;
        self.pending = Some(TreeUpdate {
            nodes,
            tree: initial.then(|| TreeInfo::new(ROOT)),
            tree_id: TreeId::ROOT,
            focus,
        });
        true
    }

    pub(super) fn activate(&mut self) -> Option<TreeUpdate> {
        if self.nodes.is_empty() {
            return None;
        }
        // Activation can race with publication on the Linux bus thread. The
        // snapshot already includes the pending delta, so consume it here.
        self.pending = None;
        Some(TreeUpdate {
            nodes: self
                .nodes
                .iter()
                .map(|(&id, node)| (id, node.clone()))
                .collect(),
            tree: Some(TreeInfo::new(ROOT)),
            tree_id: TreeId::ROOT,
            focus: self.focus,
        })
    }

    pub(super) fn take_update(&mut self) -> TreeUpdate {
        self.pending.take().unwrap_or_else(|| TreeUpdate {
            nodes: Vec::new(),
            tree: None,
            tree_id: TreeId::ROOT,
            focus: self.focus,
        })
    }

    pub(super) fn request(&self, request: ActionRequest) -> Option<Request> {
        if request.target_tree != TreeId::ROOT {
            return None;
        }
        let node = self.nodes.get(&request.target_node)?;
        if !node.supports_action(request.action) || node.is_disabled() {
            return None;
        }
        match (request.action, request.data) {
            (Action::Click, None) => Some(Request::Press),
            // UI Automation offers ExpandCollapse instead of Invoke on a
            // button with an expanded state; pressing it toggles the menu.
            (Action::Expand, None) if node.is_expanded() == Some(false) => Some(Request::Press),
            (Action::Collapse, None) if node.is_expanded() == Some(true) => Some(Request::Press),
            (Action::Focus, None) => Some(Request::Focus),
            (Action::Increment, None) => Some(Request::Increment),
            (Action::Decrement, None) => Some(Request::Decrement),
            (Action::ScrollIntoView, None | Some(ActionData::ScrollHint(_))) => {
                Some(Request::ScrollIntoView)
            }
            (Action::SetValue, Some(ActionData::NumericValue(value)))
                if value.is_finite() && node.numeric_value().is_some() =>
            {
                Some(Request::Number(value))
            }
            (Action::SetValue, Some(ActionData::Value(value)))
                if node.role() == Kind::TextInput =>
            {
                Some(Request::Text(value.into()))
            }
            _ => None,
        }
    }
}

fn translate(source: &Node) -> Accessible {
    let kind = match source.role {
        Role::Button => Kind::Button,
        Role::Toggle => Kind::CheckBox,
        Role::Slider => Kind::Slider,
        Role::Field => Kind::TextInput,
        Role::Text => Kind::Label,
        Role::Heading => Kind::Heading,
        Role::List => Kind::List,
        Role::Row => Kind::ListItem,
        Role::Tab => Kind::Tab,
        Role::Menu => Kind::Menu,
        Role::MenuItem => Kind::MenuItem,
        Role::Group => Kind::Group,
        Role::Dialog => Kind::Dialog,
        Role::Image => Kind::Image,
        Role::ScrollArea => Kind::ScrollView,
        Role::ScrollBar => Kind::ScrollBar,
    };
    let mut node = Accessible::new(kind);
    if kind == Kind::Label {
        node.set_value(source.label.as_str());
    } else {
        node.set_label(source.label.as_str());
    }
    node.set_bounds(source.bounds.into());
    if let Some(help) = &source.help {
        node.set_description(help.as_str());
    }
    if source.selected || matches!(kind, Kind::Tab | Kind::ListItem) {
        node.set_selected(source.selected);
    }
    if let Some(expanded) = source.expanded {
        node.set_expanded(expanded);
    }
    if kind == Kind::Dialog {
        // The frame already drops everything outside an open modal.
        node.set_modal();
    }
    match &source.value {
        Some(Value::Text(text)) => node.set_value(text.as_str()),
        Some(Value::Checked(checked)) => node.set_toggled(if *checked {
            Toggled::True
        } else {
            Toggled::False
        }),
        Some(Value::Number {
            current,
            min,
            max,
            description,
        }) => {
            node.set_numeric_value(*current);
            node.set_min_numeric_value(*min);
            node.set_max_numeric_value(*max);
            if let Some(description) = description {
                node.set_value(description.as_str());
            }
        }
        None => {}
    }
    if matches!(kind, Kind::TextInput | Kind::Slider | Kind::ScrollBar) && !source.can_set {
        node.set_read_only();
    }
    if source.disabled {
        node.set_disabled();
    } else {
        if source.can_press {
            node.add_action(Action::Click);
            if source.expanded.is_some() {
                node.add_action(Action::Expand);
                node.add_action(Action::Collapse);
            }
        }
        if source.focusable {
            node.add_action(Action::Focus);
        }
        if source.can_set {
            node.add_action(Action::SetValue);
            if matches!(source.value, Some(Value::Number { .. })) {
                node.add_action(Action::Increment);
                node.add_action(Action::Decrement);
            }
        }
        if source.can_scroll {
            node.add_action(Action::ScrollIntoView);
        }
    }
    node
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::panic::Location;
    use std::time::Duration;

    fn id(name: &'static str) -> Id {
        Id(Location::caller(), name.into())
    }

    fn source(role: Role, label: &str) -> Node {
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
            bounds: LayoutRect {
                x: 10.,
                y: 20.,
                width: 100.,
                height: 30.,
            },
            parent: None,
            live_value: false,
        }
    }

    #[test]
    fn controls_expose_roles_states_values_and_actions() {
        let mut slider = source(Role::Slider, "Position");
        slider.value = Some(Value::Number {
            current: 30.,
            min: 0.,
            max: 120.,
            description: Some("0:30".into()),
        });
        slider.can_set = true;
        slider.focusable = true;
        slider.can_scroll = true;
        slider.help = Some("Seek in the video".into());
        let node = translate(&slider);
        assert_eq!(node.role(), Kind::Slider);
        assert_eq!(node.label(), Some("Position"));
        assert_eq!(node.description(), Some("Seek in the video"));
        assert_eq!(node.bounds(), Some(Rect::new(10., 20., 110., 50.)));
        assert_eq!(node.value(), Some("0:30"));
        assert_eq!(node.numeric_value(), Some(30.));
        assert_eq!(node.min_numeric_value(), Some(0.));
        assert_eq!(node.max_numeric_value(), Some(120.));
        for action in [
            Action::SetValue,
            Action::Increment,
            Action::Decrement,
            Action::Focus,
            Action::ScrollIntoView,
        ] {
            assert!(node.supports_action(action));
        }

        let mut toggle = source(Role::Toggle, "Play");
        toggle.value = Some(Value::Checked(false));
        toggle.expanded = Some(false);
        toggle.can_press = true;
        let node = translate(&toggle);
        assert_eq!(node.role(), Kind::CheckBox);
        assert_eq!(node.toggled(), Some(Toggled::False));
        assert_eq!(node.is_expanded(), Some(false));
        for action in [Action::Click, Action::Expand, Action::Collapse] {
            assert!(node.supports_action(action));
        }
        toggle.disabled = true;
        let node = translate(&toggle);
        assert!(node.is_disabled());
        assert!(!node.supports_action(Action::Click));
        assert!(!node.supports_action(Action::Expand));

        let plain = translate(&Node {
            can_press: true,
            ..source(Role::Button, "Open")
        });
        assert!(plain.supports_action(Action::Click));
        assert!(!plain.supports_action(Action::Expand));
        assert!(!plain.is_modal());
        let dialog = translate(&source(Role::Dialog, "Delete this video?"));
        assert_eq!(dialog.role(), Kind::Dialog);
        assert!(dialog.is_modal());

        let mut field = source(Role::Field, "Search library");
        field.value = Some(Value::Text("test movie".into()));
        let node = translate(&field);
        assert_eq!(node.role(), Kind::TextInput);
        assert_eq!(node.label(), Some("Search library"));
        assert_eq!(node.value(), Some("test movie"));
        assert!(node.is_read_only());

        let tab = source(Role::Tab, "Home");
        assert_eq!(translate(&tab).is_selected(), Some(false));
        let tab = Node {
            selected: true,
            ..tab
        };
        assert_eq!(translate(&tab).is_selected(), Some(true));
        assert_eq!(
            translate(&source(Role::Text, "Empty library")).value(),
            Some("Empty library")
        );
        assert_eq!(
            translate(&source(Role::Row, "Episode")).role(),
            Kind::ListItem
        );
    }

    #[test]
    fn publishes_deltas_with_stable_ids_child_order_focus_and_throttling() {
        let now = Instant::now();
        let bounds = Rect::new(0., 0., 800., 600.);
        let mut translation = Translation::default();
        let mut published = Published::default();
        let list = id("list");
        let slider = id("position");
        let tab = id("home");
        let mut entries = vec![
            (list.clone(), source(Role::List, "Library")),
            (
                slider.clone(),
                Node {
                    value: Some(Value::Number {
                        current: 1.,
                        min: 0.,
                        max: 100.,
                        description: None,
                    }),
                    parent: Some(list.clone()),
                    live_value: true,
                    ..source(Role::Slider, "Position")
                },
            ),
            (
                tab.clone(),
                Node {
                    parent: Some(list.clone()),
                    focusable: true,
                    ..source(Role::Tab, "Home")
                },
            ),
        ];
        assert!(translation.update(entries.clone(), bounds, 1., now, &mut published));
        let list_id = translation.id(&list);
        let slider_id = translation.id(&slider);
        let tab_id = translation.id(&tab);
        let initial = published.activate().unwrap();
        assert_eq!(initial.tree.unwrap().root, ROOT);
        assert_eq!(initial.focus, ROOT);
        assert_eq!(initial.nodes.len(), 4);
        assert!(published.take_update().nodes.is_empty());
        assert_eq!(published.nodes[&ROOT].children(), &[list_id]);
        assert_eq!(published.nodes[&list_id].children(), &[slider_id, tab_id]);

        assert!(!translation.update(entries.clone(), bounds, 1., now, &mut published));
        let Some(Value::Number { current, .. }) = &mut entries[1].1.value else {
            unreachable!();
        };
        *current = 2.;
        assert!(!translation.update(
            entries.clone(),
            bounds,
            1.,
            now + Duration::from_millis(100),
            &mut published
        ));

        entries[2].1.focused = true;
        assert!(translation.update(
            entries.clone(),
            bounds,
            1.,
            now + Duration::from_millis(150),
            &mut published
        ));
        let delta = published.take_update();
        assert_eq!(delta.focus, tab_id);
        assert!(delta.nodes.is_empty());
        assert!(delta.tree.is_none());

        entries.swap(1, 2);
        assert!(translation.update(
            entries.clone(),
            bounds,
            1.,
            now + Duration::from_secs(1),
            &mut published
        ));
        let delta = published.take_update();
        let delta = delta.nodes.into_iter().collect::<HashMap<_, _>>();
        assert_eq!(delta.len(), 2);
        assert_eq!(delta[&list_id].children(), &[tab_id, slider_id]);
        assert_eq!(delta[&slider_id].numeric_value(), Some(2.));

        let saved = entries.pop().unwrap();
        assert!(translation.update(
            entries.clone(),
            bounds,
            1.,
            now + Duration::from_secs(2),
            &mut published
        ));
        assert!(!published.nodes.contains_key(&slider_id));
        assert_eq!(published.take_update().nodes[0].1.children(), &[tab_id]);
        entries.push(saved);
        assert!(translation.update(
            entries,
            bounds,
            1.,
            now + Duration::from_secs(3),
            &mut published
        ));
        assert_eq!(translation.id(&slider), slider_id);
        assert!(published.nodes.contains_key(&slider_id));
    }

    #[test]
    fn announcements_publish_a_new_live_region_each_time() {
        let now = Instant::now();
        let bounds = Rect::new(0., 0., 800., 600.);
        let mut translation = Translation::default();
        let mut published = Published::default();
        let home = id("home");
        let entries = vec![(home.clone(), source(Role::Tab, "Home"))];
        assert!(translation.update(entries.clone(), bounds, 1., now, &mut published));
        published.take_update();
        let home_id = translation.id(&home);

        // An empty announcement says nothing and publishes nothing.
        translation.announce("");
        assert!(!translation.update(entries.clone(), bounds, 1., now, &mut published));

        translation.announce("Settings");
        assert!(translation.update(entries.clone(), bounds, 1., now, &mut published));
        let delta = published.take_update().nodes;
        let (first, region) = delta
            .iter()
            .find(|(_, node)| node.live() == Some(Live::Assertive))
            .expect("a live region");
        assert_eq!(region.role(), Kind::Label);
        assert_eq!(region.value(), Some("Settings"));
        let root = &delta.iter().find(|(id, _)| *id == ROOT).unwrap().1;
        assert_eq!(root.children(), &[home_id, *first]);

        // The same words again are a new node, so they are spoken again;
        // the old region leaves the tree.
        translation.announce("Paused");
        translation.announce("Volume 80%");
        assert!(translation.update(entries.clone(), bounds, 1., now, &mut published));
        let delta = published.take_update().nodes;
        let (second, region) = delta
            .iter()
            .find(|(_, node)| node.live() == Some(Live::Assertive))
            .unwrap();
        assert_ne!(second, first);
        assert_eq!(region.value(), Some("Paused. Volume 80%"));
        assert!(!published.nodes.contains_key(first));
        let root = &delta.iter().find(|(id, _)| *id == ROOT).unwrap().1;
        assert_eq!(root.children(), &[home_id, *second]);

        // Later updates keep the last region under the root.
        let more = vec![
            (home.clone(), source(Role::Tab, "Home")),
            (id("settings"), source(Role::Tab, "Settings")),
        ];
        assert!(translation.update(more, bounds, 1., now, &mut published));
        let root = &published.nodes[&ROOT];
        assert_eq!(root.children().last(), Some(second));
        assert_eq!(root.children().len(), 3);
        assert!(published.activate().unwrap().nodes.len() == 4);
    }

    #[test]
    fn action_requests_validate_the_target_and_value_type() {
        let mut tree = Published::default();
        let mut slider = source(Role::Slider, "Volume");
        slider.value = Some(Value::Number {
            current: 80.,
            min: 0.,
            max: 100.,
            description: None,
        });
        slider.can_set = true;
        slider.can_scroll = true;
        let mut field = source(Role::Field, "Search library");
        field.can_set = true;
        field.focusable = true;
        let mut button = source(Role::Button, "Settings");
        button.can_press = true;
        let mut disabled = button.clone();
        disabled.disabled = true;
        let mut menu = button.clone();
        menu.expanded = Some(false);
        let open_menu = Node {
            expanded: Some(true),
            ..menu.clone()
        };
        for (id, node) in [
            (1, slider),
            (2, field),
            (3, button),
            (4, disabled),
            (6, menu),
            (7, open_menu),
        ] {
            tree.nodes.insert(NodeId(id), translate(&node));
        }

        let request = |id, action, data| {
            tree.request(ActionRequest {
                action,
                data,
                target_tree: TreeId::ROOT,
                target_node: NodeId(id),
            })
        };
        assert!(matches!(
            request(1, Action::Increment, None),
            Some(Request::Increment)
        ));
        assert!(matches!(
            request(1, Action::Decrement, None),
            Some(Request::Decrement)
        ));
        assert!(matches!(
            request(1, Action::SetValue, Some(ActionData::NumericValue(40.))),
            Some(Request::Number(40.))
        ));
        assert!(matches!(
            request(1, Action::ScrollIntoView, None),
            Some(Request::ScrollIntoView)
        ));
        assert!(
            request(
                1,
                Action::SetValue,
                Some(ActionData::NumericValue(f64::NAN))
            )
            .is_none()
        );
        assert!(request(1, Action::SetValue, Some(ActionData::Value("40".into()))).is_none());
        assert!(
            matches!(request(2, Action::SetValue, Some(ActionData::Value("film".into()))), Some(Request::Text(text)) if text == "film")
        );
        assert!(matches!(
            request(2, Action::Focus, None),
            Some(Request::Focus)
        ));
        assert!(matches!(
            request(3, Action::Click, None),
            Some(Request::Press)
        ));
        assert!(request(4, Action::Click, None).is_none());
        assert!(request(5, Action::Click, None).is_none());
        // A closed menu button only expands, an open one only collapses.
        assert!(request(3, Action::Expand, None).is_none());
        assert!(matches!(
            request(6, Action::Expand, None),
            Some(Request::Press)
        ));
        assert!(request(6, Action::Collapse, None).is_none());
        assert!(matches!(
            request(7, Action::Collapse, None),
            Some(Request::Press)
        ));
        assert!(request(7, Action::Expand, None).is_none());
    }
}
