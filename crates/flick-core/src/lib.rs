//! Flick's shared vocabulary for videos: which files are videos, how shows and
//! episodes are named, and how a video is sized for display. No I/O beyond
//! scanning folders, and nothing from GPUI, libmpv, or the network.

pub mod library;
pub mod presentation;
