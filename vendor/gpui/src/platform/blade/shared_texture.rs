//! Flick: textures another API draws into and GPUI paints, on Linux.
//!
//! A [`SharedTexture`] is an RGBA8 texture in the GPU context every window of
//! the app shares, in memory exported as an opaque fd. OpenGL imports it with
//! `GL_EXT_memory_object_fd` (`glImportMemoryFdEXT` with
//! [`SharedTexture::allocation_size`], `GL_DEDICATED_MEMORY_OBJECT_EXT` when
//! [`SharedTexture::dedicated`], then `glTexStorageMem2DEXT` with `GL_RGBA8`
//! and `GL_OPTIMAL_TILING_EXT`) and draws into it; `Window::paint_shared_texture`
//! paints it, in any window, with no copy. The importer must be on the same
//! device and driver: compare [`SharedTextureAllocator::device_uuid`] and
//! [`SharedTextureAllocator::driver_uuid`] with `GL_DEVICE_UUID_EXT` and
//! `GL_DRIVER_UUID_EXT` first. Texel (0, 0) is the top-left corner.
//!
//! Nothing here synchronizes the two APIs on the GPU. The other API finishes
//! its drawing (`glFinish`) before the texture is painted, and doesn't draw
//! into it again while [`SharedTexture::in_use`]: from when a
//! [`SharedTextureRead`] is taken for painting until no scene holds it and
//! the GPU has finished every frame that sampled it. Vulkan keeps the
//! texture in the `GENERAL` layout throughout. See `FLICK_PATCH.md`.

use crate::{DevicePixels, Size};
use anyhow::{Context as _, Result, anyhow, ensure};
use blade_graphics as gpu;
use std::fmt;
use std::os::fd::{AsFd as _, FromRawFd as _, OwnedFd};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// The largest side a shared texture may have.
const MAX_SIDE: i32 = 16384;

/// Makes [`SharedTexture`]s in a window's GPU context, which every window of
/// the app shares. Cheap to clone, and usable from any thread.
#[derive(Clone)]
pub struct SharedTextureAllocator {
    gpu: Arc<gpu::Context>,
}

impl fmt::Debug for SharedTextureAllocator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SharedTextureAllocator")
            .field("device", &self.gpu.device_information().device_name)
            .finish()
    }
}

impl SharedTextureAllocator {
    pub(crate) fn new(gpu: Arc<gpu::Context>) -> Self {
        Self { gpu }
    }

    /// The UUID of the GPU (`VkPhysicalDeviceIDProperties::deviceUUID`).
    pub fn device_uuid(&self) -> [u8; 16] {
        self.gpu.device_uuids().device
    }

    /// The UUID of its driver (`VkPhysicalDeviceIDProperties::driverUUID`).
    pub fn driver_uuid(&self) -> [u8; 16] {
        self.gpu.device_uuids().driver
    }

    /// The GPU's and driver's names, for messages.
    pub fn device_name(&self) -> String {
        let info = self.gpu.device_information();
        format!("{} ({})", info.device_name, info.driver_name)
    }

