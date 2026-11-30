---
default: minor
---

# Movie rips with DTS, TrueHD, FLAC, and Vorbis audio stay on AVFoundation

On macOS, MKV and WebM videos whose audio AVFoundation couldn't carry used to play through libmpv, at more CPU than VLC. FLAC, ALAC, MP3, and PCM tracks now reach AVFoundation bit for bit, and DTS (including DTS-HD Master Audio), Dolby TrueHD, Vorbis, and MPEG Layer II are decoded by the bundled FFmpeg into lossless PCM at their own rate and channel layout, up to 7.1. Seeking and the end of the file keep the audio sample-exact and in sync. Passthrough to a receiver, audio effects only libmpv has, and switching to another audio track still move playback to libmpv.
