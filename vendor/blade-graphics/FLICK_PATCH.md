# blade-graphics 0.7.1, patched for Flick

This is the published `blade-graphics` 0.7.1 crate from crates.io, GPUI's renderer on Linux, without its `etc` images, lock file, and `Cargo.toml.orig`, used through `[patch.crates-io]` in the workspace's `Cargo.toml`. It is licensed under the MIT License (`LICENSE`, from the upstream repository, since the published crate has none). macOS and Windows builds of Flick don't use it.

Changes for Flick:

1. `src/vulkan/flick_export.rs` (Linux only, re-exported from `src/vulkan/mod.rs`): `Context::create_exported_texture` makes a single-level 2D texture with optimal tiling in a dedicated, device-local allocation exported as an opaque fd, and returns the fd, the allocation's size, and that it is dedicated, which OpenGL's `glImportMemoryFdEXT` and `GL_DEDICATED_MEMORY_OBJECT_EXT` need. It first asks the driver (`vkGetPhysicalDeviceImageFormatProperties2`) whether it exports such a texture, and returns an error instead of panicking when it can't. Blade's own `TextureDesc::external` path picks the highest-numbered memory type, never dedicates the allocation, `unwrap()`s the allocation and the export, and doesn't report the size. `Context::device_uuids` returns the device's and driver's UUIDs (`VkPhysicalDeviceIDProperties`), which an importer must match. GPUI's `SharedTextureAllocator` (see `vendor/gpui/FLICK_PATCH.md`, item 7) uses both.
2. `src/lib.rs`: `#![allow(warnings, clippy::all, clippy::pedantic, clippy::pattern_type_mismatch)]`, since a path dependency is linted with Flick's `-D warnings`.

To update Blade, replace this folder with the new release's crate (drop `etc`, `Cargo.lock`, `Cargo.toml.orig`, and `.cargo_vcs_info.json`), keep `LICENSE`, and apply the changes again where upstream hasn't made them. GPUI must depend on the same version for the patch to apply.
