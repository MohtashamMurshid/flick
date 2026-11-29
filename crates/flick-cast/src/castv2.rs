//! Cast V2 playback control for the Google Default Media Receiver.

mod transport;
mod wire;

use std::{collections::HashSet, net::SocketAddr, time::Duration};

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::{
    sync::{Mutex, mpsc, oneshot, watch},
    time::timeout,
};

use crate::Device;

use self::transport::{App, Command, Operation, Reply};

const DEFAULT_APP: &str = "CC1AD845";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// The source and playback options for a Cast LOAD request.
#[derive(Clone, Debug)]
pub struct LoadRequest {
    /// URL reachable by the receiver.
    pub url: String,
    /// MIME type of the media.
    pub content_type: String,
    /// Title displayed by the receiver.
    pub title: Option<String>,
    /// Secondary title displayed by the receiver.
    pub subtitle: Option<String>,
    /// Artwork URLs reachable by the receiver.
    pub images: Vec<String>,
    /// Initial playback position in seconds.
    pub current_time: f64,
    /// Whether playback starts immediately after loading.
    pub autoplay: bool,
    /// WebVTT subtitle tracks available for the media.
    pub tracks: Vec<TextTrack>,
    /// IDs of the tracks to enable on load.
    pub active_track_ids: Vec<u32>,
}

impl LoadRequest {
    /// Creates an autoplay request starting at the beginning.
    pub fn new(url: impl Into<String>, content_type: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            content_type: content_type.into(),
            title: None,
            subtitle: None,
            images: Vec::new(),
            current_time: 0.0,
            autoplay: true,
            tracks: Vec::new(),
            active_track_ids: Vec::new(),
        }
    }

    fn payload(self) -> Result<Value> {
        validate_time(self.current_time)?;
        ensure!(!self.url.trim().is_empty(), "Cast media URL is empty");
        ensure!(
            !self.content_type.trim().is_empty(),
            "Cast media MIME type is empty"
        );

        let ids: HashSet<_> = self.tracks.iter().map(|track| track.id).collect();
        ensure!(
            ids.len() == self.tracks.len() && !ids.contains(&0),
            "Cast track IDs must be distinct positive integers"
        );
        ensure!(
            self.active_track_ids.iter().all(|id| ids.contains(id)),
            "active Cast track IDs must refer to tracks in the load request"
        );

        let mut metadata = json!({"metadataType": 0});
        if let Some(title) = self.title {
            metadata["title"] = json!(title);
        }
        if let Some(subtitle) = self.subtitle {
            metadata["subtitle"] = json!(subtitle);
        }
        if !self.images.is_empty() {
            metadata["images"] = json!(
                self.images
                    .into_iter()
                    .map(|url| json!({"url": url}))
                    .collect::<Vec<_>>()
            );
        }

        let mut payload = json!({
            "type": "LOAD",
            "currentTime": self.current_time,
            "autoplay": self.autoplay,
            "media": {
                "contentId": self.url,
                "contentType": self.content_type,
                "streamType": "BUFFERED",
                "metadata": metadata,
            },
        });
        if !self.tracks.is_empty() {
            payload["media"]["tracks"] = json!(
                self.tracks
                    .into_iter()
                    .map(TextTrack::payload)
                    .collect::<Vec<_>>()
            );
            payload["activeTrackIds"] = json!(self.active_track_ids);
        }
        Ok(payload)
    }
}

/// A WebVTT subtitle track in a Cast load request.
#[derive(Clone, Debug)]
pub struct TextTrack {
    /// Positive track identifier, unique within the load request.
    pub id: u32,
    /// Subtitle URL reachable by the receiver.
    pub url: String,
    /// Label displayed by the receiver.
    pub name: String,
    /// Optional BCP 47 language tag such as `en` or `pt-BR`.
    pub language: Option<String>,
}

impl TextTrack {
    fn payload(self) -> Value {
        let mut track = json!({
            "trackId": self.id,
            "type": "TEXT",
            "subtype": "SUBTITLES",
            "trackContentId": self.url,
            "trackContentType": "text/vtt",
            "name": self.name,
        });
        if let Some(language) = self.language {
            track["language"] = json!(language);
        }
        track
    }
}

