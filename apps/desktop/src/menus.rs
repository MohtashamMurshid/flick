//! The macOS menu bar, as in IINA: File, Playback, Video, Audio,
//! Subtitles, and Help menus with the player's commands. Each item is an
//! app-level action that runs a [`Command`] on the main window's view, so
//! it works whatever has keyboard focus. Shortcuts stay with Flick's own
//! rebindable keys rather than menu key equivalents.

use crate::i18n::{tr, trf};
use gpui::{AnyWindowHandle, App, BorrowAppContext, Global, Menu, MenuItem, WeakEntity, actions};

use crate::ui::Flick;

macro_rules! commands {
    ($($name:ident),* $(,)?) => {
        actions!(flick, [Quit, $($name),*]);

        /// A menu bar command for the main window's view.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Command {
            $($name),*
        }

        fn register(cx: &mut App) {
            $(cx.on_action(|_: &$name, cx| run(cx, Command::$name));)*
        }
    };
}

commands!(
    OpenVideo,
    OpenUrl,
    AddVideos,
    AddFolder,
    PasteLink,
    Settings,
    PlayPause,
    SeekBack,
    SeekForward,
    Slower,
    Faster,
    NormalSpeed,
    PreviousChapter,
    NextChapter,
    DvdTitleMenu,
    DvdRootMenu,
    BlurayTopMenu,
    BlurayPopupMenu,
    PreviousVideo,
    NextVideo,
    Repeat,
    AbLoop,
    GoToTime,
    ShowQueue,
    Fullscreen,
    PictureInPicture,
    FloatOnTop,
    HalfSize,
    ActualSize,
    DoubleSize,
    FitToScreen,
    VideoAdjustments,
    Screenshot,
    CopyFrame,
    CopyText,
    MediaInfo,
    PreviousFrame,
    NextFrame,
    Mute,
    VolumeUp,
    VolumeDown,
    AudioEarlier,
    AudioLater,
    LoadAudio,
    Equalizer,
    AudioTracks,
    LoadSubtitles,
    FindSubtitles,
    SubtitlesEarlier,
    SubtitlesLater,
    SubtitleTracks,
    KeyboardShortcuts,
    Record,
    SleepTimer,
    Bookmarks,
    AddBookmark,
    Convert,
    OpenDisc,
    OpenCapture,
    Messages,
    OpenRecent0,
    OpenRecent1,
    OpenRecent2,
    OpenRecent3,
    OpenRecent4,
    OpenRecent5,
    OpenRecent6,
    OpenRecent7,
    OpenRecent8,
    OpenRecent9,
);

/// The view and window menu commands go to.
struct Target {
    root: WeakEntity<Flick>,
    window: AnyWindowHandle,
}

impl Global for Target {}

#[derive(Default)]
struct MenuLists {
    recent: Vec<String>,
    dvd: Option<(i32, i32)>,
    bluray: Option<(u32, u32)>,
}

impl Global for MenuLists {}

#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = flick, no_json)]
struct DvdChoice {
    number: i32,
    chapter: bool,
}

#[derive(Clone, PartialEq, gpui::Action)]
#[action(namespace = flick, no_json)]
struct BlurayChoice {
    number: u32,
    chapter: bool,
}

/// Registers the commands and, on macOS, shows the menu bar.
pub fn init(cx: &mut App) {
    register(cx);
    cx.on_action(|choice: &DvdChoice, cx| {
        let command = if choice.chapter {
            crate::dvd_nav::Command::Chapter(choice.number)
        } else {
            crate::dvd_nav::Command::Title(choice.number)
        };
        with_target(cx, |flick, _, cx| flick.dvd_command(command, cx));
    });
    cx.on_action(|choice: &BlurayChoice, cx| {
        let command = if choice.chapter {
            crate::bluray_nav::Command::Chapter(choice.number)
        } else {
            crate::bluray_nav::Command::Title(choice.number)
        };
        with_target(cx, |flick, _, cx| flick.bluray_command(command, cx));
    });
    if cfg!(target_os = "macos") {
        let lists = MenuLists::default();
        cx.set_menus(menus(&lists));
        cx.set_global(lists);
    }
}

/// Lists `titles`, the most recent videos first, under File › Open Recent.
pub fn set_recent(cx: &mut App, titles: &[String]) {
    if cfg!(target_os = "macos") {
        cx.update_global::<MenuLists, _>(|lists, cx| {
            lists.recent = titles.to_vec();
            cx.set_menus(menus(lists));
        });
    }
}

/// Available title and chapter choices in the Playback menu.
pub fn set_dvd(cx: &mut App, dvd: Option<(i32, i32)>) -> bool {
    if !cfg!(target_os = "macos")
        || cx
            .try_global::<MenuLists>()
            .is_none_or(|lists| lists.dvd == dvd)
    {
        return false;
    }
    cx.update_global::<MenuLists, _>(|lists, cx| {
        lists.dvd = dvd;
        cx.set_menus(menus(lists));
    });
    true
}