    /// A new shared texture of `size` physical pixels, contents undefined.
    /// Fails if the GPU can't export such a texture.
    pub fn allocate(&self, size: Size<DevicePixels>) -> Result<SharedTexture> {
        ensure!(
            (1..=MAX_SIDE).contains(&size.width.0) && (1..=MAX_SIDE).contains(&size.height.0),
            "A shared texture can't be {}×{}",
            size.width.0,
            size.height.0
        );
        let extent = gpu::Extent {
            width: size.width.0 as u32,
            height: size.height.0 as u32,
            depth: 1,
        };
        let exported = self
            .gpu
            .create_exported_texture(gpu::TextureDesc {
                name: "shared texture",
                format: gpu::TextureFormat::Rgba8Unorm,
                size: extent,
                array_layer_count: 1,
                mip_level_count: 1,
                sample_count: 1,
                dimension: gpu::TextureDimension::D2,
                usage: gpu::TextureUsage::RESOURCE | gpu::TextureUsage::TARGET,
                external: None,
            })
            .map_err(|error| anyhow!(error))?;
        // SAFETY: Blade hands over a new fd for the texture's memory.
        let fd = unsafe { OwnedFd::from_raw_fd(exported.fd) };
        let view = self.gpu.create_texture_view(
            exported.texture,
            gpu::TextureViewDesc {
                name: "shared texture view",
                format: gpu::TextureFormat::Rgba8Unorm,
                dimension: gpu::ViewDimension::D2,
                subresources: &Default::default(),
            },
        );
        // Blade keeps textures in the GENERAL layout, from their first use
        // on. Do that now, before the other API draws into it, since moving
        // out of UNDEFINED later could discard what it drew.
        let mut encoder = self.gpu.create_command_encoder(gpu::CommandEncoderDesc {
            name: "shared texture layout",
            buffer_count: 1,
        });
        encoder.start();
        encoder.init_texture(exported.texture);
        let sync_point = self.gpu.submit(&mut encoder);
        let ready = self.gpu.wait_for(&sync_point, 10_000);
        self.gpu.destroy_command_encoder(&mut encoder);
        // A GPU that hangs here may still use the texture, which is then
        // never freed.
        ensure!(ready, "The GPU did not prepare the shared texture in time");
        Ok(SharedTexture(Arc::new(Inner {
            gpu: self.gpu.clone(),
            texture: exported.texture,
            view,
            fd,
            allocation_size: exported.allocation_size,
            dedicated: exported.dedicated,
            size,
            readers: AtomicUsize::new(0),
        })))
    }
}

struct Inner {
    gpu: Arc<gpu::Context>,
    texture: gpu::Texture,
    view: gpu::TextureView,
    fd: OwnedFd,
    allocation_size: u64,
    dedicated: bool,
    size: Size<DevicePixels>,
    /// Live [`SharedTextureRead`]s.
    readers: AtomicUsize,
}

impl Drop for Inner {
    fn drop(&mut self) {
        // Every frame that painted it holds a read, so the GPU is done.
        self.gpu.destroy_texture_view(self.view);
        self.gpu.destroy_texture(self.texture);
    }
}

/// A texture shared with another API; see the module docs. Clones refer to
/// the same texture, which is freed with the last of them.
#[derive(Clone)]
pub struct SharedTexture(Arc<Inner>);

impl fmt::Debug for SharedTexture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SharedTexture")
            .field("size", &self.0.size)
            .field("readers", &self.0.readers.load(Ordering::Relaxed))
            .finish()
    }
}

impl PartialEq for SharedTexture {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for SharedTexture {}

impl SharedTexture {
    /// Its size in physical pixels.
    pub fn size(&self) -> Size<DevicePixels> {
        self.0.size
    }

    /// A new fd for the texture's memory, for an importer to take.
    pub fn memory_fd(&self) -> Result<OwnedFd> {
        self.0
            .fd
            .as_fd()
            .try_clone_to_owned()
            .context("Could not duplicate the shared texture's fd")
    }

    /// The size of its memory allocation, which the importer passes on.
    pub fn allocation_size(&self) -> u64 {
        self.0.allocation_size
    }

    /// Whether its allocation is dedicated to it, which the importer must
    /// say too.
    pub fn dedicated(&self) -> bool {
        self.0.dedicated
    }

    /// Marks the texture read until the returned guard and its clones drop.
    /// Painting takes one for each scene and each frame the GPU draws.
    pub fn read(&self) -> SharedTextureRead {
        self.0.readers.fetch_add(1, Ordering::AcqRel);
        SharedTextureRead(self.clone())
    }

    /// Whether a scene or a frame on the GPU may still read it, so another
    /// API must not draw into it yet.
    pub fn in_use(&self) -> bool {
        self.0.readers.load(Ordering::Acquire) > 0
    }

    pub(crate) fn raw_view(&self) -> gpu::TextureView {
        self.0.view
    }
}

/// Keeps a [`SharedTexture`] marked as read; see [`SharedTexture::read`].
pub struct SharedTextureRead(SharedTexture);

impl SharedTextureRead {
    /// The texture read.
    pub fn texture(&self) -> &SharedTexture {
        &self.0
    }
}

impl Clone for SharedTextureRead {
    fn clone(&self) -> Self {
        self.0.read()
    }
}

impl Drop for SharedTextureRead {
    fn drop(&mut self) {
        self.0.0.readers.fetch_sub(1, Ordering::AcqRel);
    }
}

impl fmt::Debug for SharedTextureRead {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("SharedTextureRead").field(&self.0).finish()
    }
}
