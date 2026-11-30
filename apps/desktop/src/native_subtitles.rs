//! Subtitle decoding and selection for AVFoundation.

#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

#[cfg(any(target_os = "macos", test))]
pub mod ass;
pub mod bitmap;
pub mod dvb;
#[cfg(target_os = "macos")]
pub mod mov;
pub mod pgs;
#[cfg(target_os = "macos")]
mod selection;
pub mod vobsub;

#[cfg(target_os = "macos")]
pub use selection::Subtitles;

#[cfg(any(target_os = "macos", test))]
pub enum Update {
    Text(Vec<crate::subtitles::Cue>),
    Bitmap(Vec<bitmap::Change>),
    Ass(std::sync::Arc<ass::Source>, Vec<ass::Packet>),
}
