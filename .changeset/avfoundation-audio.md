---
default: patch
---

# Keep boosted and equalized audio on macOS's own engine

MP4 and MOV videos playing through AVFoundation now stay there when you raise the volume above 100%, use the equalizer or preamp, or pick a stereo mode on a stereo track. Before, these settings moved playback to libmpv, which uses more power. Peaks above full scale are rounded off instead of clipped. MKV and WebM videos still move to libmpv for these settings.
