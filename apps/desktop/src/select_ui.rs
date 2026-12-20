//! Settings' dropdowns: a button showing the current choice that opens a
//! list beneath it. The language lists have a search field; the others are
//! a few options. One is open at a time, drawn above the page.

use super::{
    chrome_ui::{button_frame, button_look, menu_item, popover},
    *,
};
use crate::i18n::{Language, tr, trf};
use flick_fetch::subtitles::LANGUAGES as SUBTITLE_LANGUAGES;
use gpui::{AnyElement, MouseDownEvent, ScrollHandle, deferred, point};

/// What choosing an option does.
pub(super) type ChoiceAction = Rc<dyn Fn(&mut Flick, &mut Window, &mut Context<Flick>)>;

#[derive(Clone)]
pub(super) enum MenuKind {
    /// The interface language.
    Language,
    /// A language to add to those subtitles are searched in: one of
    /// OpenSubtitles' languages.
    SubtitleLanguage,
    /// One of a few options, the current one checked.
    Choice {
        options: Rc<[(SharedString, ChoiceAction)]>,
        selected: Option<usize>,
    },
}

impl MenuKind {
    fn searchable(&self) -> bool {
        matches!(self, Self::Language | Self::SubtitleLanguage)
    }
}

/// One row of the open list.
#[derive(Clone, Copy)]
enum Entry {
    Language(Language),
    /// An index into OpenSubtitles' languages.
    Subtitle(usize),
    Choice(usize),
}

/// The dropdown that is open, if any: the button that opened it, what it
/// lists, its search field, its scroll position, and where the button was
/// laid out this frame.
pub(super) struct SettingsMenu {
    open: Option<(&'static str, MenuKind)>,
    /// The open dropdown's name, which its list and search field go by.
    name: &'static str,
    /// The dropdown whose list Return chose from, while that key is down.
    /// Focus is back on its button by the time the key comes up, however
    /// long it is held, and GPUI presses a focused button on key-up, which
    /// would open the list again.
    submitted: Option<&'static str>,
    filter: Entity<TextInput>,
    scroll: ScrollHandle,
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Where each dropdown's button was last drawn, so a list is sized to
    /// the room under its button in the frame it opens.
    measured: Rc<std::cell::RefCell<std::collections::HashMap<&'static str, Bounds<Pixels>>>>,
    /// The row to scroll to once the list has been laid out: GPUI scrolls
    /// to a row by where the list was last drawn, which a list just opened
    /// doesn't know yet.
    scroll_after_layout: Rc<Cell<Option<usize>>>,
}

impl SettingsMenu {
    pub(super) fn new(window: &Window, cx: &mut Context<Flick>) -> Self {
        let filter = cx.new(|cx| {
            TextInput::with_placeholder(cx, tr("Search")).with_accessibility_label(tr("Language"))
        });
        cx.subscribe_in(&filter, window, |this, _, event, window, cx| {
            match event {
                // A new filter starts at the top, and any scroll to the
                // current choice still waiting is dropped.
                InputEvent::Changed => {
                    let menu = &this.settings_menu;
                    menu.scroll_after_layout.set(None);
                    menu.scroll.set_offset(point(px(0.), px(0.)));
                    menu.scroll.scroll_to_item(0);
                }
                // Return chooses the best match.
                InputEvent::Submit => {
                    if let Some(&entry) = this.settings_menu_entries(cx).first() {
                        this.settings_menu.submitted = this
                            .settings_menu
                            .open
                            .as_ref()
                            .map(|(trigger, _)| *trigger);
                        this.pick_settings_menu(entry, window, cx);
                    }
                }
            }
            cx.notify();
        })
        .detach();
        Self {
            open: None,
            name: "",
            submitted: None,
            filter,
            scroll: ScrollHandle::new(),
            bounds: Rc::new(Cell::new(None)),
            measured: Rc::default(),
            scroll_after_layout: Rc::default(),
        }
    }

    /// Closes the list without moving focus. True when one was open.
    pub(super) fn close(&mut self) -> bool {
        self.scroll_after_layout.set(None);
        self.open.take().is_some()
    }

    pub(super) fn filter(&self) -> &Entity<TextInput> {
        &self.filter
    }

