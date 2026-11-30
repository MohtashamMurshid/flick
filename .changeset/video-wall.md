---
default: minor
---

# Video wall

On macOS, Video › Video wall splits the picture across 2 × 1 to 3 × 3 windows, one part in each, as VLC's wall filter does. Each window can go on its own display. Every window draws the same GPU frames, with libmpv or AVFoundation, without decoding again.
