---
default: minor
---

# Switch audio tracks, and play DTS, TrueHD, and Blu-ray PCM recordings, on AVFoundation

On macOS, choosing another audio track in an MKV, WebM, TS, M2TS, AVI, or FLV video used to move playback to libmpv, which uses more power. Now AVFoundation switches tracks itself, in place: the picture, position, pause, and subtitles stay as they were. Transport streams, Blu-ray M2TS files, and AVIs with DTS (including DTS-HD), Dolby TrueHD, Blu-ray PCM, or 7.1 E-AC-3 audio also stay on AVFoundation now, decoded losslessly by the bundled FFmpeg, as MKV files already were. Tracks AVFoundation can't take, and audio delay, still move playback to libmpv on the track you chose.
