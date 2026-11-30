use serde::{Deserialize, Serialize};

/// Current playback state.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaybackState {
    /// No media is playing.
    #[default]
    Stopped,
    /// Playback is advancing.
    Playing,
    /// Playback is paused.
    Paused,
    /// Playback is waiting for more media data.
    Buffering,
}

/// Playback state published by the application.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Status {
    /// Transport state.
    pub state: PlaybackState,
    /// Display title of the current media.
    pub title: String,
    /// Source type supplied by the player, such as `local` or `stream`.
    pub source_kind: Option<String>,
    /// Current position in seconds.
    pub position: f64,
    /// Total duration in seconds, or zero when unknown.
    pub duration: f64,
    /// Volume percentage from 0 to 200.
    pub volume: u32,
    /// Whether audio is muted.
    pub muted: bool,
    /// Playback speed multiplier.
    pub speed: f64,
    /// Whether the player is fullscreen.
    pub fullscreen: bool,
    /// Whether the queue repeats.
    pub repeat: bool,
    /// Whether the queue plays in shuffled order.
    pub shuffle: bool,
    /// Whether the current file loops.
    pub loop_file: bool,
    /// Zero-based queue index of the current item, when it belongs to the queue.
    pub queue_index: Option<usize>,
    /// Available audio tracks.
    pub audio_tracks: Vec<Track>,
    /// Available subtitle tracks.
    pub subtitle_tracks: Vec<Track>,
    /// Chapters in playback order.
    pub chapters: Vec<Chapter>,
    /// ID of the current poster, if available.
    pub poster_id: Option<String>,
    /// Snapshot revision assigned by the server.
    pub revision: u64,
}

impl Default for Status {
    fn default() -> Self {
        Self {
            state: PlaybackState::Stopped,
            title: String::new(),
            source_kind: None,
            position: 0.0,
            duration: 0.0,
            volume: 100,
            muted: false,
            speed: 1.0,
            fullscreen: false,
            repeat: false,
            shuffle: false,
            loop_file: false,
            queue_index: None,
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
            chapters: Vec::new(),
            poster_id: None,
            revision: 0,
        }
    }
}

/// One audio or subtitle track.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct Track {
    /// Track ID supplied by the player.
    pub id: i64,
    /// Display title, which may be empty.
    pub title: String,
    /// Language code or display name, when known.
    pub language: Option<String>,
    /// Whether this track is selected.
    pub selected: bool,
}

/// One chapter in the current media.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Chapter {
    /// Chapter display title.
    pub title: String,
    /// Chapter start time in seconds.
    pub start: f64,
}

/// One item in the playback queue.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct QueueItem {
    /// Display title.
    pub title: String,
    /// Duration in seconds, when known.
    pub duration: Option<f64>,
}

/// One item in the library exposed to remotes.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct LibraryItem {
    /// Opaque ID supplied by the application.
    pub id: String,
    /// Display title.
    pub title: String,
    /// Duration in seconds, when known.
    pub duration: Option<f64>,
}

/// Direction for a chapter jump.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChapterDirection {
    /// Go to the next chapter.
    Next,
    /// Go to the previous chapter.
    Previous,
}

/// A playback operation requested by an HTTP client.
///
/// JSON names use snake_case. Commands with a payload include a `value`
/// field, such as `{"command":"seek","value":30}`.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "command", content = "value", rename_all = "snake_case")]
pub enum Command {
    /// Toggle between playback and pause.
    TogglePause,
    /// Start or resume playback.
    Play,
    /// Pause playback.
    Pause,
    /// Stop playback.
    Stop,
    /// Seek to an absolute position in seconds.
    Seek(f64),
    /// Seek by a signed offset in seconds.
    SeekRelative(f64),
    /// Set volume from 0 to 200 percent.
    SetVolume(u32),
    /// Set mute on or off.
    Mute(bool),
    /// Move to the next queue item.
    Next,
    /// Move to the previous queue item.
    Previous,
    /// Play the item at a zero-based queue index.
    PlayQueueIndex(usize),
    /// Play a library item by its opaque ID.
    PlayLibraryItem(String),
    /// Set a positive playback speed multiplier.
    SetSpeed(f64),
    /// Toggle player fullscreen.
    ToggleFullscreen,
    /// Select an audio track, or turn audio off with `None`.
    SelectAudio(Option<i64>),
    /// Select a subtitle track, or turn subtitles off with `None`.
    SelectSubtitle(Option<i64>),
    /// Set queue repeat on or off.
    SetRepeat(bool),
    /// Set shuffle on or off.
    SetShuffle(bool),
    /// Set single-file looping on or off.
    SetLoop(bool),
    /// Jump to a chapter in the given direction.
    Chapter(ChapterDirection),
    /// Add a library item to the queue by its opaque ID.
    Enqueue(String),
}
