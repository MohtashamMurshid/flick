---
default: minor
---

# Present video on the GPU on X11

On X11, libmpv's OpenGL renderer now draws each frame into a texture it shares with Flick's interface, which paints it where the video goes, as VLC draws video on the GPU there. Frames are no longer scaled on the CPU and uploaded one at a time, and VAAPI frames stay on the GPU. Picture in picture shows the same textures. Where OpenGL and Vulkan can't share memory, video stays in software, as it does with `FLICK_PRESENTATION=software`.
