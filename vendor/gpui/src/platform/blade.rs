#[cfg(target_os = "macos")]
mod apple_compat;
mod blade_atlas;
mod blade_context;
mod blade_renderer;
// Flick: textures shared with OpenGL; see `FLICK_PATCH.md`.
#[cfg(target_os = "linux")]
mod shared_texture;

#[cfg(target_os = "macos")]
pub(crate) use apple_compat::*;
pub(crate) use blade_atlas::*;
pub(crate) use blade_context::*;
pub(crate) use blade_renderer::*;
#[cfg(target_os = "linux")]
pub use shared_texture::{SharedTexture, SharedTextureAllocator, SharedTextureRead};