/// Available Blu-ray title and chapter choices in the Playback menu.
pub fn set_bluray(cx: &mut App, bluray: Option<(u32, u32)>) -> bool {
    if !cfg!(target_os = "macos")
        || cx
            .try_global::<MenuLists>()
            .is_none_or(|lists| lists.bluray == bluray)
    {
        return false;
    }
    cx.update_global::<MenuLists, _>(|lists, cx| {
        lists.bluray = bluray;
        cx.set_menus(menus(lists));
    });
    true
}

/// The Open Recent command for row `index`.
pub fn recent_command(index: usize) -> Option<Command> {
    use Command::*;
    [
        OpenRecent0,
        OpenRecent1,
        OpenRecent2,
        OpenRecent3,
        OpenRecent4,
        OpenRecent5,
        OpenRecent6,
        OpenRecent7,
        OpenRecent8,
        OpenRecent9,
    ]
    .get(index)
    .copied()
}

/// The row an Open Recent command opens.
pub fn recent_index(command: Command) -> Option<usize> {
    (0..10).find(|index| recent_command(*index) == Some(command))
}

fn recent_items(titles: &[String]) -> Vec<MenuItem> {
    if titles.is_empty() {
        return vec![MenuItem::action(tr("No Recent Videos"), OpenVideo)];
    }
    titles
        .iter()
        .take(10)
        .enumerate()
        .map(|(index, title)| match index {
            0 => MenuItem::action(title.clone(), OpenRecent0),
            1 => MenuItem::action(title.clone(), OpenRecent1),
            2 => MenuItem::action(title.clone(), OpenRecent2),
            3 => MenuItem::action(title.clone(), OpenRecent3),
            4 => MenuItem::action(title.clone(), OpenRecent4),
            5 => MenuItem::action(title.clone(), OpenRecent5),
            6 => MenuItem::action(title.clone(), OpenRecent6),
            7 => MenuItem::action(title.clone(), OpenRecent7),
            8 => MenuItem::action(title.clone(), OpenRecent8),
            _ => MenuItem::action(title.clone(), OpenRecent9),
        })
        .collect()
}

pub fn set_target(root: WeakEntity<Flick>, window: AnyWindowHandle, cx: &mut App) {
    cx.set_global(Target { root, window });
}

fn run(cx: &mut App, command: Command) {
    with_target(cx, |flick, window, cx| {
        flick.menu_command(command, window, cx)
    });
}

fn with_target(
    cx: &mut App,
    run: impl FnOnce(&mut Flick, &mut gpui::Window, &mut gpui::Context<Flick>),
) {
    let Some(target) = cx.try_global::<Target>() else {
        return;
    };
    let (root, window) = (target.root.clone(), target.window);
    let _ = window.update(cx, |_, window, cx| {
        if let Some(root) = root.upgrade() {
            root.update(cx, |flick, cx| run(flick, window, cx));
        }
    });
}