/// Volume fields reported by the receiver or its media application.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
pub struct Volume {
    /// Volume from zero to one, if reported.
    pub level: Option<f64>,
    /// Whether volume is muted, if reported.
    pub muted: Option<bool>,
}

/// The player's state on the receiver.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PlayerState {
    /// The receiver is playing media.
    Playing,
    /// The receiver has paused media.
    Paused,
    /// Playback has stopped or there is no active media.
    Idle,
    /// The receiver is buffering media.
    Buffering,
    /// The receiver is loading media.
    Loading,
    /// The receiver omitted the state or reported an unrecognized state.
    #[default]
    #[serde(other)]
    Unknown,
}

/// Playback details reported by the Cast media application.
#[derive(Clone, Debug, PartialEq)]
pub struct MediaStatus {
    /// The receiver's ID for this media session.
    pub media_session_id: u64,
    /// The last state reported by the receiver.
    pub player_state: PlayerState,
    /// The reason from the receiver when playback goes idle, such as `FINISHED`.
    pub idle_reason: Option<String>,
    /// The last playback position reported by the receiver, in seconds.
    pub current_time: f64,
    /// Media duration in seconds, if reported.
    pub duration: Option<f64>,
    /// Media volume, if reported. Device volume is in [`CastStatus::receiver_volume`].
    pub volume: Option<Volume>,
}

/// The most recent receiver and media state observed by a Cast session.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CastStatus {
    /// Whether the Cast connection is open.
    pub connected: bool,
    /// Whether the session is connected to the Default Media Receiver app.
    pub app_active: bool,
    /// The device volume, if reported.
    pub receiver_volume: Option<Volume>,
    /// The most recently reported media session, if any.
    pub media: Option<MediaStatus>,
    /// The connection error, if the session ended unexpectedly.
    pub disconnect_reason: Option<String>,
}

/// A connection to one Cast device. Requires a Tokio runtime with I/O and time enabled.
pub struct CastSession {
    commands: mpsc::Sender<Command>,
    updates: watch::Receiver<CastStatus>,
    app_setup: Mutex<()>,
}

impl CastSession {
    /// Opens the Cast connection and joins or launches the Default Media Receiver.
    ///
    /// Cast devices use local, self-signed certificates. TLS encrypts the session
    /// and verifies the handshake signature against the presented certificate.
    /// The certificate chain and device identity are unauthenticated.
    pub async fn connect(device: &Device) -> Result<Self> {
        Self::connect_address(device.address)
            .await
            .with_context(|| format!("connect to Cast device {}", device.name))
    }

    async fn connect_address(address: SocketAddr) -> Result<Self> {
        let (commands, updates) = transport::start(address).await?;
        let session = Self {
            commands,
            updates,
            app_setup: Mutex::new(()),
        };
        session.ensure_app().await?;
        Ok(session)
    }

    /// Loads media, starting the receiver app again if it has stopped.
    pub async fn load(&self, request: LoadRequest) -> Result<MediaStatus> {
        let payload = request.payload()?;
        self.ensure_app().await?;
        match self.request(Operation::Media(payload)).await? {
            Reply::Media(Some(media)) => Ok(media),
            _ => bail!("Cast receiver returned no media status for LOAD"),
        }
    }

    /// Resumes the active media.
    pub async fn play(&self) -> Result<()> {
        self.media_command(json!({"type": "PLAY"})).await
    }

    /// Pauses the active media.
    pub async fn pause(&self) -> Result<()> {
        self.media_command(json!({"type": "PAUSE"})).await
    }

    /// Seeks to an absolute position in seconds.
    pub async fn seek(&self, seconds: f64) -> Result<()> {
        validate_time(seconds)?;
        self.media_command(json!({"type": "SEEK", "currentTime": seconds}))
            .await
    }

    /// Stops the active media and leaves the receiver app open.
    pub async fn stop(&self) -> Result<()> {
        self.media_command(json!({"type": "STOP"})).await
    }

