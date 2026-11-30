---
default: minor
---

# Video on the GPU on Wayland

On Linux desktops that use Wayland, as GNOME and KDE do by default, Flick draws video on the GPU, as VLC does, instead of in software. libmpv's OpenGL renderer draws each frame beneath Flick's controls, and VAAPI-decoded frames go to the screen without being copied to memory, which uses much less power. Picture in picture takes the video with it. X11 sessions, and systems without EGL, keep drawing video in software. `FLICK_PRESENTATION=software` turns the GPU path off.