fn menus(lists: &MenuLists) -> Vec<Menu> {
    let mut dvd = vec![
        MenuItem::action(tr("DVD Title Menu"), DvdTitleMenu),
        MenuItem::action(tr("DVD Root Menu"), DvdRootMenu),
    ];
    if let Some((titles, chapters)) = lists.dvd {
        for (count, chapter) in [(titles, false), (chapters, true)] {
            if count > 0 {
                let name = if chapter {
                    tr("DVD Chapters")
                } else {
                    tr("DVD Titles")
                };
                let items = (1..=count)
                    .map(|number| {
                        let label = if chapter {
                            trf("Chapter {0}", &[&number])
                        } else {
                            trf("DVD Title {0}", &[&number])
                        };
                        MenuItem::action(label, DvdChoice { number, chapter })
                    })
                    .collect();
                dvd.push(MenuItem::submenu(Menu {
                    name: name.into(),
                    items,
                }));
            }
        }
    }
    dvd.extend([
        MenuItem::separator(),
        MenuItem::action(tr("Blu-ray Top Menu"), BlurayTopMenu),
        MenuItem::action(tr("Blu-ray Pop-up Menu"), BlurayPopupMenu),
    ]);
    if let Some((titles, chapters)) = lists.bluray {
        for (count, chapter) in [(titles, false), (chapters, true)] {
            if count > 0 {
                let name = if chapter {
                    tr("Blu-ray Chapters")
                } else {
                    tr("Blu-ray Titles")
                };
                let items = (1..=count)
                    .map(|number| {
                        let label = if chapter {
                            trf("Chapter {0}", &[&number])
                        } else {
                            trf("Blu-ray Title {0}", &[&number])
                        };
                        MenuItem::action(label, BlurayChoice { number, chapter })
                    })
                    .collect();
                dvd.push(MenuItem::submenu(Menu {
                    name: name.into(),
                    items,
                }));
            }
        }
    }
    vec![
        Menu {
            name: "Flick".into(),
            items: vec![
                MenuItem::action(tr("Settings…"), Settings),
                MenuItem::separator(),
                MenuItem::action(tr("Quit Flick"), Quit),
            ],
        },
        Menu {
            name: tr("File").into(),
            items: vec![
                MenuItem::action(tr("Open File…"), OpenVideo),
                MenuItem::action(tr("Open URL…"), OpenUrl),
                MenuItem::action(tr("Open Disc…"), OpenDisc),
                MenuItem::action(tr("Open Capture Device…"), OpenCapture),
                MenuItem::submenu(Menu {
                    name: tr("Open Recent").into(),
                    items: recent_items(&lists.recent),
                }),
                MenuItem::separator(),
                MenuItem::action(tr("Add Videos to Library…"), AddVideos),
                MenuItem::action(tr("Add Folder to Library…"), AddFolder),
                MenuItem::action(tr("Paste Link to Download"), PasteLink),
                MenuItem::separator(),
                MenuItem::action(tr("Convert / Save…"), Convert),
            ],
        },
        Menu {
            name: tr("Playback").into(),
            items: [
                MenuItem::action(tr("Play or Pause"), PlayPause),
                MenuItem::action(tr("Seek Back"), SeekBack),
                MenuItem::action(tr("Seek Forward"), SeekForward),
                MenuItem::action(tr("Go to Time…"), GoToTime),
                MenuItem::separator(),
                MenuItem::action("Slower", Slower),
                MenuItem::action("Faster", Faster),
                MenuItem::action(tr("Normal Speed"), NormalSpeed),
                MenuItem::separator(),
                MenuItem::action(tr("Previous Chapter"), PreviousChapter),
                MenuItem::action(tr("Next Chapter"), NextChapter),
                MenuItem::action(tr("Previous Video"), PreviousVideo),
                MenuItem::action(tr("Next Video"), NextVideo),
                MenuItem::action(tr("Queue and Chapters"), ShowQueue),
                MenuItem::separator(),
            ]
            .into_iter()
            .chain(dvd)
            .chain([
                MenuItem::separator(),
                MenuItem::action(tr("Repeat This Video"), Repeat),
                MenuItem::action(tr("A–B Loop"), AbLoop),
                MenuItem::separator(),
                MenuItem::action("Record", Record),
                MenuItem::action(tr("Add Bookmark"), AddBookmark),
                MenuItem::action(tr("Bookmarks…"), Bookmarks),
                MenuItem::action(tr("Sleep Timer…"), SleepTimer),
            ])
            .collect(),
        },
        Menu {
            name: tr("Video").into(),
            items: vec![
                MenuItem::action(tr("Enter or Exit Fullscreen"), Fullscreen),
                MenuItem::action(tr("Picture in Picture"), PictureInPicture),
                MenuItem::action(tr("Float on Top"), FloatOnTop),
                MenuItem::separator(),
                MenuItem::action(tr("Half Size"), HalfSize),
                MenuItem::action(tr("Actual Size"), ActualSize),
                MenuItem::action(tr("Double Size"), DoubleSize),
                MenuItem::action(tr("Fit to Screen"), FitToScreen),
                MenuItem::separator(),
                MenuItem::action(tr("Video Adjustments"), VideoAdjustments),
                MenuItem::action(tr("Previous Frame"), PreviousFrame),
                MenuItem::action(tr("Next Frame"), NextFrame),
                MenuItem::separator(),
                MenuItem::action(tr("Save Screenshot"), Screenshot),
                MenuItem::action(tr("Copy Frame"), CopyFrame),
                MenuItem::action(tr("Copy Text in Frame"), CopyText),
                MenuItem::action(tr("Media Information"), MediaInfo),
            ],
        },
        Menu {
            name: tr("Audio").into(),
            items: vec![
                MenuItem::action("Mute", Mute),
                MenuItem::action(tr("Volume Up"), VolumeUp),
                MenuItem::action(tr("Volume Down"), VolumeDown),
                MenuItem::separator(),
                MenuItem::action(tr("Audio Earlier"), AudioEarlier),
                MenuItem::action(tr("Audio Later"), AudioLater),
                MenuItem::separator(),
                MenuItem::action(tr("Audio Tracks…"), AudioTracks),
                MenuItem::action(tr("Load Audio File…"), LoadAudio),
                MenuItem::action(tr("Equalizer…"), Equalizer),
            ],
        },
        Menu {
            name: tr("Subtitles").into(),
            items: vec![
                MenuItem::action(tr("Subtitle Tracks…"), SubtitleTracks),
                MenuItem::action(tr("Load Subtitle File…"), LoadSubtitles),
                MenuItem::action(tr("Find Subtitles Online…"), FindSubtitles),
                MenuItem::separator(),
                MenuItem::action(tr("Subtitles Earlier"), SubtitlesEarlier),
                MenuItem::action(tr("Subtitles Later"), SubtitlesLater),
            ],
        },
        Menu {
            name: tr("Help").into(),
            items: vec![
                MenuItem::action(tr("Keyboard Shortcuts"), KeyboardShortcuts),
                MenuItem::action("Messages", Messages),
            ],
        },
    ]
}
