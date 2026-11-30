---
default: minor
---

# FFmpeg for YouTube downloads

YouTube offers its best video and audio only as separate streams, which yt-dlp joins with FFmpeg. The macOS app now carries FFmpeg's `ffmpeg` and `ffprobe`, so YouTube downloads work without installing anything else. On Windows and Linux, **Install yt-dlp** also installs FFmpeg when none is found, and a video that fails for want of FFmpeg offers **Install FFmpeg**: Flick downloads yt-dlp's FFmpeg build, checks it against the release's checksums, and starts the download again. The Linux `.deb` recommends `ffmpeg`.
