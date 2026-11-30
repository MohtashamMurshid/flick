//! Discover Google Cast devices, serve local media, and control playback.
//!
//! Discover a device with [`discover`], start a [`MediaServer`], and register a file
//! with [`MediaServer::serve_file`]. Use the file's URL and content type in a
//! [`LoadRequest`], then send it to a [`CastSession`]. Keep the server and token
//! available while the receiver is playing or seeking.

#![deny(missing_docs)]

pub mod castv2;
mod compatibility;
pub mod discovery;
pub mod media_server;

pub use castv2::{
    CastSession, CastStatus, LoadRequest, MediaStatus, PlayerState, TextTrack, Volume,
};
pub use compatibility::{Compatibility, cast_compatible};
pub use discovery::{Device, discover};
pub use media_server::{MediaServer, ServedMedia, content_type, local_ipv4_for};
