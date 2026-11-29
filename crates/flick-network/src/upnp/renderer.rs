use anyhow::{Context, Result, ensure};
use reqwest::Url;
use roxmltree::Node;

use crate::parse_duration;
use crate::xml::{child, escape, field, resolve_url, text, valid_character};

use super::content::{DC_NS, DIDL_NS, UPNP_NS};
use super::{AV_TRANSPORT, RENDERING_CONTROL, Service, UpnpClient, check_service};

/// Playback position and current track details reported by a renderer.
#[derive(Clone, Debug, PartialEq)]
pub struct PositionInfo {
    /// Current one-based track number, if reported.
    pub track: Option<u32>,
    /// Track length in seconds, if reported.
    pub duration_seconds: Option<f64>,
    /// Playback position relative to the track, in seconds.
    pub relative_time_seconds: Option<f64>,
    /// Playback position relative to the transport, in seconds.
    pub absolute_time_seconds: Option<f64>,
    /// URI of the current track, if reported.
    pub track_uri: Option<Url>,
    /// DIDL-Lite metadata returned for the current track.
    pub track_metadata: Option<String>,
    /// Renderer-specific relative counter, if reported.
    pub relative_count: Option<i32>,
    /// Renderer-specific absolute counter, if reported.
    pub absolute_count: Option<i32>,
}

/// Playback state, status, and speed reported by a renderer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransportInfo {
    /// UPnP state such as `PLAYING`, `PAUSED_PLAYBACK`, or `STOPPED`.
    pub state: String,
    /// Transport status such as `OK` or `ERROR_OCCURRED`.
    pub status: Option<String>,
    /// UPnP speed string, where `1` means normal playback.
    pub speed: Option<String>,
}

impl UpnpClient {
    /// Load a media URL and its DIDL-Lite metadata on a renderer.
    pub async fn set_av_transport_uri(
        &self,
        service: &Service,
        uri: &Url,
        title: &str,
        mime_type: &str,
    ) -> Result<()> {
        self.set_av_transport_uri_with_art(service, uri, title, mime_type, None)
            .await
    }

    /// Load a media URL with a title, MIME type, and optional poster URL.
    pub async fn set_av_transport_uri_with_art(
        &self,
        service: &Service,
        uri: &Url,
        title: &str,
        mime_type: &str,
        poster: Option<&Url>,
    ) -> Result<()> {
        check_service(service, AV_TRANSPORT)?;
        ensure!(
            title.chars().chain(mime_type.chars()).all(valid_character),
            "media title or MIME type contains a character forbidden in XML"
        );
        let class = match mime_type
            .split('/')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str()
        {
            "video" => "object.item.videoItem",
            "audio" => "object.item.audioItem",
            "image" => "object.item.imageItem",
            _ => "object.item",
        };
        let art = poster.map_or_else(String::new, |url| {
            format!(
                "<upnp:albumArtURI>{}</upnp:albumArtURI>",
                escape(url.as_str())
            )
        });
        let metadata = format!(
            r#"<DIDL-Lite xmlns="{DIDL_NS}" xmlns:dc="{DC_NS}" xmlns:upnp="{UPNP_NS}"><item id="0" parentID="-1" restricted="1"><dc:title>{}</dc:title><upnp:class>{class}</upnp:class>{art}<res protocolInfo="http-get:*:{}:*">{}</res></item></DIDL-Lite>"#,
            escape(title),
            escape(mime_type),
            escape(uri.as_str())
        );
        self.action(
            service,
            "SetAVTransportURI",
            &[
                ("InstanceID", "0"),
                ("CurrentURI", uri.as_str()),
                ("CurrentURIMetaData", &metadata),
            ],
            |_, _| Ok(()),
        )
        .await
    }

    /// Start playback on a renderer at normal speed.
    pub async fn play(&self, service: &Service) -> Result<()> {
        check_service(service, AV_TRANSPORT)?;
        self.action(
            service,
            "Play",
            &[("InstanceID", "0"), ("Speed", "1")],
            |_, _| Ok(()),
        )
        .await
    }

    /// Pause playback on a renderer.
    pub async fn pause(&self, service: &Service) -> Result<()> {
        check_service(service, AV_TRANSPORT)?;
        self.action(service, "Pause", &[("InstanceID", "0")], |_, _| Ok(()))
            .await
    }

