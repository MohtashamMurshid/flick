---
default: minor
---

# Video on the GPU on Windows

On Windows, libmpv draws video with Direct3D 11 into a window beneath Flick's controls, and decodes with D3D11VA without copying frames back, as VLC's Direct3D 11 output does. Video no longer goes through a software renderer and an image upload for every frame, which cost more power. Flick still draws in software when Direct3D 11 output can't start, over remote desktop, or with `FLICK_PRESENTATION=software`.
