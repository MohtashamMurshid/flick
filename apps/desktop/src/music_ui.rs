use crate::a11y::{A11y, A11yClickExt, A11yScopeExt, Role as A11yRole};
use crate::i18n::{tr, trf};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
};

use flick_core::playlist::Entry;
use flick_tags::{Album, TagEdits, Tags};
use gpui::{
    AnyElement, ClickEvent, Context, Div, ElementId, Entity, FocusHandle, Focusable, FontWeight,
    KeyDownEvent, ObjectFit, Stateful, UniformListScrollHandle, Window, div, img, prelude::*, px,
    uniform_list,
};

use crate::{
    input::TextInput,
    model::{file_title, format_time},
    music::{Song, album_entries, albums},
    theme::ActiveTheme,
};

use super::{
    Control, Flick,
    chrome_ui::{dialog, h_flex, v_flex},
    overlays_ui::DialogMotion,
    player_ui::Origin,
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    Albums,
    Artists,
    Songs,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum SongSort {
    #[default]
    Title,
    Artist,
    Album,
    Duration,
}

#[derive(Default)]
pub(super) struct MusicView {
    albums: Vec<Album>,
    covers: Vec<Option<PathBuf>>,
    tracks: HashMap<PathBuf, (usize, usize)>,
    tab: Tab,
    artist: Option<String>,
    sort: SongSort,
    descending: bool,
    scroll: UniformListScrollHandle,
    results: Option<(String, Rc<[MusicRow]>)>,
}

#[derive(Clone)]
enum MusicRow {
    Album(usize),
    Artist(String),
    Song(usize, usize),
}

impl MusicView {
    pub(super) fn new(songs: &[Song]) -> Self {
        let mut view = Self::default();
        view.rebuild(songs);
        view
    }

    fn rebuild(&mut self, songs: &[Song]) {
        let covers: HashMap<_, _> = songs
            .iter()
            .filter_map(|song| Some((song.path.as_path(), song.poster.as_ref()?)))
            .collect();
        self.albums = albums(songs);
        self.covers =
            self.albums
                .iter()
                .map(|album| {
                    album.tracks.iter().find_map(|track| {
                        covers.get(track.path.as_path()).map(|path| (*path).clone())
                    })
                })
                .collect();
        self.tracks = self
            .albums
            .iter()
            .enumerate()
            .flat_map(|(album, group)| {
                group
                    .tracks
                    .iter()
                    .enumerate()
                    .map(move |(track, song)| (song.path.clone(), (album, track)))
            })
            .collect();
        if self.artist.as_ref().is_some_and(|artist| {
            flick_tags::albums_by_artist(&self.albums, artist)
                .next()
                .is_none()
        }) {
            self.artist = None;
        }
        self.results = None;
    }

    fn reset_results(&mut self) {
        self.results = None;
        self.scroll = UniformListScrollHandle::new();
    }

    fn filtered(&mut self, query: &str) -> Rc<[MusicRow]> {
        if let Some((cached, rows)) = &self.results
            && cached == query
        {
            return rows.clone();
        }
        self.scroll = UniformListScrollHandle::new();
        let normalized = query.to_lowercase();
        let words = normalized.split_whitespace().collect::<Vec<_>>();
        let matches = |fields: &[&str]| {
            let text = fields.join(" ").to_lowercase();
            words.iter().all(|word| text.contains(word))
        };
        let album_matches = |album: &Album| {
            let artist = album.artist.as_deref().unwrap_or(tr("Unknown Artist"));
            matches(&[&album.title, artist])
                || album.tracks.iter().any(|track| {
                    matches(&[
                        &track.title,
                        track.tags.artist.as_deref().unwrap_or(""),
                        &album.title,
                        artist,
                    ])
                })
        };
        let rows: Vec<MusicRow> = match self.tab {
            Tab::Albums => self
                .albums
                .iter()
                .enumerate()
                .filter(|(_, album)| words.is_empty() || album_matches(album))
                .map(|(index, _)| MusicRow::Album(index))
                .collect(),
            Tab::Artists if self.artist.is_some() => self
                .albums
                .iter()
                .enumerate()
                .filter(|(_, album)| {
                    album.artist == self.artist && (words.is_empty() || album_matches(album))
                })
                .map(|(index, _)| MusicRow::Album(index))
                .collect(),
            Tab::Artists => {
                let matching = (!words.is_empty()).then(|| {
                    self.albums
                        .iter()
                        .filter(|album| album_matches(album))
                        .filter_map(|album| album.artist.as_deref())
                        .collect::<HashSet<_>>()
                });
                flick_tags::artists(&self.albums)
                    .into_iter()
                    .filter(|artist| {
                        matching
                            .as_ref()
                            .is_none_or(|artists| artists.contains(artist))
                    })
                    .map(|artist| MusicRow::Artist(artist.to_owned()))
                    .collect()
            }
            Tab::Songs => {
                let mut songs = self
                    .albums
                    .iter()
                    .enumerate()
                    .flat_map(|(i, album)| {
                        let artist = album.artist.as_deref().unwrap_or(tr("Unknown Artist"));
                        let empty = words.is_empty();
                        album
                            .tracks
                            .iter()
                            .enumerate()
                            .filter_map(move |(j, track)| {
                                let performer = track.tags.artist.as_deref().unwrap_or(artist);
                                (empty || matches(&[&track.title, performer, &album.title, artist]))
                                    .then_some((
                                        i,
                                        j,
                                        &track.title,
                                        performer,
                                        &album.title,
                                        track.tags.duration,
                                    ))
                            })
                    })
                    .collect::<Vec<_>>();
                match self.sort {
                    SongSort::Title => songs.sort_by_cached_key(|song| song.2.to_lowercase()),
                    SongSort::Artist => songs.sort_by_cached_key(|song| song.3.to_lowercase()),
                    SongSort::Album => songs.sort_by_cached_key(|song| song.4.to_lowercase()),
                    SongSort::Duration => songs.sort_by_key(|song| song.5),
                }
                if self.descending {
                    songs.reverse();
                }
                songs
                    .into_iter()
                    .map(|(i, j, ..)| MusicRow::Song(i, j))
                    .collect()
            }
        };
        let rows: Rc<[MusicRow]> = Rc::from(rows);
        self.results = Some((query.to_owned(), rows.clone()));
        rows
    }
}

impl Flick {
    pub(super) fn rebuild_music(&mut self) {
        self.music.rebuild(&self.store.data.music);
    }

    pub(super) fn play_song(
        &mut self,
        path: &Path,
        origin: Origin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(&(album, track)) = self.music.tracks.get(path) {
            self.play_album(album, track, origin, window, cx);
        }
    }

    fn play_album(
        &mut self,
        album: usize,
        track: usize,
        origin: Origin,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let entries: Vec<Entry> = album_entries(&self.music.albums[album]);
        self.queue.replace_entries(entries);
        self.open_queue_item(track, origin, window, cx);
    }

    pub(super) fn music_page(&mut self, width: f32, cx: &Context<Self>) -> Div {
        let t = cx.theme();
        let mut tabs = h_flex().gap_2().pb_2();
        for (id, title, tab) in [
            ("music-albums", tr("Albums"), Tab::Albums),
            ("music-artists", tr("Artists"), Tab::Artists),
            ("music-songs", tr("Songs"), Tab::Songs),
        ] {
            tabs = tabs.child(self.button(
                id,
                None,
                title,
                self.music.tab == tab,
                cx,
                move |this, _, cx| {
                    this.music.tab = tab;
                    this.music.artist = None;
                    this.music.reset_results();
                    cx.notify();
                },
            ));
        }
        let mut page = v_flex().flex_1().min_h(px(0.)).child(tabs);
        if self.store.data.music.is_empty() {
            return page.child(self.import_empty_state(cx).unwrap_or_else(|| {
                super::library_ui::empty_state(
                    t,
                    "audio-lines",
                    tr("No music in your library"),
                    tr("Add songs or a folder of music."),
                )
                .child(
                    h_flex()
                        .justify_center()
                        .gap_2()
                        .child(self.button(
                            "music-empty-add",
                            Some("plus"),
                            tr("Add Files…"),
                            true,
                            cx,
                            |this, w, cx| this.handle(Control::AddVideos, w, cx),
                        ))
                        .child(self.button(
                            "music-empty-folder",
                            Some("folder-plus"),
                            tr("Add Folder…"),
                            false,
                            cx,
                            |this, w, cx| this.handle(Control::AddFolder, w, cx),
                        )),
                )
            }));
        }
        if let Some(artist) = &self.music.artist {
            page = page.child(
                h_flex()
                    .gap_2()
                    .pb_2()
                    .min_w(px(0.))
                    .child(self.button(
                        "music-back-artists",
                        Some("arrow-left"),
                        tr("All Artists"),
                        false,
                        cx,
                        |this, _, cx| {
                            this.music.artist = None;
                            this.music.reset_results();
                            cx.notify();
                        },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .truncate()
                            .child(artist.clone()),
                    ),
            );
        }
        let rows = self.music.filtered(self.query.trim());
        if rows.is_empty() {
            let (title, detail) = if self.query.trim().is_empty() {
                (
                    tr("No tagged artists"),
                    tr("Edit a song’s tags to add its artist."),
                )
            } else {
                (
                    tr("No music matches your search"),
                    tr("Try another title, artist, or album."),
                )
            };
            return page.child(super::library_ui::empty_state(
                t,
                "audio-lines",
                title,
                detail,
            ));
        }
        if self.music.tab == Tab::Songs {
            page = page.child(self.song_headings(cx));
        }
        let grid = self.music.tab == Tab::Albums || self.music.artist.is_some();
        let columns = if grid {
            ((width + 12.) / 152.).floor().max(1.) as usize
        } else {
            1
        };
        let cover = ((width - 12. * (columns - 1) as f32) / columns as f32).clamp(96., 184.);
        let entity = cx.entity().downgrade();
        let viewport = A11y::new("music-results", A11yRole::ScrollArea, tr("Music"))
            .scrolling(&self.music.scroll.0.borrow().base_handle);
        page.child(
            uniform_list(
                "music-results",
                rows.len().div_ceil(columns),
                move |range, _, cx| {
                    let Some(entity) = entity.upgrade() else {
                        return Vec::new();
                    };
                    entity.update(cx, |this, cx| {
                        range
                            .map(|row| {
                                let start = row * columns;
                                h_flex().w_full().items_start().gap(px(12.)).children(
                                    rows[start..(start + columns).min(rows.len())].iter().map(
                                        |item| match item {
                                            MusicRow::Album(index) => {
                                                this.album_card(*index, cover, cx)
                                            }
                                            MusicRow::Artist(artist) => this.artist_row(artist, cx),
                                            MusicRow::Song(album, track) => {
                                                this.song_row(*album, *track, cx)
                                            }
                                        },
                                    ),
                                )
                            })
                            .collect()
                    })
                },
            )
            .track_scroll(self.music.scroll.clone())
            .flex_1()
            .min_h(px(0.))
            .a11y_scope(viewport),
        )
    }

    fn album_card(&self, index: usize, size: f32, cx: &Context<Self>) -> Stateful<Div> {
        let t = cx.theme();
        let album = &self.music.albums[index];
        let first = album.tracks[0].path.clone();
        let id = ElementId::from(("music-album", gpui::hash(&(&album.title, &album.artist))));
        let card = v_flex()
            .id(id.clone())
            .w(px(size))
            .pb_3()
            .gap_1()
            .cursor_pointer()
            .rounded(px(t.card_radius))
            .hover(|d| d.bg(t.control_hover))
            .active(|d| d.bg(t.control))
            .a11y_click(
                A11y::new(id.clone(), A11yRole::Row, &album.title)
                    .help(album.artist.as_deref().unwrap_or_default())
                    .focus(self.control_handle(&id, cx)),
                cx.listener(move |this, event: &ClickEvent, window, cx| {
                    this.play_song(&first, Origin::of(event), window, cx);
                }),
            )
            .child(
                div()
                    .relative()
                    .size(px(size))
                    .rounded(px(t.card_radius))
                    .bg(t.control)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(crate::assets::icon("audio-lines", 32., t.muted))
                    .when_some(self.music.covers[index].clone(), |d, path| {
                        d.child(
                            img(path)
                                .when_some(
                                    self.library_ui_state.posters.as_ref(),
                                    |image, cache| image.image_cache(cache),
                                )
                                .id("cover")
                                .absolute()
                                .inset_0()
                                .size_full()
                                .rounded(px(t.card_radius))
                                .object_fit(ObjectFit::Cover),
                        )
                    }),
            )
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .truncate()
                    .child(album.title.clone()),
            )
            .child(
                div().text_color(t.muted).truncate().child(
                    album
                        .artist
                        .as_deref()
                        .unwrap_or(tr("Unknown Artist"))
                        .to_owned(),
                ),
            );
        self.focusable(card, &id, None, t.card_radius, (-2., -2.), cx)
    }

    fn artist_row(&self, artist: &str, cx: &Context<Self>) -> Stateful<Div> {
        let t = cx.theme();
        let name = artist.to_owned();
        let id = ElementId::from(("music-artist", gpui::hash(&artist)));
        let row = h_flex()
            .id(id.clone())
            .cursor_pointer()
            .w_full()
            .h(t.font(38.))
            .gap_2()
            .px_2()
            .rounded(px(t.radius))
            .hover(|d| d.bg(t.control_hover))
            .active(|d| d.bg(t.control))
            .child(crate::assets::icon("audio-lines", 16., t.muted))
            .child(div().flex_1().min_w(px(0.)).truncate().child(name.clone()))
            .a11y_click(
                A11y::new(id.clone(), A11yRole::Row, artist).focus(self.control_handle(&id, cx)),
                cx.listener(move |this, _, _, cx| {
                    this.music.artist = Some(name.clone());
                    this.music.reset_results();
                    cx.notify();
                }),
            );
        self.focusable(row, &id, None, t.radius, (-2., -2.), cx)
    }

    fn song_headings(&self, cx: &Context<Self>) -> Div {
        let t = cx.theme();
        let mut row = h_flex()
            .w_full()
            .gap_1()
            .pb_1()
            .border_b_1()
            .border_color(t.border);
        for (index, (sort, title)) in [
            (SongSort::Title, tr("Title")),
            (SongSort::Artist, tr("Artist")),
            (SongSort::Album, tr("Album")),
            (SongSort::Duration, tr("Duration")),
        ]
        .into_iter()
        .enumerate()
        {
            let label = if self.music.sort == sort {
                format!("{title} {}", if self.music.descending { "↓" } else { "↑" })
            } else {
                title.to_owned()
            };
            row = row.child(song_column(
                div().child(self.button(
                    ("music-sort", index),
                    None,
                    label,
                    false,
                    cx,
                    move |this, _, cx| {
                        this.music.descending = this.music.sort == sort && !this.music.descending;
                        this.music.sort = sort;
                        this.music.reset_results();
                        cx.notify();
                    },
                )),
                sort,
                cx,
            ));
        }
        row.child(div().flex_none().w(t.font(32.)))
    }

    fn song_row(&self, album_index: usize, track: usize, cx: &Context<Self>) -> Stateful<Div> {
        let t = cx.theme();
        let album = &self.music.albums[album_index];
        let song = &album.tracks[track];
        let path = song.path.clone();
        let playing = path.clone();
        let id = ElementId::from(("music-song", gpui::hash(&path)));
        let artist = song
            .tags
            .artist
            .as_deref()
            .or(album.artist.as_deref())
            .unwrap_or(tr("Unknown Artist"));
        let duration = if song.tags.duration.is_zero() {
            "—".into()
        } else {
            format_time(song.tags.duration.as_secs_f64())
        };
        let row = h_flex()
            .id(id.clone())
            .w_full()
            .h(t.font(36.))
            .gap_1()
            .rounded(px(t.radius))
            .cursor_pointer()
            .hover(|d| d.bg(t.control_hover))
            .active(|d| d.bg(t.control))
            .a11y_click(
                A11y::new(id.clone(), A11yRole::Row, &song.title)
                    .help(format!("{artist} · {} · {duration}", album.title))
                    .focus(self.control_handle(&id, cx)),
                cx.listener(move |this, event: &ClickEvent, window, cx| {
                    this.play_song(&playing, Origin::of(event), window, cx);
                }),
            )
            .child(song_column(
                div().px_2().truncate().child(song.title.clone()),
                SongSort::Title,
                cx,
            ))
            .child(song_column(
                div()
                    .px_2()
                    .truncate()
                    .text_color(t.muted)
                    .child(artist.to_owned()),
                SongSort::Artist,
                cx,
            ))
            .child(song_column(
                div()
                    .px_2()
                    .truncate()
                    .text_color(t.muted)
                    .child(album.title.clone()),
                SongSort::Album,
                cx,
            ))
            .child(song_column(
                div().px_2().truncate().text_color(t.muted).child(duration),
                SongSort::Duration,
                cx,
            ))
            .child(
                self.icon_button(
                    ("music-song-more", gpui::hash(&path)),
                    "more-horizontal",
                    tr("More song actions"),
                    cx,
                    {
                        let path = path.clone();
                        let card = id.clone();
                        move |this, window, cx| {
                            let at = window.mouse_position();
                            this.open_card_menu(path.clone(), card.clone(), at, window, cx)
                        }
                    },
                )
                .w(t.font(32.)),
            );
        let bounds = self.focused_card.clone();
        let row = row.relative().when(self.keyboard_focused(&id, cx), |d| {
            d.child(
                gpui::canvas(move |rect, _, _| bounds.set(rect), |_, _, _, _| {})
                    .absolute()
                    .inset_0()
                    .size_full(),
            )
        });
        // Its id is `video_id("music-song", path)`, as the card menu expects.
        let row = self.with_card_menu(row, "music-song", path, cx);
        self.focusable(row, &id, None, t.radius, (-2., -2.), cx)
    }
}

fn song_column(cell: Div, column: SongSort, cx: &Context<Flick>) -> Div {
    match column {
        SongSort::Title => cell.flex_1().min_w(px(0.)),
        SongSort::Artist | SongSort::Album => cell.w(gpui::relative(0.22)).min_w(px(0.)),
        SongSort::Duration => cell.flex_none().w(cx.theme().font(88.)),
    }
}

fn tag_labels() -> [&'static str; 8] {
    [
        tr("Title"),
        tr("Artist"),
        tr("Album"),
        tr("Album Artist"),
        tr("Year"),
        tr("Genre"),
        tr("Track"),
        tr("Comment"),
    ]
}
const TAG_CANCEL: &str = "tags-cancel";
const TAG_SAVE: &str = "tags-save";

pub(super) struct TagEditor {
    path: PathBuf,
    focus: FocusHandle,
    restore_focus: FocusHandle,
    state: TagState,
}

enum TagState {
    Loading,
    Unavailable(String),
    Ready {
        values: [String; 8],
        fields: Box<[Entity<TextInput>; 8]>,
        status: TagSave,
    },
}

enum TagSave {
    Idle,
    Saving,
    Failed(String),
}

impl Flick {
    pub(super) fn edit_tags(
        &mut self,
        path: PathBuf,
        restore_focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = cx.focus_handle();
        self.control_handle(&ElementId::from(TAG_CANCEL), cx)
            .focus(window);
        let error = if !self.can_open_before_transfers(&path)
            || self.incomplete_files.contains(&path)
            || self.store.data.unverified_torrent_file(&path).is_some()
        {
            Some(
                tr("Wait for this file to finish downloading and checking before opening its tags.")
                    .into(),
            )
        } else {
            None
        };
        self.tag_editor = Some(TagEditor {
            path: path.clone(),
            focus: focus.clone(),
            restore_focus,
            state: error.map_or(TagState::Loading, TagState::Unavailable),
        });
        cx.notify();
        if !matches!(
            self.tag_editor.as_ref().map(|editor| &editor.state),
            Some(TagState::Loading)
        ) {
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { flick_tags::read(&path) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(editor) = this
                    .tag_editor
                    .as_mut()
                    .filter(|editor| editor.focus == focus)
                else {
                    return;
                };
                editor.state = match result {
                    Ok(tags) => {
                        let values = tag_values(tags);
                        let fields = std::array::from_fn(|i| {
                            cx.new(|cx| {
                                let mut field = TextInput::with_placeholder(cx, "");
                                field.set_value(values[i].clone(), cx);
                                field
                            })
                        });
                        fields[0].focus_handle(cx).focus(window);
                        TagState::Ready {
                            values,
                            fields: Box::new(fields),
                            status: TagSave::Idle,
                        }
                    }
                    Err(error) => {
                        TagState::Unavailable(tag_error(tr("Could not read tags."), &error))
                    }
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn close_tags(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = self.tag_editor.take() {
            editor.restore_focus.focus(window);
            cx.notify();
        }
    }

    fn save_tags(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(editor) = self.tag_editor.as_mut() else {
            return;
        };
        let TagState::Ready {
            values,
            fields,
            status,
        } = &mut editor.state
        else {
            return;
        };
        if matches!(status, TagSave::Saving) {
            return;
        }
        let edited = fields.each_ref().map(|field| field.read(cx).value());
        let edits = match tag_edits(values, edited) {
            Ok(edits) => edits,
            Err(error) => {
                *status = TagSave::Failed(error);
                cx.notify();
                return;
            }
        };
        let path = editor.path.clone();
        let focus = editor.focus.clone();
        if self
            .store
            .data
            .video(&path)
            .is_some_and(|video| video.torrent.is_some())
            || self.store.data.unverified_torrent_file(&path).is_some()
            || self
                .downloads
                .iter()
                .any(|transfer| transfer.files.iter().any(|file| file.path == path))
        {
            *status = TagSave::Failed(tr("This file belongs to a torrent. Copy it to another folder before editing its tags.").into());
            cx.notify();
            return;
        }
        *status = TagSave::Saving;
        cx.notify();
        let cache = super::thumbnail_cache();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    flick_tags::write(&path, &edits)
                        .map_err(|error| tag_error(tr("Could not save tags."), &error))?;
                    let tags = flick_tags::read(&path)
                        .map_err(|error| tag_error(tr("Could not refresh tags."), &error))?;
                    if flick_tags::is_audio(&path) {
                        Ok(Refreshed::Song(Song::from_tags(
                            path,
                            tags,
                            cache.as_deref(),
                        )))
                    } else {
                        Ok(Refreshed::Video(path, tags.title))
                    }
                })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(editor) = this
                    .tag_editor
                    .as_mut()
                    .filter(|editor| editor.focus == focus)
                else {
                    return;
                };
                match result {
                    Ok(Refreshed::Song(song)) => {
                        this.store.data.import_music(vec![song]);
                        this.rebuild_music();
                        this.maintain_library_cache();
                    }
                    Ok(Refreshed::Video(path, title)) => {
                        this.store.data.update_video_title(&path, title)
                    }
                    Err(error) => {
                        if let TagState::Ready { status, .. } = &mut editor.state {
                            *status = TagSave::Failed(error);
                        }
                        cx.notify();
                        return;
                    }
                }
                this.library_changed(cx);
                this.persist();
                this.close_tags(window, cx);
                this.show_status(tr("Tags saved"));
            });
        })
        .detach();
    }

    pub(super) fn handle_tag_editor_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(editor) = &self.tag_editor else {
            return false;
        };
        let saving = matches!(
            &editor.state,
            TagState::Ready {
                status: TagSave::Saving,
                ..
            }
        );
        match event.keystroke.key.as_str() {
            "escape" if !saving => self.close_tags(window, cx),
            "tab" if !saving => {
                let mut handles = Vec::new();
                if let TagState::Ready { fields, .. } = &editor.state {
                    handles.extend(fields.iter().map(|field| field.focus_handle(cx)));
                    handles.push(self.control_handle(&ElementId::from(TAG_SAVE), cx));
                }
                handles.push(self.control_handle(&ElementId::from(TAG_CANCEL), cx));
                let current = handles.iter().position(|handle| handle.is_focused(window));
                let count = handles.len();
                let next = if event.keystroke.modifiers.shift {
                    current.map_or(count - 1, |i| (i + count - 1) % count)
                } else {
                    current.map_or(0, |i| (i + 1) % count)
                };
                handles[next].focus(window);
                self.keyboard_nav = true;
                cx.notify();
            }
            _ => {}
        }
        cx.stop_propagation();
        true
    }

    pub(super) fn tag_editor_layer(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let editor = self.tag_editor.as_ref()?;
        let t = cx.theme();
        let saving = matches!(
            &editor.state,
            TagState::Ready {
                status: TagSave::Saving,
                ..
            }
        );
        let mut body = vec![
            div()
                .truncate()
                .text_color(t.muted)
                .child(file_title(&editor.path))
                .into_any_element(),
        ];
        match &editor.state {
            TagState::Loading => body.push(
                div()
                    .text_color(t.muted)
                    .child(tr("Reading tags…"))
                    .into_any_element(),
            ),
            TagState::Unavailable(error) => body.push(
                div()
                    .text_color(t.danger)
                    .child(error.clone())
                    .into_any_element(),
            ),
            TagState::Ready { fields, status, .. } => {
                let mut grid = v_flex()
                    .id("tag-fields")
                    .max_h((window.viewport_size().height - px(220.)).max(px(120.)))
                    .overflow_y_scroll()
                    .gap_2();
                for (index, pair) in fields.as_chunks::<2>().0.iter().enumerate() {
                    grid = grid.child(h_flex().gap_2().children(pair.iter().enumerate().map(
                        |(offset, field)| {
                            v_flex()
                                .flex_1()
                                .min_w(px(0.))
                                .gap_1()
                                .child(
                                    div()
                                        .text_size(t.font(12.))
                                        .child(tag_labels()[index * 2 + offset]),
                                )
                                .child(
                                    div()
                                        .h(t.font(32.))
                                        .px_2()
                                        .rounded(px(t.radius))
                                        .border_1()
                                        .border_color(t.border)
                                        .bg(t.inset)
                                        .child(if saving {
                                            div()
                                                .truncate()
                                                .child(field.read(cx).value().to_owned())
                                                .into_any_element()
                                        } else {
                                            field.clone().into_any_element()
                                        }),
                                )
                        },
                    )));
                }
                body.push(grid.into_any_element());
                if let TagSave::Failed(error) = status {
                    body.push(
                        div()
                            .text_color(t.danger)
                            .child(error.clone())
                            .into_any_element(),
                    );
                }
            }
        }
        let mut actions = h_flex().gap_2().justify_end();
        if saving {
            actions = actions.child(div().text_color(t.muted).child(tr("Saving tags…")));
        } else {
            actions = actions.child(self.button(
                TAG_CANCEL,
                None,
                if matches!(editor.state, TagState::Ready { .. }) {
                    tr("Cancel")
                } else {
                    tr("Close")
                },
                false,
                cx,
                |this, window, cx| this.close_tags(window, cx),
            ));
            if matches!(editor.state, TagState::Ready { .. }) {
                actions = actions.child(self.button(
                    TAG_SAVE,
                    None,
                    tr("Save"),
                    true,
                    cx,
                    |this, window, cx| this.save_tags(window, cx),
                ));
            }
        }
        Some(dialog(
            t,
            "tag-editor",
            tr("Edit Tags"),
            body,
            actions,
            DialogMotion::Open(1.),
        ))
    }
}

