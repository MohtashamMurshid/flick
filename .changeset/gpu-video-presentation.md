---
default: minor
---

# Present video on the GPU on macOS

Video now goes from VideoToolbox to the screen without leaving the GPU: libmpv's OpenGL renderer draws into IOSurfaces that a Core Animation layer shows beneath the interface. Playing 4K60 H.264 takes about a tenth of the CPU it did. Settings › Playback › High-quality scaling chooses libmpv's sharper scalers over the efficient default. `FLICK_PRESENTATION=software` keeps the old path.