    /// Stops the Default Media Receiver app on the Cast device.
    pub async fn stop_receiver(&self) -> Result<()> {
        self.request(Operation::StopReceiver).await.map(|_| ())
    }

    /// Sets the device volume, from zero to one.
    pub async fn set_volume(&self, level: f64) -> Result<()> {
        ensure!(
            (0.0..=1.0).contains(&level),
            "Cast volume must be between zero and one"
        );
        self.set_receiver_volume(json!({"level": level})).await
    }

    /// Mutes or unmutes the device.
    pub async fn set_muted(&self, muted: bool) -> Result<()> {
        self.set_receiver_volume(json!({"muted": muted})).await
    }

    /// Requests fresh receiver and media status and returns the latest snapshot.
    pub async fn status(&self) -> Result<CastStatus> {
        self.request(Operation::Receiver(json!({"type": "GET_STATUS"})))
            .await?;
        if self.updates.borrow().app_active {
            self.request(Operation::Media(json!({"type": "GET_STATUS"})))
                .await?;
        }
        Ok(self.updates.borrow().clone())
    }

    /// Subscribes to status snapshots, including unsolicited updates and disconnection.
    /// Use the receiver's current value for the initial snapshot.
    pub fn subscribe(&self) -> watch::Receiver<CastStatus> {
        let mut updates = self.updates.clone();
        updates.borrow_and_update();
        updates
    }

    /// Closes this Cast connection. Media already playing may continue on the receiver.
    pub async fn close(&self) -> Result<()> {
        self.command(Command::Close).await
    }

    async fn ensure_app(&self) -> Result<()> {
        let _setup = self.app_setup.lock().await;
        let state = self.updates.borrow().clone();
        ensure!(state.connected, "{}", self.connection_error());
        if state.app_active {
            return Ok(());
        }
        let existing = self.receiver_app(json!({"type": "GET_STATUS"})).await?;
        let app = if let Some(app) = existing {
            app
        } else {
            self.receiver_app(json!({"type": "LAUNCH", "appId": DEFAULT_APP}))
                .await?
                .context("Cast receiver did not launch the Default Media Receiver")?
        };
        self.command(|reply| Command::ConnectApp(app, reply)).await
    }

    async fn receiver_app(&self, payload: Value) -> Result<Option<App>> {
        match self.request(Operation::Receiver(payload)).await? {
            Reply::Receiver(receiver) => Ok(receiver.default_app().cloned()),
            Reply::Media(_) => bail!("unexpected media response on the Cast receiver channel"),
        }
    }

    async fn set_receiver_volume(&self, volume: Value) -> Result<()> {
        self.request(Operation::Receiver(
            json!({"type": "SET_VOLUME", "volume": volume}),
        ))
        .await
        .map(|_| ())
    }

    async fn media_command(&self, payload: Value) -> Result<()> {
        self.request(Operation::Media(payload)).await.map(|_| ())
    }

    async fn request(&self, operation: Operation) -> Result<Reply> {
        self.command(|reply| Command::Request(operation, reply))
            .await
    }

    async fn command<T>(
        &self,
        command: impl FnOnce(oneshot::Sender<Result<T>>) -> Command,
    ) -> Result<T> {
        timeout(REQUEST_TIMEOUT, async {
            let (reply, response) = oneshot::channel();
            self.commands
                .send(command(reply))
                .await
                .map_err(|_| self.connection_error())?;
            response.await.map_err(|_| self.connection_error())?
        })
        .await
        .context("Cast request timed out")?
    }

    fn connection_error(&self) -> anyhow::Error {
        let state = self.updates.borrow();
        anyhow::anyhow!(
            state
                .disconnect_reason
                .clone()
                .unwrap_or_else(|| "Cast connection is closed".into())
        )
    }
}

fn validate_time(seconds: f64) -> Result<()> {
    ensure!(
        seconds.is_finite() && seconds >= 0.0,
        "Cast playback time must be finite and nonnegative"
    );
    Ok(())
}

#[cfg(test)]
mod tests;
