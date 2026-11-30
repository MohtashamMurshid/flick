//! Flick: textures whose memory another API on the same device can import.
//!
//! Blade's own `TextureDesc::external` path picks the highest memory type the
//! image allows, never makes a dedicated allocation, panics when allocating
//! or exporting fails, and doesn't say how large the allocation is. OpenGL's
//! `GL_EXT_memory_object_fd` import needs that size, and some drivers only
//! export images from dedicated allocations. This makes such a texture
//! without panicking, and reports what the importer needs: the opaque fd, the
//! allocation's size, and that it is dedicated. See `FLICK_PATCH.md`.

use ash::vk;

/// A texture whose memory was exported as an opaque fd.
#[derive(Debug)]
pub struct ExportedTexture {
    pub texture: super::Texture,
    /// The opaque fd for the texture's memory. The caller owns it.
    pub fd: i32,
    /// The size of the memory allocation, which the importer passes on.
    pub allocation_size: u64,
    /// The allocation is dedicated to this texture, which the importer must
    /// be told (`GL_DEDICATED_MEMORY_OBJECT_EXT`).
    pub dedicated: bool,
}

/// The physical device's and driver's UUIDs, from
/// `VkPhysicalDeviceIDProperties`. Another API may only import memory
/// exported here if its own UUIDs match.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeviceUuids {
    pub device: [u8; vk::UUID_SIZE],
    pub driver: [u8; vk::UUID_SIZE],
}

impl super::Context {
    /// The UUIDs of the device and driver this context renders with.
    pub fn device_uuids(&self) -> DeviceUuids {
        let mut id = vk::PhysicalDeviceIDProperties::default();
        let mut properties = vk::PhysicalDeviceProperties2KHR::default().push_next(&mut id);
        unsafe {
            self.instance
                .get_physical_device_properties2
                .get_physical_device_properties2(self.physical_device, &mut properties);
        }
        DeviceUuids {
            device: id.device_uuid,
            driver: id.driver_uuid,
        }
    }

