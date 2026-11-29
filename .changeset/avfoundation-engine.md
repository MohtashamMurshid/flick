---
default: minor
---

# Half the power of VLC for everyday videos

On macOS, MP4 and MOV videos in H.264, HEVC, or ProRes without subtitles play through AVFoundation, macOS's own video engine: a 4K60 video takes 2.7% of a core instead of VLC's 5.7%, with a third of the compositing work, and opens in under a second. Effects, subtitle files, audio effects, and volume over 100% move playback to Flick's own engine in place, at the same moment. Settings › Playback can turn it off.
