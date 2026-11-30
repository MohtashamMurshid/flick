---
default: minor
---

# TV recordings, Blu-ray rips, AVI, and FLV through AVFoundation

On macOS, MPEG transport streams (`.ts`, `.m2ts`, `.mts`, including Blu-ray rips, AVCHD camcorder files, and broadcast recordings), AVI, and FLV now play through AVFoundation instead of libmpv when they hold H.264 or HEVC video with AAC (including the LATM that DVB-T2 broadcasts send), AC-3, E-AC-3, MP3, or MP2 sound. Flick remuxes them on demand, as it does MKV, keeping the picture and sound in step across 33-bit clock wraps and spliced recordings. DVB subtitles and Blu-ray PGS subtitles in transport streams, and DVB subtitles in MKV, are drawn over AVFoundation's picture where libmpv puts them, and a recording's teletext subtitle pages are added as tracks there too. Choosing another audio track still moves playback to libmpv at the same moment, as do MPEG-2, VC-1, and Xvid video, and DTS, TrueHD, and PCM sound.