enum Refreshed {
    Song(Song),
    Video(PathBuf, Option<String>),
}

fn tag_error(heading: &str, error: &anyhow::Error) -> String {
    let permissions = error.chain().any(|cause| {
        cause.downcast_ref::<std::io::Error>().is_some_and(|error| {
            matches!(
                error.kind(),
                std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ReadOnlyFilesystem
            )
        })
    });
    if permissions {
        let detail =
            tr("Check that you have permission to access this file and that it is writable.");
        trf("{0} {1}", &[&heading, &detail])
    } else {
        trf("{0} {1}", &[&heading, &error.root_cause()])
    }
}

fn tag_values(tags: Tags) -> [String; 8] {
    [
        tags.title.unwrap_or_default(),
        tags.artist.unwrap_or_default(),
        tags.album.unwrap_or_default(),
        tags.album_artist.unwrap_or_default(),
        tags.year.map(|year| year.to_string()).unwrap_or_default(),
        tags.genre.unwrap_or_default(),
        tags.track_number
            .map(|track| track.to_string())
            .unwrap_or_default(),
        tags.comment.unwrap_or_default(),
    ]
}

fn tag_edits(values: &[String; 8], fields: [&str; 8]) -> Result<TagEdits, String> {
    let change = |index: usize| {
        let value = fields[index].trim();
        (value != values[index].trim()).then(|| (!value.is_empty()).then_some(value))
    };
    let text = |index| change(index).map(|change| change.map(str::to_owned));
    let number = |index, max| {
        change(index)
            .map(|value| {
                value
                    .map(|value| {
                        value
                            .parse::<u32>()
                            .ok()
                            .filter(|value| (1..=max).contains(value))
                            .ok_or_else(|| {
                                trf(
                                    "{0} must be a whole number from 1 to {1}.",
                                    &[&tag_labels()[index], &max],
                                )
                            })
                    })
                    .transpose()
            })
            .transpose()
    };
    Ok(TagEdits {
        title: text(0),
        artist: text(1),
        album: text(2),
        album_artist: text(3),
        year: number(4, 9999)?,
        genre: text(5),
        track: number(6, u32::MAX)?,
        comment: text(7),
        ..TagEdits::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tag_edits_clear_fields_and_validate_numbers() {
        let values = tag_values(Tags {
            title: Some("Original".into()),
            artist: Some("Artist".into()),
            year: Some(2020),
            track_number: Some(7),
            ..Tags::default()
        });
        let edits =
            tag_edits(&values, ["New title", "", "", "", "2020", "", "8", "Notes"]).unwrap();
        assert_eq!(edits.title, Some(Some("New title".into())));
        assert_eq!(edits.artist, Some(None));
        assert_eq!(edits.year, None);
        assert_eq!(edits.track, Some(Some(8)));
        assert_eq!(edits.comment, Some(Some("Notes".into())));
        assert!(tag_edits(&values, ["", "", "", "", "99999", "", "8", ""]).is_err());
    }

    #[test]
    fn music_search_keeps_album_order_and_song_sort_is_independent() {
        let songs = [(1, "東京"), (2, "A song")].map(|(track, title)| Song {
            path: PathBuf::from(format!("track-{track}.flac")),
            title: Some(title.into()),
            artist: Some("Performer".into()),
            album: Some("Compilation".into()),
            album_artist: Some("Various Artists".into()),
            track: Some(track),
            ..Song::default()
        });
        let mut view = MusicView::new(&songs);
        let albums = view.filtered("東京 Performer");
        assert!(matches!(&*albums, [MusicRow::Album(0)]));
        view.tab = Tab::Songs;
        view.reset_results();
        let tracks = view.filtered("various compilation");
        assert!(matches!(
            &*tracks,
            [MusicRow::Song(0, 1), MusicRow::Song(0, 0)]
        ));
        view.tab = Tab::Artists;
        view.reset_results();
        let artists = view.filtered("東京");
        assert!(matches!(&*artists, [MusicRow::Artist(name)] if name == "Various Artists"));
        assert_eq!(view.albums[0].tracks[0].title, "東京");
    }
}
