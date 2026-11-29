//! The macOS menu bar, as in IINA: File, Playback, Video, Audio,
//! Subtitles, and Help menus with the player's commands. Each item is an
//! app-level action that runs a [`Command`] on the main window's view, so
//! it works whatever has keyboard focus. Shortcuts stay with Flick's own
//! rebindable keys rather than menu key equivalents.

use gpui::{AnyWindowHandle, App, Global, Menu, MenuItem, WeakEntity, actions};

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

/// Registers the commands and, on macOS, shows the menu bar.
pub fn init(cx: &mut App) {
    register(cx);
    if cfg!(target_os = "macos") {
        cx.set_menus(menus(&[]));
    }
}

/// Lists `titles`, the most recent videos first, under File › Open Recent.
pub fn set_recent(cx: &mut App, titles: &[String]) {
    if cfg!(target_os = "macos") {
        cx.set_menus(menus(titles));
    }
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
        return vec![MenuItem::action("No Recent Videos", OpenVideo)];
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
    let Some(target) = cx.try_global::<Target>() else {
        return;
    };
    let (root, window) = (target.root.clone(), target.window);
    let _ = window.update(cx, |_, window, cx| {
        if let Some(root) = root.upgrade() {
            root.update(cx, |flick, cx| flick.menu_command(command, window, cx));
        }
    });
}

fn menus(recent: &[String]) -> Vec<Menu> {
    vec![
        Menu {
            name: "Flick".into(),
            items: vec![
                MenuItem::action("Settings…", Settings),
                MenuItem::separator(),
                MenuItem::action("Quit Flick", Quit),
            ],
        },
        Menu {
            name: "File".into(),
            items: vec![
                MenuItem::action("Open File…", OpenVideo),
                MenuItem::action("Open URL…", OpenUrl),
                MenuItem::action("Open Disc…", OpenDisc),
                MenuItem::action("Open Capture Device…", OpenCapture),
                MenuItem::submenu(Menu {
                    name: "Open Recent".into(),
                    items: recent_items(recent),
                }),
                MenuItem::separator(),
                MenuItem::action("Add Videos to Library…", AddVideos),
                MenuItem::action("Add Folder to Library…", AddFolder),
                MenuItem::action("Paste Link to Download", PasteLink),
                MenuItem::separator(),
                MenuItem::action("Convert / Save…", Convert),
            ],
        },
        Menu {
            name: "Playback".into(),
            items: vec![
                MenuItem::action("Play or Pause", PlayPause),
                MenuItem::action("Seek Back", SeekBack),
                MenuItem::action("Seek Forward", SeekForward),
                MenuItem::action("Go to Time…", GoToTime),
                MenuItem::separator(),
                MenuItem::action("Slower", Slower),
                MenuItem::action("Faster", Faster),
                MenuItem::action("Normal Speed", NormalSpeed),
                MenuItem::separator(),
                MenuItem::action("Previous Chapter", PreviousChapter),
                MenuItem::action("Next Chapter", NextChapter),
                MenuItem::action("Previous Video", PreviousVideo),
                MenuItem::action("Next Video", NextVideo),
                MenuItem::action("Queue and Chapters", ShowQueue),
                MenuItem::separator(),
                MenuItem::action("Repeat This Video", Repeat),
                MenuItem::action("A–B Loop", AbLoop),
                MenuItem::separator(),
                MenuItem::action("Record", Record),
                MenuItem::action("Add Bookmark", AddBookmark),
                MenuItem::action("Bookmarks…", Bookmarks),
                MenuItem::action("Sleep Timer…", SleepTimer),
            ],
        },
        Menu {
            name: "Video".into(),
            items: vec![
                MenuItem::action("Enter or Exit Fullscreen", Fullscreen),
                MenuItem::action("Picture in Picture", PictureInPicture),
                MenuItem::action("Float on Top", FloatOnTop),
                MenuItem::separator(),
                MenuItem::action("Half Size", HalfSize),
                MenuItem::action("Actual Size", ActualSize),
                MenuItem::action("Double Size", DoubleSize),
                MenuItem::action("Fit to Screen", FitToScreen),
                MenuItem::separator(),
                MenuItem::action("Video Adjustments", VideoAdjustments),
                MenuItem::action("Previous Frame", PreviousFrame),
                MenuItem::action("Next Frame", NextFrame),
                MenuItem::separator(),
                MenuItem::action("Save Screenshot", Screenshot),
                MenuItem::action("Copy Frame", CopyFrame),
                MenuItem::action("Copy Text in Frame", CopyText),
                MenuItem::action("Media Information", MediaInfo),
            ],
        },
        Menu {
            name: "Audio".into(),
            items: vec![
                MenuItem::action("Mute", Mute),
                MenuItem::action("Volume Up", VolumeUp),
                MenuItem::action("Volume Down", VolumeDown),
                MenuItem::separator(),
                MenuItem::action("Audio Earlier", AudioEarlier),
                MenuItem::action("Audio Later", AudioLater),
                MenuItem::separator(),
                MenuItem::action("Audio Tracks…", AudioTracks),
                MenuItem::action("Load Audio File…", LoadAudio),
                MenuItem::action("Equalizer…", Equalizer),
            ],
        },
        Menu {
            name: "Subtitles".into(),
            items: vec![
                MenuItem::action("Subtitle Tracks…", SubtitleTracks),
                MenuItem::action("Load Subtitle File…", LoadSubtitles),
                MenuItem::action("Find Subtitles Online…", FindSubtitles),
                MenuItem::separator(),
                MenuItem::action("Subtitles Earlier", SubtitlesEarlier),
                MenuItem::action("Subtitles Later", SubtitlesLater),
            ],
        },
        Menu {
            name: "Help".into(),
            items: vec![
                MenuItem::action("Keyboard Shortcuts", KeyboardShortcuts),
                MenuItem::action("Messages", Messages),
            ],
        },
    ]
}