    pub(super) fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// Return came up somewhere other than the dropdown's button, or the
    /// window lost the key, whose release then goes elsewhere.
    pub(super) fn return_released(&mut self) {
        self.submitted = None;
    }

    fn is_open_at(&self, trigger: &str) -> bool {
        self.open.as_ref().is_some_and(|(id, _)| *id == trigger)
    }
}

fn menu_item_id(index: usize) -> ElementId {
    ElementId::from(("settings-menu-item", index))
}

/// The OpenSubtitles code for a language Flick is translated into, when
/// OpenSubtitles has subtitles in it. It names a few by codes of its own,
/// and tells Portuguese, Chinese, and Spanish apart by region.
fn subtitle_code(language: Language) -> Option<&'static str> {
    let code = match language.tag() {
        "pt-BR" => "pt-br",
        "pt-PT" => "pt-pt",
        "zh-Hans" => "zh-cn",
        "zh-Hant" => "zh-tw",
        "es-419" => "ea",
        "fil" => "tl",
        "ast" => "at",
        "az" => "az-az",
        "nb" => "no",
        tag => tag.split('-').next().unwrap_or_default(),
    };
    SUBTITLE_LANGUAGES
        .iter()
        .map(|&(known, _)| known)
        .find(|&known| known == code)
}

/// What an OpenSubtitles language is called in itself, when Flick is
/// translated into it.
fn subtitle_native_name(code: &str) -> Option<&'static str> {
    subtitle_flick_language(code).map(Language::label)
}

/// The language Flick is translated into that an OpenSubtitles code stands
/// for, if any.
fn subtitle_flick_language(code: &str) -> Option<Language> {
    Language::ALL
        .iter()
        .copied()
        .filter(|&language| language != Language::System)
        .find(|&language| subtitle_code(language) == Some(code))
}

/// What a saved code is called: in its own language when Flick knows it,
/// otherwise in English, or as the code when OpenSubtitles doesn't list it.
pub(super) fn subtitle_language_name(code: &str) -> String {
    subtitle_native_name(code)
        .or_else(|| {
            SUBTITLE_LANGUAGES
                .iter()
                .find(|&&(known, _)| known == code)
                .map(|&(_, english)| english)
        })
        .map_or_else(|| code.to_owned(), str::to_owned)
}

/// The codes in the saved list, in order, each once.
pub(super) fn subtitle_codes(saved: &str) -> Vec<String> {
    let mut codes: Vec<String> = Vec::new();
    for code in saved.split(',') {
        let code = code.trim().to_ascii_lowercase();
        if !code.is_empty() && !codes.contains(&code) {
            codes.push(code);
        }
    }
    codes
}

/// OpenSubtitles' languages that match `query`, leaving out those already
/// `chosen`: best match first, then by English name.
fn subtitle_search(query: &str, chosen: &[String]) -> Vec<usize> {
    let query = query.trim().to_lowercase();
    let mut found: Vec<(u8, String, usize)> = SUBTITLE_LANGUAGES
        .iter()
        .enumerate()
        .filter(|(_, (code, _))| !chosen.iter().any(|chosen| chosen == code))
        .filter_map(|(index, &(code, english))| {
            // Flick's own English name too: OpenSubtitles writes
            // "Portuguese (BR)" where Flick has "Portuguese (Brazil)".
            let flick = subtitle_flick_language(code);
            let native = flick.map_or(english, Language::label);
            let flick_english = flick.map_or(english, Language::english_name);
            let rank = crate::i18n::rank_language(code, &[native, english, flick_english], &query)?;
            Some((rank, english.to_lowercase(), index))
        })
        .collect();
    found.sort();
    found.into_iter().map(|(.., index)| index).collect()
}

