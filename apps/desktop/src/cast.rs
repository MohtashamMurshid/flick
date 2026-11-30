//! Discovery and playback on a TV. The desktop only sends commands and reads
//! events. Receiver connections and media servers live on the worker thread.

use crate::i18n::tr;
mod media;
mod state;

pub(crate) use media::Request;
pub(crate) use state::{Session, SessionState};

use anyhow::{Context, Result, ensure};
use flick_cast::{CastSession, MediaServer, PlayerState};
use flick_network::{
    ssdp,
    upnp::{self, UpnpClient},
};
use reqwest::Url;
use std::{
    collections::HashSet,
    net::SocketAddr,
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender},
    },
    time::Duration,
};
use tokio::{sync::mpsc as commands, task::JoinSet};

const DISCOVERY_TIME: Duration = Duration::from_secs(3);
const POLL_TIME: Duration = Duration::from_secs(1);
const STATUS_TIMEOUT: Duration = Duration::from_secs(4);
const STOP_TIME: Duration = Duration::from_secs(3);

#[derive(Clone)]
pub(crate) enum Device {
    Cast(flick_cast::Device),
    Dlna {
        id: String,
        name: String,
        transport: Arc<upnp::Service>,
        rendering: Option<Arc<upnp::Service>>,
    },
}

impl Device {
    pub(crate) fn name(&self) -> &str {
        match self {
            Self::Cast(device) => &device.name,
            Self::Dlna { name, .. } => name,
        }
    }

    pub(crate) fn id(&self) -> &str {
        match self {
            Self::Cast(device) => &device.id,
            Self::Dlna { id, .. } => id,
        }
    }