    /// Makes a single-level 2D texture of `desc` with optimal tiling, in
    /// device memory exported as an opaque fd. `desc.external` is ignored.
    /// Like any new texture, it needs `init_texture` before its first use.
    /// Fails, without panicking, if the device can't export such a texture.
    pub fn create_exported_texture(
        &self,
        desc: crate::TextureDesc,
    ) -> Result<ExportedTexture, String> {
        let fd_device = self
            .device
            .external_memory
            .as_ref()
            .ok_or("The Vulkan device can't export memory (VK_KHR_external_memory_fd)")?;
        if desc.dimension != crate::TextureDimension::D2
            || desc.mip_level_count != 1
            || desc.array_layer_count != 1
            || desc.sample_count != 1
            || desc.size.depth != 1
        {
            return Err("Only single 2D textures can be exported".into());
        }
        let handle_type = vk::ExternalMemoryHandleTypeFlags::OPAQUE_FD;
        let format = super::map_texture_format(desc.format);
        let usage = super::resource::map_texture_usage(desc.usage, desc.format.aspects());

        // Whether the driver exports this image at all, and whether only
        // from a dedicated allocation, which is always made below anyway.
        let mut external_info =
            vk::PhysicalDeviceExternalImageFormatInfo::default().handle_type(handle_type);
        let format_info = vk::PhysicalDeviceImageFormatInfo2::default()
            .format(format)
            .ty(vk::ImageType::TYPE_2D)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(usage)
            .push_next(&mut external_info);
        let mut external_properties = vk::ExternalImageFormatProperties::default();
        let mut format_properties =
            vk::ImageFormatProperties2::default().push_next(&mut external_properties);
        unsafe {
            self.instance
                .get_physical_device_properties2
                .get_physical_device_image_format_properties2(
                    self.physical_device,
                    &format_info,
                    &mut format_properties,
                )
        }
        .map_err(|error| format!("The device can't export {format:?} textures ({error})"))?;
        let limits = format_properties.image_format_properties.max_extent;
        let memory_properties = external_properties.external_memory_properties;
        if !memory_properties
            .external_memory_features
            .contains(vk::ExternalMemoryFeatureFlags::EXPORTABLE)
            || !memory_properties.compatible_handle_types.contains(handle_type)
        {
            return Err(format!(
                "The device can't export {format:?} textures as opaque fds"
            ));
        }
        if desc.size.width > limits.width || desc.size.height > limits.height {
            return Err(format!(
                "{}×{} is larger than the device's largest exportable texture",
                desc.size.width, desc.size.height
            ));
        }

        let mut external_image = vk::ExternalMemoryImageCreateInfo::default()
            .handle_types(handle_type);
        let image_info = vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(format)
            .extent(super::map_extent_3d(&desc.size))
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(usage)
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .initial_layout(vk::ImageLayout::UNDEFINED)
            .push_next(&mut external_image);
        let core = &self.device.core;
        let image = unsafe { core.create_image(&image_info, None) }
            .map_err(|error| format!("Could not make an exportable texture ({error})"))?;
        let requirements = unsafe { core.get_image_memory_requirements(image) };

        let mut manager = self.memory.lock().unwrap();
        let types = unsafe {
            self.instance
                .core
                .get_physical_device_memory_properties(self.physical_device)
        };
        let allowed = requirements.memory_type_bits & manager.valid_ash_memory_types;
        let allowed_types = (0..types.memory_type_count).filter(|&i| allowed & (1 << i) != 0);
        let type_index = allowed_types
            .clone()
            .find(|&i| {
                types.memory_types[i as usize]
                    .property_flags
                    .contains(vk::MemoryPropertyFlags::DEVICE_LOCAL)
            })
            .or_else(|| allowed_types.clone().next());
        let Some(type_index) = type_index else {
            unsafe { core.destroy_image(image, None) };
            return Err("No memory type can hold an exportable texture".into());
        };
        let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().image(image);
        let mut export = vk::ExportMemoryAllocateInfo::default().handle_types(handle_type);
        let allocation = vk::MemoryAllocateInfo::default()
            .allocation_size(requirements.size)
            .memory_type_index(type_index)
            .push_next(&mut export)
            .push_next(&mut dedicated);
        let memory = match unsafe { core.allocate_memory(&allocation, None) } {
            Ok(memory) => memory,
            Err(error) => {
                unsafe { core.destroy_image(image, None) };
                return Err(format!(
                    "Could not allocate {} bytes for an exportable texture ({error})",
                    requirements.size
                ));
            }
        };
        let release = |message: String| {
            unsafe {
                core.destroy_image(image, None);
                core.free_memory(memory, None);
            }
            Err(message)
        };
        if let Err(error) = unsafe { core.bind_image_memory(image, memory, 0) } {
            return release(format!("Could not bind an exportable texture ({error})"));
        }
        let fd_info = vk::MemoryGetFdInfoKHR::default()
            .memory(memory)
            .handle_type(handle_type);
        let fd = match unsafe { fd_device.get_memory_fd(&fd_info) } {
            Ok(fd) => fd,
            Err(error) => {
                return release(format!("Could not export a texture's memory ({error})"));
            }
        };
        // Blade frees it with the texture, like its own external memory.
        let block = unsafe {
            manager.allocator.import_memory(
                memory,
                type_index,
                gpu_alloc_ash::memory_properties_from_ash(
                    types.memory_types[type_index as usize].property_flags,
                ),
                0,
                requirements.size,
            )
        };
        let memory_handle = manager.slab.insert(block);
        drop(manager);
        if !desc.name.is_empty() {
            self.set_object_name(image, desc.name);
        }
        log::info!(
            "Creating exported texture {:?} of size {} and format {:?}, name '{}', handle {:?}",
            image,
            desc.size,
            desc.format,
            desc.name,
            memory_handle
        );
        Ok(ExportedTexture {
            texture: super::Texture {
                raw: image,
                memory_handle,
                target_size: [desc.size.width as u16, desc.size.height as u16],
                format: desc.format,
                external: None,
            },
            fd,
            allocation_size: requirements.size,
            dedicated: true,
        })
    }
}