impl Flick {
    /// A dropdown's button: the current choice and a chevron. Pressing it
    /// opens `kind()` beneath it, or closes it when it is open.
    pub(super) fn select_button(
        &self,
        id: &'static str,
        label: impl Into<SharedString>,
        name: &'static str,
        kind: impl Fn() -> MenuKind + 'static,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let t = cx.theme();
        let look = button_look(t, false);
        let label = label.into();
        let element_id = ElementId::from(id);
        let open = self.settings_menu.is_open_at(id);
        let bounds = self.settings_menu.bounds.clone();
        let measured = self.settings_menu.measured.clone();
        let entity = cx.entity_id();
        let el = button_frame(t, div().id(element_id.clone()), &look)
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.control_pressed = true),
            )
            .a11y_click(
                A11y::new(element_id.clone(), A11yRole::Button, name)
                    .text(&label)
                    .expanded(open)
                    .focus(self.control_handle(&element_id, cx)),
                cx.listener(move |this, event: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    // The key-up of the Return that just chose from this
                    // dropdown's list.
                    if matches!(event, ClickEvent::Keyboard(click) if click.button == gpui::KeyboardButton::Enter)
                        && this.settings_menu.submitted.take() == Some(id)
                    {
                        return;
                    }
                    if this.settings_menu.is_open_at(id) {
                        this.close_settings_menu(window, cx);
                    } else {
                        this.open_settings_menu(id, name, kind(), window, cx);
                    }
                }),
            )
            // The open list hangs from where this was laid out, and is
            // sized to the room below it, drawn again if this moves.
            .child(
                canvas(
                    move |rect, window, _| {
                        measured.borrow_mut().insert(id, rect);
                        if open && bounds.replace(Some(rect)) != Some(rect) {
                            window.on_next_frame(move |_, cx| cx.notify(entity));
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(div().whitespace_nowrap().child(label))
            .child(icon("chevron-down", 14., look.fg));
        self.focusable(el, &element_id, None, t.radius, (0., 0.), cx)
    }

    /// A dropdown of a few options, for choices with too many to sit side by
    /// side as a segmented control.
    pub(super) fn choice_select<T: Copy + PartialEq + 'static>(
        &self,
        id: &'static str,
        name: &'static str,
        options: &[(T, &'static str)],
        selected: T,
        cx: &Context<Self>,
        on_select: impl Fn(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        let on_select = Rc::new(on_select);
        let entries: Rc<[(SharedString, ChoiceAction)]> = options
            .iter()
            .map(|&(value, label)| {
                let on_select = on_select.clone();
                let action: ChoiceAction =
                    Rc::new(move |this, window, cx| on_select(this, value, window, cx));
                (SharedString::from(label), action)
            })
            .collect();
        let index = options.iter().position(|(value, _)| *value == selected);
        let label = index.map_or("", |index| options[index].1);
        self.select_button(
            id,
            label,
            name,
            move || MenuKind::Choice {
                options: entries.clone(),
                selected: index,
            },
            cx,
        )
    }

    /// The interface language's dropdown.
    pub(super) fn language_select(&self, cx: &Context<Self>) -> Stateful<Div> {
        let label = self.store.data.appearance.language.label();
        self.select_button("language", label, tr("Language"), || MenuKind::Language, cx)
    }

    fn open_settings_menu(
        &mut self,
        trigger: &'static str,
        name: &'static str,
        kind: MenuKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_menus();
        let searchable = kind.searchable();
        self.settings_menu.open = Some((trigger, kind));
        self.settings_menu.name = name;
        self.settings_menu.filter.update(cx, |filter, cx| {
            filter.set_value("", cx);
            filter.set_accessibility_label(name);
        });
        self.settings_menu.scroll.set_offset(point(px(0.), px(0.)));
        // The current choice is in view and, with no field to type in,
        // focused, so the arrow keys move on from it.
        // GPUI scrolls to a row by where the list was last drawn, which a
        // list just opened doesn't know, so that waits for its first layout.
        let current = self.settings_menu_current(cx);
        self.settings_menu.scroll_after_layout.set(current);
        if searchable {
            self.settings_menu.filter.focus_handle(cx).focus(window);
        } else {
            self.control_handle(&menu_item_id(current.unwrap_or(0)), cx)
                .focus(window);
        }
        cx.notify();
    }

    /// Closes the list and gives focus back to its button.
    pub(super) fn close_settings_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_menu.scroll_after_layout.set(None);
        if let Some((trigger, _)) = self.settings_menu.open.take() {
            self.control_handle(&ElementId::from(trigger), cx)
                .focus(window);
        }
        cx.notify();
    }

    /// The open list's rows, filtered by its search field.
    fn settings_menu_entries(&self, cx: &App) -> Vec<Entry> {
        let Some((_, kind)) = &self.settings_menu.open else {
            return Vec::new();
        };
        let query = self.settings_menu.filter.read(cx).value();
        match kind {
            MenuKind::Language => crate::i18n::search(query)
                .into_iter()
                .map(Entry::Language)
                .collect(),
            MenuKind::SubtitleLanguage => {
                let chosen = subtitle_codes(&self.store.data.subtitle_languages);
                subtitle_search(query, &chosen)
                    .into_iter()
                    .map(Entry::Subtitle)
                    .collect()
            }
            MenuKind::Choice { options, .. } => (0..options.len()).map(Entry::Choice).collect(),
        }
    }

    /// Where the current choice is in the unfiltered list.
    fn settings_menu_current(&self, cx: &App) -> Option<usize> {
        let current = self.store.data.appearance.language;
        match &self.settings_menu.open {
            Some((_, MenuKind::Language)) => self
                .settings_menu_entries(cx)
                .iter()
                .position(|entry| matches!(entry, Entry::Language(l) if *l == current)),
            Some((_, MenuKind::Choice { selected, .. })) => *selected,
            _ => None,
        }
    }

    fn pick_settings_menu(&mut self, entry: Entry, window: &mut Window, cx: &mut Context<Self>) {
        let kind = self
            .settings_menu
            .open
            .as_ref()
            .map(|(_, kind)| kind.clone());
        self.close_settings_menu(window, cx);
        match (kind, entry) {
            (Some(MenuKind::Language), Entry::Language(language)) => {
                self.set_appearance(|a| a.language = language, window, cx);
            }
            (Some(MenuKind::SubtitleLanguage), Entry::Subtitle(index)) => {
                let mut codes = subtitle_codes(&self.store.data.subtitle_languages);
                codes.push(SUBTITLE_LANGUAGES[index].0.to_owned());
                self.set_subtitle_languages(codes, cx);
            }
            (Some(MenuKind::Choice { options, .. }), Entry::Choice(index)) => {
                if let Some((_, action)) = options.get(index) {
                    action.clone()(self, window, cx);
                }
            }
            _ => {}
        }
    }

    /// Saves the languages subtitles are searched in.
    pub(super) fn set_subtitle_languages(&mut self, codes: Vec<String>, cx: &mut Context<Self>) {
        self.store.data.subtitle_languages = codes.join(", ");
        self.persist();
        cx.notify();
    }

    /// Moves keyboard focus through the list. Up from the first row returns
    /// to the search field, when there is one.
    fn step_settings_menu(
        &mut self,
        step: isize,
        count: usize,
        searchable: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focused = window.focused(cx);
        let current = (0..count)
            .find(|&index| Some(self.control_handle(&menu_item_id(index), cx)) == focused);
        let next = super::library_ui::search_menu_step(current, step, count)
            .or_else(|| (!searchable && count > 0).then_some(0));
        match next {
            Some(index) => {
                self.control_handle(&menu_item_id(index), cx).focus(window);
                self.settings_menu.scroll.scroll_to_item(index);
            }
            None => self.settings_menu.filter.focus_handle(cx).focus(window),
        }
        self.keyboard_nav = true;
        cx.notify();
    }

    /// The open dropdown, under its button. A press outside closes it and
    /// does nothing else.
    pub(super) fn settings_menu_layer(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let (trigger, kind) = self.settings_menu.open.as_ref()?;
        if !matches!(self.page, Page::Settings | Page::Shortcuts)
            || self.view != View::Library
            || self.settings_searching(cx)
        {
            return None;
        }
        let t = cx.theme().clone();
        let searchable = kind.searchable();
        let entries = self.settings_menu_entries(cx);
        let count = entries.len();
        let current = self.store.data.appearance.language;
        let viewport = window.viewport_size();
        // The list fits under its button, and the search field above it,
        // unless the window is too short; then it moves up over the button.
        let button = self.settings_menu.measured.borrow().get(trigger).copied();
        let below = button
            .or(self.settings_menu.bounds.get())
            .map_or(f32::from(viewport.height) - 120., |button| {
                f32::from(viewport.height - button.bottom())
            });
        let chrome = if searchable { 64. } else { 24. };
        let list_height = (below - chrome).clamp(120., 360.);
        let mut list = v_flex()
            .id("settings-menu-list")
            .track_scroll(&self.settings_menu.scroll)
            .max_h(px(list_height))
            .overflow_y_scroll();
        for (index, entry) in entries.iter().enumerate() {
            let (label, detail, checked) = match (*entry, kind) {
                (Entry::Language(language), _) => {
                    // System names the language it stands for; the others
                    // their English name, unless that is how they're written.
                    let detail = match language {
                        Language::System => {
                            trf("{0} detected", &[&crate::i18n::system_language().label()])
                        }
                        _ if language.english_name() == language.label() => String::new(),
                        _ => language.english_name().to_owned(),
                    };
                    let checked = matches!(kind, MenuKind::Language) && language == current;
                    (SharedString::from(language.label()), detail, checked)
                }
                (Entry::Subtitle(index), _) => {
                    let (code, english) = SUBTITLE_LANGUAGES[index];
                    let label = subtitle_native_name(code).unwrap_or(english);
                    let detail = if label == english {
                        String::new()
                    } else {
                        english.to_owned()
                    };
                    (SharedString::from(label), detail, false)
                }
                (Entry::Choice(index), MenuKind::Choice { options, selected }) => (
                    options[index].0.clone(),
                    String::new(),
                    *selected == Some(index),
                ),
                _ => continue,
            };
            list =
                list.child(self.settings_menu_item(index, *entry, label, detail, checked, &t, cx));
        }
        if entries.is_empty() {
            list = list.child(
                div()
                    .px_2()
                    .py_3()
                    .text_color(t.muted)
                    .child(tr("No matching languages")),
            );
        }
        let panel = popover(&t)
            .id("settings-menu")
            .occlude()
            // Wide enough for the longest name beside its English one,
            // Español (Latinoamérica) and Spanish (Latin America).
            .when(searchable, |d| d.w(t.font(380.)))
            .when(!searchable, |d| d.min_w(px(180.)))
            .max_w(px((f32::from(viewport.width) - 16.).max(200.)))
            .text_size(t.font(t.text_size))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            // Tab and Shift-Tab move through the list as Down and Up do,
            // so focus stays in it, on a row scrolled into view.
            .capture_key_down(cx.listener(move |this, e: &KeyDownEvent, window, cx| {
                let shift = e.keystroke.modifiers.shift;
                let command = e.keystroke.modifiers.platform || e.keystroke.modifiers.control;
                let step = match e.keystroke.key.as_str() {
                    "escape" => {
                        cx.stop_propagation();
                        this.close_settings_menu(window, cx);
                        return;
                    }
                    "down" => 1,
                    "up" => -1,
                    "tab" if command => return,
                    "tab" if shift => -1,
                    "tab" => 1,
                    _ => return,
                };
                cx.stop_propagation();
                this.step_settings_menu(step, count, searchable, window, cx);
            }))
            .when(searchable, |d| {
                d.child(
                    div()
                        .pb_1()
                        .child(self.text_field(&self.settings_menu.filter, cx)),
                )
            })
            .child(list)
            .child({
                // After the list's first layout, scroll to the current
                // choice again, now that GPUI knows where the list is.
                let pending = self.settings_menu.scroll_after_layout.clone();
                let scroll = self.settings_menu.scroll.clone();
                let entity = cx.entity_id();
                canvas(
                    move |_, window, _| {
                        if let Some(index) = pending.take() {
                            scroll.set_offset(point(px(0.), px(0.)));
                            scroll.scroll_to_item(index);
                            window.on_next_frame(move |_, cx| cx.notify(entity));
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_0()
            });
        let panel =
            A11y::new("settings-menu", A11yRole::Menu, self.settings_menu.name).scope(panel);
        let close =
            |this: &mut Self, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>| {
                cx.stop_propagation();
                this.close_settings_menu(window, cx);
            };
        let fallback = point(viewport.width - px(16.), px(t.titlebar_height + 8.));
        Some(
            deferred(
                div()
                    .id("settings-menu-backdrop")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .on_mouse_down(MouseButton::Left, cx.listener(close))
                    .on_mouse_down(MouseButton::Right, cx.listener(close))
                    .child(super::overlays_ui::under_trigger(
                        self.settings_menu.bounds.clone(),
                        fallback,
                        panel,
                    )),
            )
            .with_priority(3)
            .into_any_element(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn settings_menu_item(
        &self,
        index: usize,
        entry: Entry,
        label: SharedString,
        detail: String,
        checked: bool,
        t: &Theme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let id = menu_item_id(index);
        let el = menu_item(t, h_flex().id(id.clone()).relative())
            .a11y_click(
                A11y::new(id.clone(), A11yRole::MenuItem, &label)
                    .help(&detail)
                    .checked(checked)
                    .focus(self.control_handle(&id, cx)),
                cx.listener(move |this, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    this.pick_settings_menu(entry, window, cx);
                }),
            )
            .child(
                div()
                    .flex_none()
                    .size(px(16.))
                    .when(checked, |d| d.child(icon("check", 16., t.text))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(label),
            )
            .when(!detail.is_empty(), |d| {
                d.child(
                    div()
                        .flex_none()
                        .text_size(t.font(12.))
                        .text_color(t.muted)
                        .whitespace_nowrap()
                        .child(detail),
                )
            });
        self.focusable(el, &id, None, t.radius, (-2., -2.), cx)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        SUBTITLE_LANGUAGES, subtitle_code, subtitle_codes, subtitle_language_name, subtitle_search,
    };
    use crate::i18n::Language;

    #[test]
    fn subtitle_codes_keep_their_order_once_each_in_lowercase() {
        assert_eq!(subtitle_codes(" en, ES,,pt-BR, en "), ["en", "es", "pt-br"]);
        assert!(subtitle_codes("").is_empty());
    }

    #[test]
    fn languages_map_to_the_codes_opensubtitles_lists() {
        assert_eq!(subtitle_code(Language::Portuguese), Some("pt-br"));
        assert_eq!(subtitle_code(Language::ChineseTraditional), Some("zh-tw"));
        assert_eq!(subtitle_code(Language::SpanishLatinAmerica), Some("ea"));
        assert_eq!(subtitle_code(Language::Asturian), Some("at"));
        assert_eq!(subtitle_code(Language::Azerbaijani), Some("az-az"));
        assert_eq!(subtitle_code(Language::NorwegianBokmal), Some("no"));
        assert_eq!(subtitle_code(Language::Valencian), Some("ca"));
        // OpenSubtitles has no Corsican subtitles to search.
        assert_eq!(subtitle_code(Language::Corsican), None);
        for &language in Language::ALL {
            if let Some(code) = subtitle_code(language) {
                assert!(SUBTITLE_LANGUAGES.iter().any(|&(known, _)| known == code));
            }
        }
    }

    #[test]
    fn saved_codes_are_named_in_their_own_language_or_in_english() {
        assert_eq!(subtitle_language_name("ja"), "日本語");
        assert_eq!(
            subtitle_language_name("pt-pt"),
            Language::PortuguesePortugal.label()
        );
        // Catalan comes before Valencian, which shares its code.
        assert_eq!(subtitle_language_name("ca"), Language::Catalan.label());
        // OpenSubtitles has Cantonese; Flick isn't translated into it.
        assert_eq!(subtitle_language_name("zh-ca"), "Chinese (Cantonese)");
        assert_eq!(subtitle_language_name("xx"), "xx");
    }

    #[test]
    fn the_subtitle_language_list_finds_codes_and_names_and_skips_chosen_ones() {
        let codes = |query: &str, chosen: &[&str]| -> Vec<&str> {
            let chosen: Vec<String> = chosen.iter().map(|&code| code.to_owned()).collect();
            subtitle_search(query, &chosen)
                .into_iter()
                .map(|index| SUBTITLE_LANGUAGES[index].0)
                .collect()
        };
        assert_eq!(codes("", &[]).len(), SUBTITLE_LANGUAGES.len());
        assert_eq!(codes("", &["en"]).len(), SUBTITLE_LANGUAGES.len() - 1);
        assert_eq!(codes("ja", &[])[0], "ja");
        assert_eq!(codes("cantonese", &[]), ["zh-ca"]);
        // By its own name as well as its English one.
        assert_eq!(codes("deutsch", &[]), ["de"]);
        assert_eq!(codes("zh", &["zh-cn"]), ["zh-ca", "zh-tw"]);
        // By Flick's English name, where OpenSubtitles shortens its own.
        assert_eq!(codes("brazil", &[]), ["pt-br"]);
        assert_eq!(codes("latin america", &[]), ["ea"]);
    }
}
