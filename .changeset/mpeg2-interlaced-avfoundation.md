---
default: minor
---

# Play MPEG-2 and interlaced broadcasts on AVFoundation

DVD-style `.mpg` and `.vob` files and broadcast recordings with MPEG-2 or interlaced H.264 now play on macOS through AVFoundation instead of libmpv, deinterlaced on the GPU with VLC's default method. Apple silicon has no hardware decoder for this video, and Apple's software decoders cost about twice what FFmpeg's does, so Flick decodes the picture with its bundled FFmpeg while AVFoundation plays the sound, switches audio tracks, and keeps time. A 1080i broadcast takes less than half the CPU VLC needs, and half what AVFoundation's own decoding did.
