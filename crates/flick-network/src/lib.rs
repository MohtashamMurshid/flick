//! Network discovery and media metadata for Flick.
//!
//! Use [ssdp] to discover UPnP devices, [upnp] to browse a media server or
//! control a renderer, and [shares] to find file-sharing services. [radio]
//! looks up internet radio stations, and [podcast] finds and reads podcast feeds.
//! Network operations use a Tokio runtime.
//!
//! A ContentDirectory server exposes object IDs for its media and folders. Start
//! at object ID `0` and pass a container's ID back to browse that folder.
//!
//! ```no_run
//! use std::time::Duration;
//! use flick_network::{ssdp, upnp};
//!
//! # async fn browse_servers() -> anyhow::Result<()> {
//! let client = upnp::UpnpClient::new()?;
//! for reply in ssdp::discover(ssdp::MEDIA_SERVER, Duration::from_secs(3)).await? {
//!     let device = client.fetch_device(&reply.location).await?;
//!     if let Some(directory) = device.service(upnp::CONTENT_DIRECTORY) {
//!         let entries = client.browse(directory, "0").await?;
//!         println!("{} has {} root entries", device.friendly_name, entries.len());
//!     }
//! }
//! # Ok(())
//! # }
//! ```
#![deny(missing_docs)]

pub mod podcast;
pub mod radio;
pub mod shares;
pub mod ssdp;
pub mod upnp;

mod http;
mod xml;

use std::time::Duration;

fn parse_duration(value: &str) -> Option<Duration> {
    let mut parts = value.trim().rsplit(':');
    let seconds = parts.next()?.parse::<f64>().ok()?;
    let duration = Duration::try_from_secs_f64(seconds).ok()?;
    let Some(minutes) = parts.next() else {
        return Some(duration);
    };
    let minutes = minutes.parse::<u64>().ok()?;
    if seconds >= 60.0 {
        return None;
    }
    let mut whole_seconds = minutes.checked_mul(60)?;
    if let Some(hours) = parts.next() {
        if minutes >= 60 || parts.next().is_some() {
            return None;
        }
        whole_seconds = whole_seconds.checked_add(hours.parse::<u64>().ok()?.checked_mul(3600)?)?;
    }
    duration.checked_add(Duration::from_secs(whole_seconds))
}