    pub(crate) fn kind(&self) -> &'static str {
        match self {
            Self::Cast(_) => "Google Cast",
            Self::Dlna { .. } => "DLNA",
        }
    }

    pub(crate) fn has_volume(&self) -> bool {
        match self {
            Self::Cast(_) => true,
            Self::Dlna { rendering, .. } => rendering.is_some(),
        }
    }

    async fn address(&self) -> Result<SocketAddr> {
        match self {
            Self::Cast(device) => Ok(device.address),
            Self::Dlna { transport, .. } => {
                let url = &transport.control_url;
                tokio::net::lookup_host((
                    url.host_str()
                        .context(tr("Missing renderer host"))?
                        .trim_matches(['[', ']']),
                    url.port_or_known_default()
                        .context(tr("Missing renderer port"))?,
                ))
                .await?
                .min_by_key(|addr| addr.is_ipv6())
                .context(tr("No address for UPnP renderer"))
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Playback {
    pub position: f64,
    pub duration: f64,
    pub paused: bool,
    pub volume: f64,
    pub muted: bool,
    pub buffering: bool,
}

impl Playback {
    fn set_position(&mut self, time: f64) {
        if time.is_finite() && time >= 0. {
            self.position = if self.duration > 0. {
                time.min(self.duration)
            } else {
                time
            };
        }
    }

    fn set_duration(&mut self, duration: Option<f64>) {
        if let Some(duration) = duration.filter(|d| d.is_finite() && *d > 0.) {
            self.duration = duration;
            self.set_position(self.position);
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Control {
    Pause(bool),
    Seek(f64),
    Volume(f64),
    Mute(bool),
}

pub(crate) enum Command {
    Discover(u64),
    Start {
        id: u64,
        device: Device,
        request: Box<Request>,
        initial: Playback,
    },
    Control(u64, Control),
    Stop {
        id: u64,
        sample: bool,
    },
    Shutdown,
}

pub(crate) enum Event {
    Devices(u64, Result<Vec<Device>, String>),
    Session(u64, SessionEvent),
}

#[derive(Debug)]
pub(crate) enum SessionEvent {
    Started(Playback),
    Status(Playback),
    Stopped(Playback),
    Ended(Playback),
    Failed(String, Option<Playback>),
}

pub(crate) struct Worker {
    commands: commands::UnboundedSender<Command>,
    events: Receiver<Event>,
}

impl Worker {
    pub(crate) fn start() -> Result<Self> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let (commands, receiver) = commands::unbounded_channel();
        let (sender, events) = mpsc::channel();
        std::thread::Builder::new()
            .name("flick-cast".into())
            .spawn(move || runtime.block_on(run(receiver, sender)))?;
        Ok(Self { commands, events })
    }

    pub(crate) fn send(&self, command: Command) -> bool {
        self.commands.send(command).is_ok()
    }

    pub(crate) fn events(&self) -> impl Iterator<Item = Event> + '_ {
        self.events.try_iter()
    }
}

async fn discover_dlna() -> Result<Vec<Device>> {
    let replies = ssdp::discover(ssdp::MEDIA_RENDERER, DISCOVERY_TIME).await?;
    let client = UpnpClient::new()?;
    let mut descriptions = JoinSet::new();
    for reply in replies {
        let client = client.clone();
        descriptions.spawn(async move { client.fetch_device(&reply.location).await });
    }
    let mut devices = Vec::new();
    let mut seen = HashSet::new();
    let deadline = tokio::time::Instant::now() + DISCOVERY_TIME;
    while let Ok(Some(result)) = tokio::time::timeout_at(deadline, descriptions.join_next()).await {
        match result {
            Ok(Ok(device)) => {
                if let Some(transport) = device.service(upnp::AV_TRANSPORT).cloned()
                    && seen.insert(device.udn.clone())
                {
                    let rendering = device
                        .service(upnp::RENDERING_CONTROL)
                        .cloned()
                        .map(Arc::new);
                    devices.push(Device::Dlna {
                        id: device.udn,
                        name: device.friendly_name,
                        transport: Arc::new(transport),
                        rendering,
                    });
                }
            }
            Ok(Err(error)) => tracing::debug!(%error, "Could not read DLNA device description"),
            Err(error) => tracing::debug!(%error, "DLNA discovery task failed"),
        }
    }
    Ok(devices)
}

async fn discover_devices() -> Result<Vec<Device>, String> {
    let (cast, dlna) = tokio::join!(flick_cast::discover(DISCOVERY_TIME), discover_dlna());
    if let Err(error) = &cast {
        tracing::debug!(%error, "Google Cast discovery failed");
    }
    if let Err(error) = &dlna {
        tracing::debug!(%error, "DLNA discovery failed");
    }
    if cast.is_err() && dlna.is_err() {
        return Err(tr("Can't search for TVs on this network.").into());
    }
    let mut devices = dlna.unwrap_or_default();
    devices.extend(cast.unwrap_or_default().into_iter().map(Device::Cast));
    devices.sort_by_cached_key(|device| {
        (
            device.name().to_lowercase(),
            device.kind(),
            device.id().to_owned(),
        )
    });
    Ok(devices)
}

enum Connection {
    Cast {
        session: CastSession,
        media_id: u64,
    },
    Dlna {
        client: UpnpClient,
        transport: Arc<upnp::Service>,
        rendering: Option<Arc<upnp::Service>>,
        url: Url,
    },
}

impl Connection {
    async fn control(&self, command: Control) -> Result<()> {
        use Control::*;
        match (self, command) {
            (Self::Cast { session, .. }, Pause(true)) => session.pause().await,
            (Self::Cast { session, .. }, Pause(false)) => session.play().await,
            (Self::Cast { session, .. }, Seek(time)) => session.seek(time).await,
            (Self::Cast { session, .. }, Volume(volume)) => session.set_volume(volume / 100.).await,
            (Self::Cast { session, .. }, Mute(muted)) => session.set_muted(muted).await,
            (
                Self::Dlna {
                    client, transport, ..
                },
                Pause(true),
            ) => client.pause(transport).await,
            (
                Self::Dlna {
                    client, transport, ..
                },
                Pause(false),
            ) => client.play(transport).await,
            (
                Self::Dlna {
                    client, transport, ..
                },
                Seek(time),
            ) => client.seek(transport, time.round() as u64).await,
            (
                Self::Dlna {
                    client,
                    rendering: Some(service),
                    ..
                },
                Volume(volume),
            ) => client.set_volume(service, volume.round() as u16).await,
            (
                Self::Dlna {
                    client,
                    rendering: Some(service),
                    ..
                },
                Mute(muted),
            ) => client.set_mute(service, muted).await,
            (
                Self::Dlna {
                    rendering: None, ..
                },
                Volume(_) | Mute(_),
            ) => Ok(()),
        }
    }

    async fn sample(&self, status: &mut Playback) -> Result<bool> {
        match self {
            Self::Cast { session, media_id } => {
                let next = session.status().await?;
                ensure!(next.connected, tr("Receiver disconnected"));
                let Some(media) = next.media else {
                    return Ok(false);
                };
                if media.media_session_id != *media_id {
                    return Ok(false);
                }
                status.set_duration(media.duration);
                if media.player_state == PlayerState::Idle {
                    ensure!(
                        media.idle_reason.as_deref() != Some("ERROR"),
                        tr("Receiver could not play the video")
                    );
                    if media.idle_reason.as_deref() == Some("FINISHED") && status.duration > 0. {
                        status.position = status.duration;
                    }
                    return Ok(false);
                }
                update_cast_playback(status, &media);
                if let Some(volume) = next.receiver_volume.or(media.volume) {
                    if let Some(level) = volume.level {
                        status.volume = level.clamp(0., 1.) * 100.;
                    }
                    if let Some(muted) = volume.muted {
                        status.muted = muted;
                    }
                }
                Ok(true)
            }
            Self::Dlna {
                client,
                transport,
                rendering,
                url,
            } => {
                let volume = async {
                    match rendering {
                        Some(service) => {
                            tokio::time::timeout(POLL_TIME, client.get_volume(service))
                                .await
                                .ok()
                                .and_then(Result::ok)
                        }
                        None => None,
                    }
                };
                let (position, transport, volume) = tokio::join!(
                    client.get_position_info(transport),
                    client.get_transport_info(transport),
                    volume,
                );
                let transport = transport?;
                ensure!(
                    transport.status.as_deref() != Some("ERROR_OCCURRED"),
                    tr("Renderer could not play the video")
                );
                let position = position?;
                if position.track_uri.is_some_and(|track| track != *url) {
                    return Ok(false);
                }
                let active = !matches!(transport.state.as_str(), "STOPPED" | "NO_MEDIA_PRESENT");
                status.set_duration(position.duration_seconds);
                if let Some(time) = position
                    .relative_time_seconds
                    .or(position.absolute_time_seconds)
                    && (active || time > 0.)
                {
                    status.set_position(time);
                }
                if let Some(volume) = volume {
                    status.volume = f64::from(volume.min(100));
                }
                status.paused = transport.state == "PAUSED_PLAYBACK";
                status.buffering = transport.state == "TRANSITIONING";
                Ok(active)
            }
        }
    }

    async fn stop(&self) -> Result<()> {
        match self {
            Self::Cast { session, media_id } => {
                let own_media = session
                    .subscribe()
                    .borrow()
                    .media
                    .as_ref()
                    .is_some_and(|media| {
                        media.media_session_id == *media_id
                            && media.player_state != PlayerState::Idle
                    });
                let stopped = if own_media {
                    tokio::time::timeout(STOP_TIME, session.stop())
                        .await
                        .context(tr("Timed out stopping Cast playback"))
                        .and_then(|result| result)
                } else {
                    Ok(())
                };
                let _ = tokio::time::timeout(STOP_TIME, session.close()).await;
                stopped
            }
            Self::Dlna {
                client, transport, ..
            } => tokio::time::timeout(STOP_TIME, client.stop(transport)).await?,
        }
    }
}

fn update_cast_playback(playback: &mut Playback, media: &flick_cast::MediaStatus) {
    playback.set_duration(media.duration);
    playback.set_position(media.current_time);
    playback.paused = media.player_state == PlayerState::Paused;
    playback.buffering = matches!(
        media.player_state,
        PlayerState::Buffering | PlayerState::Loading
    );
}

struct Active {
    id: u64,
    connection: Connection,
    playback: Playback,
    _server: Option<MediaServer>,
}

impl Active {
    async fn start(
        id: u64,
        device: Device,
        request: Request,
        mut playback: Playback,
    ) -> Result<Self> {
        let (load, server) = media::prepare(&device, request).await?;
        playback.paused = false;
        playback.buffering = false;
        let connection = match device {
            Device::Cast(device) => {
                let session = CastSession::connect(&device)
                    .await
                    .context(tr("Can't connect to the TV."))?;
                let loaded = session
                    .load(load)
                    .await
                    .context(tr("The TV couldn't open this video."))?;
                ensure!(
                    loaded.player_state != PlayerState::Idle,
                    tr("The TV couldn't open this video.")
                );
                update_cast_playback(&mut playback, &loaded);
                Connection::Cast {
                    session,
                    media_id: loaded.media_session_id,
                }
            }
            Device::Dlna {
                transport,
                rendering,
                ..
            } => {
                let client = UpnpClient::new()?;
                let url = Url::parse(&load.url)?;
                let poster = load.images.first().and_then(|url| Url::parse(url).ok());
                client
                    .set_av_transport_uri_with_art(
                        &transport,
                        &url,
                        load.title.as_deref().unwrap_or_default(),
                        &load.content_type,
                        poster.as_ref(),
                    )
                    .await
                    .context(tr("The TV couldn't open this video."))?;
                let connection = Connection::Dlna {
                    client,
                    transport,
                    rendering,
                    url,
                };
                if let Err(error) = start_dlna(&connection, load.current_time).await {
                    let _ = connection.stop().await;
                    return Err(error);
                }
                connection
            }
        };
        Ok(Self {
            id,
            connection,
            playback,
            _server: server,
        })
    }

    fn event(&self, sender: &Sender<Event>, event: SessionEvent) {
        let _ = sender.send(Event::Session(self.id, event));
    }
}

async fn start_dlna(connection: &Connection, time: f64) -> Result<()> {
    connection
        .control(Control::Pause(false))
        .await
        .context(tr("The TV couldn't play this video."))?;
    if time >= 0.5 {
        connection
            .control(Control::Seek(time))
            .await
            .context(tr("The TV couldn't seek to the current position."))?;
    }
    Ok(())
}

async fn run(mut commands: commands::UnboundedReceiver<Command>, events: Sender<Event>) {
    let mut active: Option<Active> = None;
    let mut discovery: Option<tokio::task::JoinHandle<()>> = None;
    let mut pending = None;
    let mut timer = tokio::time::interval(POLL_TIME);
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        let command = if let Some(command) = pending.take() {
            Some(command)
        } else {
            tokio::select! {
                command = commands.recv() => command,
                _ = timer.tick(), if active.is_some() => {
                    if let Some(current) = &mut active
                        && !poll(current, &events).await
                    {
                        active = None;
                    }
                    continue;
                }
            }
        };
        match command {
            Some(Command::Discover(id)) => {
                if let Some(task) = discovery.take() {
                    task.abort();
                }
                let sender = events.clone();
                discovery = Some(tokio::spawn(async move {
                    let _ = sender.send(Event::Devices(id, discover_devices().await));
                }));
            }
            Some(Command::Start {
                id,
                device,
                request,
                initial,
            }) => {
                if let Some(previous) = active.take() {
                    let _ = previous.connection.stop().await;
                }
                match Active::start(id, device, *request, initial).await {
                    Ok(current) => {
                        current.event(&events, SessionEvent::Started(current.playback));
                        active = Some(current);
                        timer.reset();
                    }
                    Err(error) => {
                        tracing::debug!(%error, "Could not start casting");
                        let _ = events.send(Event::Session(
                            id,
                            SessionEvent::Failed(error.to_string(), None),
                        ));
                    }
                }
            }
            Some(Command::Control(id, mut control)) => {
                // A drag can move the volume slider faster than the TV can
                // answer. Send the newest volume from each queued run.
                if matches!(control, Control::Volume(_)) {
                    while let Ok(next) = commands.try_recv() {
                        match next {
                            Command::Control(next_id, value @ Control::Volume(_))
                                if next_id == id =>
                            {
                                control = value
                            }
                            next => {
                                pending = Some(next);
                                break;
                            }
                        }
                    }
                }
                if let Some(current) = &mut active
                    && current.id == id
                    && !apply_control(current, control, &events).await
                {
                    active = None;
                }
            }
            Some(Command::Stop { id, sample }) => {
                if active.as_ref().is_some_and(|current| current.id == id)
                    && let Some(mut current) = active.take()
                {
                    let ended = sample
                        && matches!(
                            tokio::time::timeout(
                                STOP_TIME,
                                current.connection.sample(&mut current.playback)
                            )
                            .await,
                            Ok(Ok(false))
                        );
                    if ended {
                        current.playback.paused = true;
                        current.event(&events, SessionEvent::Ended(current.playback));
                        continue;
                    }
                    match current.connection.stop().await {
                        Ok(()) => current.event(&events, SessionEvent::Stopped(current.playback)),
                        Err(error) => {
                            tracing::debug!(%error, "Could not stop casting");
                            current.event(
                                &events,
                                SessionEvent::Failed(
                                    tr("Couldn't stop playback on the TV.").into(),
                                    Some(current.playback),
                                ),
                            );
                        }
                    }
                }
            }
            Some(Command::Shutdown) | None => {
                if let Some(current) = active.take() {
                    let _ = current.connection.stop().await;
                }
                break;
            }
        }
    }
}

async fn poll(current: &mut Active, events: &Sender<Event>) -> bool {
    let result = tokio::time::timeout(
        STATUS_TIMEOUT,
        current.connection.sample(&mut current.playback),
    )
    .await
    .context(tr("TV status timed out"))
    .and_then(|result| result);
    match result {
        Ok(true) => {
            current.event(events, SessionEvent::Status(current.playback));
            true
        }
        Ok(false) => {
            current.playback.paused = true;
            current.event(events, SessionEvent::Ended(current.playback));
            false
        }
        Err(error) => {
            tracing::debug!(%error, "Could not read TV playback status");
            let _ = current.connection.stop().await;
            current.event(
                events,
                SessionEvent::Failed(
                    tr("Playback on the TV stopped responding.").into(),
                    Some(current.playback),
                ),
            );
            false
        }
    }
}

async fn apply_control(current: &mut Active, control: Control, events: &Sender<Event>) -> bool {
    if let Err(error) = current.connection.control(control).await {
        tracing::debug!(%error, "TV playback command failed");
        let _ = current.connection.stop().await;
        current.event(
            events,
            SessionEvent::Failed(
                tr("The TV couldn't complete the playback command.").into(),
                Some(current.playback),
            ),
        );
        return false;
    }
    match control {
        Control::Pause(paused) => current.playback.paused = paused,
        Control::Seek(time) => current.playback.set_position(time),
        Control::Volume(volume) => current.playback.volume = volume,
        Control::Mute(muted) => current.playback.muted = muted,
    }
    current.event(events, SessionEvent::Status(current.playback));
    true
}