    /// Stop playback on a renderer.
    pub async fn stop(&self, service: &Service) -> Result<()> {
        check_service(service, AV_TRANSPORT)?;
        self.action(service, "Stop", &[("InstanceID", "0")], |_, _| Ok(()))
            .await
    }

    /// Seek to a whole-second position relative to the start of the track.
    pub async fn seek(&self, service: &Service, seconds: u64) -> Result<()> {
        check_service(service, AV_TRANSPORT)?;
        let target = format!(
            "{:02}:{:02}:{:02}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        );
        self.action(
            service,
            "Seek",
            &[
                ("InstanceID", "0"),
                ("Unit", "REL_TIME"),
                ("Target", &target),
            ],
            |_, _| Ok(()),
        )
        .await
    }

    /// Read the current track and position from a renderer.
    pub async fn get_position_info(&self, service: &Service) -> Result<PositionInfo> {
        check_service(service, AV_TRANSPORT)?;
        self.action(
            service,
            "GetPositionInfo",
            &[("InstanceID", "0")],
            |node, url| {
                Ok(PositionInfo {
                    track: field(node, "Track").and_then(|value| value.parse().ok()),
                    duration_seconds: position_time(node, "TrackDuration"),
                    relative_time_seconds: position_time(node, "RelTime"),
                    absolute_time_seconds: position_time(node, "AbsTime"),
                    track_uri: child(node, "TrackURI").and_then(|uri| {
                        let value = text(uri).filter(|value| value != "NOT_IMPLEMENTED")?;
                        resolve_url(uri, url, &value)
                    }),
                    track_metadata: field(node, "TrackMetaData")
                        .filter(|value| value != "NOT_IMPLEMENTED"),
                    relative_count: position_count(node, "RelCount"),
                    absolute_count: position_count(node, "AbsCount"),
                })
            },
        )
        .await
    }

    /// Read transport state, status, and speed from a renderer.
    pub async fn get_transport_info(&self, service: &Service) -> Result<TransportInfo> {
        check_service(service, AV_TRANSPORT)?;
        self.action(
            service,
            "GetTransportInfo",
            &[("InstanceID", "0")],
            |node, _| {
                Ok(TransportInfo {
                    state: field(node, "CurrentTransportState")
                        .context("missing CurrentTransportState")?,
                    status: field(node, "CurrentTransportStatus"),
                    speed: field(node, "CurrentSpeed"),
                })
            },
        )
        .await
    }

    /// Set the renderer's Master-channel volume.
    pub async fn set_volume(&self, service: &Service, volume: u16) -> Result<()> {
        check_service(service, RENDERING_CONTROL)?;
        self.action(
            service,
            "SetVolume",
            &[
                ("InstanceID", "0"),
                ("Channel", "Master"),
                ("DesiredVolume", &volume.to_string()),
            ],
            |_, _| Ok(()),
        )
        .await
    }

    /// Read the renderer's Master-channel volume.
    pub async fn get_volume(&self, service: &Service) -> Result<u16> {
        check_service(service, RENDERING_CONTROL)?;
        self.action(
            service,
            "GetVolume",
            &[("InstanceID", "0"), ("Channel", "Master")],
            |node, _| {
                field(node, "CurrentVolume")
                    .context("missing CurrentVolume")?
                    .parse()
                    .context("invalid CurrentVolume")
            },
        )
        .await
    }

    /// Set whether the renderer's Master channel is muted.
    pub async fn set_mute(&self, service: &Service, muted: bool) -> Result<()> {
        check_service(service, RENDERING_CONTROL)?;
        self.action(
            service,
            "SetMute",
            &[
                ("InstanceID", "0"),
                ("Channel", "Master"),
                ("DesiredMute", if muted { "1" } else { "0" }),
            ],
            |_, _| Ok(()),
        )
        .await
    }
}

fn position_time(node: Node<'_, '_>, name: &str) -> Option<f64> {
    parse_duration(&field(node, name)?).map(|duration| duration.as_secs_f64())
}

fn position_count(node: Node<'_, '_>, name: &str) -> Option<i32> {
    field(node, name)?
        .parse()
        .ok()
        .filter(|value| *value != i32::MAX)
}
